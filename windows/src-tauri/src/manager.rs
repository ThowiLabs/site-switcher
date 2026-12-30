use crate::crypto_backup::{
  decrypt_backup_envelope, encrypt_backup_payload, extract_email_hint_from_cookies,
  format_cookies_export, is_site_allowed_cookie_domain, normalize_account_proxy,
  parse_cookie_input, parse_legacy_chrome_export, pull_encrypted_webdav, push_encrypted_webdav,
  summarize_cookie_expiry, test_proxy_connection, test_webdav_connection,
};
use crate::models::{
  load_store, now_ms, save_store_atomic, AccountPageError, BackupPayload, CookieSpec,
  DownloadItemRecord, ManagerSnapshot, AccountRecord, SiteRecord, StoreFile, SyncImportSummary,
  GitHubSyncConfig, UpdateState, WebDavConfig, WindowBounds,
};
use crate::site_scripts;
use crate::proxy_relay::{parse_authenticated_upstream, ProxyRelay};
use crate::updater::{download_and_launch_windows_installer, fetch_latest_github_release};
use tauri_plugin_notification::NotificationExt;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::webview::cookie::{time::OffsetDateTime, Cookie as WebCookie, Expiration, SameSite};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager};
use tokio::sync::{Mutex, Notify};
use url::Url;

const SIDEBAR_WIDTH: f64 = 284.0;
const TOP_BAR_HEIGHT: f64 = 44.0;
const ACCOUNT_SUBBAR_HEIGHT: f64 = 78.0;
const SPLIT_HEADER_HEIGHT: f64 = 32.0;
const SPLIT_DIVIDER_WIDTH: f64 = 6.0;
const MAX_WARM_VIEWS: usize = 8;

/// Stage insets measured by the manager webview, in CSS pixels, together
/// with the CSS viewport they were measured in. WebView2 scales the manager
/// UI for the Windows text-size setting (and page zoom), which shrinks the
/// CSS viewport without changing the window's logical size, so CSS values
/// convert back with window_size / viewport_size.
#[derive(Debug, Clone, Copy)]
struct MeasuredStageLayout {
  sidebar_width: Option<f64>,
  stage_top: Option<f64>,
  top_bar_height: Option<f64>,
  viewport_width: f64,
  viewport_height: f64,
}
const AUTO_ROUTE_COOLDOWN_MS: i64 = 45_000;

struct WarmEntry {
  account_id: String,
  webview_label: String,
  ready: bool,
  is_foreground: bool,
  last_used_ms: i64,
}

struct InnerState {
  user_data_dir: PathBuf,
  store_path: PathBuf,
  store: StoreFile,
  active_section: String,
  active_account_id: Option<String>,
  modal_open: bool,
  sidebar_collapsed: bool,
  mini_mode: bool,
  measured_layout: Option<MeasuredStageLayout>,
  pre_mini_size: Option<(f64, f64)>,
  split_secondary_account_id: Option<String>,
  split_ratio: f64,
  active_zoom: HashMap<String, f64>,
  notice: Option<String>,
  update_state: UpdateState,
  warm_pool: HashMap<String, WarmEntry>,
  account_errors: HashMap<String, String>,
  syncing_account_ids: HashSet<String>,
  typed_email_hints: HashMap<String, String>,
  downloads: Vec<DownloadItemRecord>,
  proxy_relays: HashMap<String, ProxyRelay>,
  window_bounds_save_seq: u64,
  window_bounds_dirty: bool,
  sidebar_anim_gen: Arc<std::sync::atomic::AtomicU64>,
  sidebar_left_x10: Arc<std::sync::atomic::AtomicU64>,
}

struct PendingDownloadEntry {
  id: String,
  url: String,
  dest: PathBuf,
}

#[derive(Default)]
struct DownloadTracker {
  pending: VecDeque<PendingDownloadEntry>,
  finished: HashMap<String, (PathBuf, bool)>,
}

pub struct AppManager {
  inner: Mutex<InnerState>,
  minimize_to_tray_flag: AtomicBool,
  download_dir_cache: std::sync::RwLock<String>,
  download_tracker: std::sync::Mutex<DownloadTracker>,
  layout_watchdog_seq: std::sync::atomic::AtomicU64,
}

fn is_safe_account_id(id: &str) -> bool {
  !id.is_empty()
    && id.len() <= 64
    && id
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}



fn safe_profile_dir(user_data_dir: &std::path::Path, account_id: &str) -> Result<PathBuf, String> {
  if !is_safe_account_id(account_id) {
    return Err("ID de cuenta no válido".into());
  }
  let profiles_root = user_data_dir.join("profiles");
  let _ = fs::create_dir_all(&profiles_root);
  let target = profiles_root.join(account_id);
  if target.parent() != Some(profiles_root.as_path()) {
    return Err("Ruta de datos de la cuenta fuera de rango".into());
  }
  Ok(target)
}

fn is_safe_external_http_url(raw: &str) -> bool {
  url::Url::parse(raw.trim())
    .ok()
    .map(|u| matches!(u.scheme(), "http" | "https") && u.host_str().map(|h| !h.is_empty()).unwrap_or(false))
    .unwrap_or(false)
}

impl AppManager {
  pub fn new(app_version: &str) -> Self {
    let base = dirs::data_dir()
      .unwrap_or_else(|| PathBuf::from("."))
      .join("SiteSwitcher");
    let store_path = base.join("site-switcher-store.json");
    let store = load_store(&store_path);
    let active_account_id = store
      .last_active_account_id
      .clone()
      .filter(|id| store.accounts.iter().any(|a| &a.id == id))
      .or_else(|| store.accounts.first().map(|a| a.id.clone()));

    let minimize_to_tray_flag = AtomicBool::new(store.settings.minimize_to_tray);
    let download_dir_cache = std::sync::RwLock::new(store.settings.download_dir.clone());
    Self {
      minimize_to_tray_flag,
      download_dir_cache,
      download_tracker: std::sync::Mutex::new(DownloadTracker::default()),
      layout_watchdog_seq: std::sync::atomic::AtomicU64::new(0),
      inner: Mutex::new(InnerState {
        user_data_dir: base,
        store_path,
        store,
        active_section: "accounts".into(),
        active_account_id,
        modal_open: false,
        sidebar_collapsed: false,
        mini_mode: false,
        measured_layout: None,
        pre_mini_size: None,
        split_secondary_account_id: None,
        split_ratio: 0.5,
        active_zoom: HashMap::new(),
        notice: None,
        update_state: UpdateState::initial(app_version),
        warm_pool: HashMap::new(),
        account_errors: HashMap::new(),
        syncing_account_ids: HashSet::new(),
        typed_email_hints: HashMap::new(),
        downloads: Vec::new(),
        proxy_relays: HashMap::new(),
        window_bounds_save_seq: 0,
        window_bounds_dirty: false,
        sidebar_anim_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        sidebar_left_x10: Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX)),
      }),
    }
  }

  pub fn minimize_to_tray_enabled_fast(&self) -> bool {
    self.minimize_to_tray_flag.load(Ordering::Relaxed)
  }

  /// UI language for native text at startup (before the renderer reports one); empty = zh-CN.
  pub fn native_language_sync(&self) -> String {
    self
      .inner
      .try_lock()
      .map(|st| st.store.settings.native_language.clone())
      .unwrap_or_default()
  }

  fn native_lang_locked(st: &InnerState) -> crate::native_i18n::NativeLang {
    crate::native_i18n::NativeLang::from_pref(&st.store.settings.native_language)
  }

  async fn native_lang(&self) -> crate::native_i18n::NativeLang {
    let st = self.inner.lock().await;
    Self::native_lang_locked(&st)
  }

  pub fn saved_window_bounds_sync(&self) -> Option<WindowBounds> {
    self
      .inner
      .try_lock()
      .ok()
      .and_then(|st| st.store.settings.window_bounds.clone())
  }

  pub fn flush_window_bounds_sync(&self, app: &AppHandle) {
    let Ok(mut st) = self.inner.try_lock() else {
      return;
    };
    if !st.mini_mode {
      if let Some(win) = app.get_window("main") {
        if !win.is_minimized().unwrap_or(false) && win.is_visible().unwrap_or(true) {
          let maximized = win.is_maximized().unwrap_or(false);
          let next_opt = if maximized {
            Some(if let Some(mut existing) = st.store.settings.window_bounds.clone() {
              existing.maximized = true;
              existing
            } else {
              WindowBounds {
                x: 100,
                y: 80,
                width: 1360,
                height: 880,
                maximized: true,
              }
            })
          } else if let (Ok(pos), Ok(size)) = (win.outer_position(), win.inner_size()) {
            if size.width >= 980 && size.height >= 640 && pos.x > -10000 && pos.y > -10000 {
              Some(WindowBounds {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                maximized: false,
              })
            } else {
              None
            }
          } else {
            None
          };
          if let Some(next) = next_opt {
            if st.store.settings.window_bounds.as_ref() != Some(&next) {
              st.store.settings.window_bounds = Some(next);
              st.window_bounds_dirty = true;
            }
          }
        }
      }
    }
    if st.window_bounds_dirty {
      st.window_bounds_save_seq = st.window_bounds_save_seq.wrapping_add(1);
      save_store_atomic(&st.store, &st.store_path);
      st.window_bounds_dirty = false;
    }
  }

  pub async fn save_window_bounds_from_window(&self, app: &AppHandle, flush_now: bool) {
    let Some(win) = app.get_window("main") else {
      return;
    };
    if win.is_minimized().unwrap_or(false) || !win.is_visible().unwrap_or(true) {
      return;
    }
    let maximized = win.is_maximized().unwrap_or(false);
    let (next_bounds, seq) = {
      let mut st = self.inner.lock().await;
      if st.mini_mode {
        return;
      }
      let next = if maximized {
        if let Some(mut existing) = st.store.settings.window_bounds.clone() {
          existing.maximized = true;
          existing
        } else {
          WindowBounds {
            x: 100,
            y: 80,
            width: 1360,
            height: 880,
            maximized: true,
          }
        }
      } else {
        let Ok(pos) = win.outer_position() else {
          return;
        };
        let Ok(size) = win.inner_size() else {
          return;
        };
        if size.width < 980 || size.height < 640 || pos.x <= -10000 || pos.y <= -10000 {
          return;
        }
        WindowBounds {
          x: pos.x,
          y: pos.y,
          width: size.width,
          height: size.height,
          maximized: false,
        }
      };
      let unchanged = st.store.settings.window_bounds.as_ref() == Some(&next);
      if unchanged && (!flush_now || !st.window_bounds_dirty) {
        return;
      }
      st.store.settings.window_bounds = Some(next.clone());
      st.window_bounds_dirty = true;
      st.window_bounds_save_seq = st.window_bounds_save_seq.wrapping_add(1);
      (next, st.window_bounds_save_seq)
    };
    if !flush_now {
      tokio::time::sleep(Duration::from_millis(600)).await;
    }
    let mut st = self.inner.lock().await;
    if st.window_bounds_dirty
      && st.window_bounds_save_seq == seq
      && st.store.settings.window_bounds.as_ref() == Some(&next_bounds)
    {
      save_store_atomic(&st.store, &st.store_path);
      st.window_bounds_dirty = false;
    }
  }

  fn make_snapshot_locked(
    &self,
    st: &InnerState,
  ) -> ManagerSnapshot {
    ManagerSnapshot {
      platform: if cfg!(windows) {
        "win32"
      } else if cfg!(target_os = "linux") {
        "linux"
      } else {
        "darwin"
      }
      .into(),
      app_version: st.update_state.current_version.clone(),
      active_section: st.active_section.clone(),
      sites: st.store.sites.clone(),
      accounts: st.store.accounts.clone(),
      active_account_id: st.active_account_id.clone(),
      warm_account_ids: st
        .warm_pool
        .iter()
        .filter(|(k, e)| e.ready || Some((*k).clone()) == st.active_account_id)
        .map(|(k, _)| k.clone())
        .collect(),
      account_errors: st
        .account_errors
        .iter()
        .map(|(k, v)| AccountPageError {
          account_id: k.clone(),
          message: v.clone(),
        })
        .collect(),
      syncing_account_ids: st.syncing_account_ids.iter().cloned().collect(),
      settings: st.store.settings.clone(),
      global_shortcut_active: false,
      global_shortcut_error: None,
      notice: st.notice.clone(),
      user_data_dir: st.user_data_dir.to_string_lossy().to_string(),
      update_state: st.update_state.clone(),
      downloads: st.downloads.clone(),
    }
  }

  fn emit_snapshot_value(app: &AppHandle, snap: &ManagerSnapshot) {
    if let Some(mgr_wv) = app.get_webview("manager") {
      if let Ok(json) = serde_json::to_string(snap) {
        let js = format!("window.__siteOnSnapshot && window.__siteOnSnapshot({json});");
        let _ = mgr_wv.eval(&js);
      }
    }
  }

  async fn emit_snapshot(&self, app: &AppHandle) -> ManagerSnapshot {
    let snap = {
      let st = self.inner.lock().await;
      self.make_snapshot_locked(&st)
    };
    Self::emit_snapshot_value(app, &snap);
    snap
  }

  async fn persist_and_emit(&self, app: &AppHandle) -> ManagerSnapshot {
    let snap = {
      let st = self.inner.lock().await;
      save_store_atomic(&st.store, &st.store_path);
      self.make_snapshot_locked(&st)
    };
    Self::emit_snapshot_value(app, &snap);
    snap
  }

  fn stage_bounds_for_window(
    app: &AppHandle,
    sidebar_collapsed: bool,
    mini_mode: bool,
    measured: Option<MeasuredStageLayout>,
  ) -> (f64, f64, f64, f64) {
    let (win_w, win_h) = app
      .get_window("main")
      .and_then(|w| {
        let sz = w.inner_size().ok()?;
        let sf = w.scale_factor().ok().unwrap_or(1.0).max(0.5);
        Some(((sz.width as f64) / sf, (sz.height as f64) / sf))
      })
      .unwrap_or((1360.0, 880.0));
    // Prefer what the manager UI actually rendered; the constants are only
    // right at 100% text size with no page zoom. Measured CSS values convert
    // through the viewport they came from, clamped so a bogus report can't
    // push the stage off-window.
    let (fx, fy) = measured
      .map(|m| {
        (
          (win_w / m.viewport_width).clamp(0.5, 2.5),
          (win_h / m.viewport_height).clamp(0.5, 2.5),
        )
      })
      .unwrap_or((1.0, 1.0));
    let left_w = if sidebar_collapsed || mini_mode {
      0.0
    } else {
      measured
        .and_then(|m| m.sidebar_width)
        .map(|v| (v * fx).clamp(56.0, (win_w - 200.0).max(56.0)))
        .unwrap_or(SIDEBAR_WIDTH)
    };
    let top_inset = if mini_mode {
      measured
        .and_then(|m| m.top_bar_height)
        .map(|v| (v * fy).clamp(20.0, 160.0))
        .unwrap_or(TOP_BAR_HEIGHT)
    } else {
      measured
        .and_then(|m| m.stage_top)
        .map(|v| (v * fy).clamp(40.0, (win_h - 200.0).max(40.0)))
        .unwrap_or(TOP_BAR_HEIGHT + ACCOUNT_SUBBAR_HEIGHT)
    };
    let w = (win_w - left_w).max(200.0);
    let h = (win_h - top_inset).max(200.0);
    (left_w, top_inset, w, h)
  }

  fn apply_layout_locked(app: &AppHandle, st: &mut InnerState) {
    let Some(main_win) = app.get_window("main") else {
      return;
    };
    if main_win.is_minimized().unwrap_or(false) {
      return;
    }
    let (win_w, win_h) = main_win
      .inner_size()
      .ok()
      .map(|sz| {
        let sf = main_win.scale_factor().ok().unwrap_or(1.0).max(0.5);
        ((sz.width as f64) / sf, (sz.height as f64) / sf)
      })
      .unwrap_or((1360.0, 880.0));
    if win_w < 100.0 || win_h < 100.0 {
      return;
    }

    if let Some(mgr_wv) = app.get_webview("manager") {
      let _ = mgr_wv.set_bounds(tauri::Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(win_w, win_h).into(),
      });
    }

    let show_stage =
      st.active_section == "accounts" && !st.modal_open && st.active_account_id.is_some();
    let (left_w, top_inset, stage_w, stage_h) =
      Self::stage_bounds_for_window(app, st.sidebar_collapsed, st.mini_mode, st.measured_layout);
    st.sidebar_anim_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    st.sidebar_left_x10.store(
      (left_w * 10.0).round().max(0.0) as u64,
      std::sync::atomic::Ordering::Relaxed,
    );
    let split_active = show_stage
      && !st.mini_mode
      && st.split_secondary_account_id.as_deref().is_some_and(|sid| {
        st.active_account_id.as_deref() != Some(sid)
          && st.store.accounts.iter().any(|a| a.id == sid)
      });

    let (pane_top, pane_h, left_pane_w, right_pane_x, right_pane_w) = if split_active {
      // The split header renders in the same scaled UI; scale its height by
      // the same factor the measured top inset implies.
      let split_header_h =
        SPLIT_HEADER_HEIGHT * (top_inset / (TOP_BAR_HEIGHT + ACCOUNT_SUBBAR_HEIGHT)).clamp(0.5, 2.5);
      let pt = top_inset + split_header_h;
      let ph = (stage_h - split_header_h).max(160.0);
      let usable_w = (stage_w - SPLIT_DIVIDER_WIDTH).max(240.0);
      let lw = (usable_w * st.split_ratio.clamp(0.28, 0.72)).round();
      let rw = (usable_w - lw).max(120.0);
      (pt, ph, lw, left_w + lw + SPLIT_DIVIDER_WIDTH, rw)
    } else {
      (top_inset, stage_h, stage_w, left_w, stage_w)
    };

    for (acc_id, entry) in st.warm_pool.iter_mut() {
      let is_primary = show_stage && st.active_account_id.as_deref() == Some(acc_id.as_str());
      let is_secondary =
        split_active && st.split_secondary_account_id.as_deref() == Some(acc_id.as_str());
      let should_show = is_primary || is_secondary;
      let Some(wv) = app.get_webview(&entry.webview_label) else {
        continue;
      };
      if should_show {
        let became_fg = !entry.is_foreground;
        let (bx, bw) = if is_secondary {
          (right_pane_x, right_pane_w)
        } else {
          (left_w, left_pane_w)
        };
        let _ = wv.set_bounds(tauri::Rect {
          position: LogicalPosition::new(bx, pane_top).into(),
          size: LogicalSize::new(bw, pane_h).into(),
        });
        let _ = wv.show();
        entry.is_foreground = true;
        let _ = wv.eval("window.__siteSetBgSuspended && window.__siteSetBgSuspended(false);");
        if became_fg && entry.ready {
          let _ = wv.eval(site_scripts::FOREGROUND_RESUME_REFLOW_JS);
        }
      } else {
        entry.is_foreground = false;
        {
          let _ = wv.hide();
          if st.store.settings.pause_background_connections {
            let _ = wv.eval("window.__siteSetBgSuspended && window.__siteSetBgSuspended(true);");
          }
        }
      }
    }
  }

  fn apply_sidebar_layout_smooth(app: &AppHandle, st: &mut InnerState) {
    let Some(main_win) = app.get_window("main") else {
      return;
    };
    if main_win.is_minimized().unwrap_or(false) {
      return;
    }
    let show_stage =
      st.active_section == "accounts" && !st.modal_open && st.active_account_id.is_some();
    let prev_x10 = st.sidebar_left_x10.load(std::sync::atomic::Ordering::Relaxed);
    let (target_left, top_inset, stage_w, stage_h) =
      Self::stage_bounds_for_window(app, st.sidebar_collapsed, st.mini_mode, st.measured_layout);
    if !show_stage || st.mini_mode || prev_x10 == u64::MAX {
      Self::apply_layout_locked(app, st);
      return;
    }
    let start_left = (prev_x10 as f64) / 10.0;
    if (start_left - target_left).abs() < 2.0 {
      Self::apply_layout_locked(app, st);
      return;
    }
    let split_active = st.split_secondary_account_id.as_deref().is_some_and(|sid| {
      st.active_account_id.as_deref() != Some(sid)
        && st.store.accounts.iter().any(|a| a.id == sid)
    });
    let primary_label = st
      .active_account_id
      .as_deref()
      .and_then(|id| st.warm_pool.get(id))
      .filter(|e| e.is_foreground)
      .map(|e| e.webview_label.clone());
    let secondary_label = if split_active {
      st.split_secondary_account_id
        .as_deref()
        .and_then(|id| st.warm_pool.get(id))
        .filter(|e| e.is_foreground)
        .map(|e| e.webview_label.clone())
    } else {
      None
    };
    let Some(primary_label) = primary_label else {
      Self::apply_layout_locked(app, st);
      return;
    };
    let win_w = target_left + stage_w;
    let split_ratio = st.split_ratio.clamp(0.28, 0.72);
    let (pane_top, pane_h) = if split_active {
      let split_header_h =
        SPLIT_HEADER_HEIGHT * (top_inset / (TOP_BAR_HEIGHT + ACCOUNT_SUBBAR_HEIGHT)).clamp(0.5, 2.5);
      (top_inset + split_header_h, (stage_h - split_header_h).max(160.0))
    } else {
      (top_inset, stage_h)
    };
    let my_gen = st
      .sidebar_anim_gen
      .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
      + 1;
    let anim_gen = Arc::clone(&st.sidebar_anim_gen);
    let left_x10 = Arc::clone(&st.sidebar_left_x10);
    let app_handle = app.clone();

    // 60fps cubic ease-out interpolation (~192ms, matching CSS 0.2s cubic-bezier(0.22, 1, 0.36, 1))
    // so WebView2 glides in lockstep with the sidebar without blank gaps or clipping.
    tokio::spawn(async move {
      const STEPS: u32 = 12;
      const FRAME_MS: u64 = 16;
      for step in 1..=STEPS {
        let t = (step as f64) / (STEPS as f64);
        let ease = 1.0 - (1.0 - t).powi(3);
        let cur_left = if step == STEPS {
          target_left
        } else {
          start_left + (target_left - start_left) * ease
        };
        {
          let mgr = app_handle.state::<Arc<AppManager>>();
          let _guard = mgr.inner.lock().await;
          if anim_gen.load(std::sync::atomic::Ordering::SeqCst) != my_gen {
            break;
          }
          left_x10.store(
            (cur_left * 10.0).round().max(0.0) as u64,
            std::sync::atomic::Ordering::Relaxed,
          );
          let cur_stage_w = (win_w - cur_left).max(200.0);
          if split_active {
            let usable_w = (cur_stage_w - SPLIT_DIVIDER_WIDTH).max(240.0);
            let lw = (usable_w * split_ratio).round();
            let rw = (usable_w - lw).max(120.0);
            let rx = cur_left + lw + SPLIT_DIVIDER_WIDTH;
            if let Some(pwv) = app_handle.get_webview(&primary_label) {
              let _ = pwv.set_bounds(tauri::Rect {
                position: LogicalPosition::new(cur_left, pane_top).into(),
                size: LogicalSize::new(lw, pane_h).into(),
              });
            }
            if let Some(ref sl) = secondary_label {
              if let Some(swv) = app_handle.get_webview(sl) {
                let _ = swv.set_bounds(tauri::Rect {
                  position: LogicalPosition::new(rx, pane_top).into(),
                  size: LogicalSize::new(rw, pane_h).into(),
                });
              }
            }
          } else if let Some(pwv) = app_handle.get_webview(&primary_label) {
            let _ = pwv.set_bounds(tauri::Rect {
              position: LogicalPosition::new(cur_left, pane_top).into(),
              size: LogicalSize::new(cur_stage_w, pane_h).into(),
            });
          }
        }
        if step < STEPS {
          tokio::time::sleep(Duration::from_millis(FRAME_MS)).await;
        }
      }
    });
  }

  pub async fn recompute_bounds(&self, app: &AppHandle) {
    let mut st = self.inner.lock().await;
    Self::apply_layout_locked(app, &mut st);
  }

  async fn eval_json(wv: &tauri::Webview, js: &str) -> Option<Value> {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let cell = Arc::new(std::sync::Mutex::new(Some(tx)));
    let inner = Arc::clone(&cell);
    wv.eval_with_callback(js, move |raw| {
      if let Some(sender) = inner.lock().unwrap().take() {
        let _ = sender.send(raw);
      }
    })
    .ok()?;
    let raw = tokio::time::timeout(Duration::from_millis(5000), rx)
      .await
      .ok()?
      .ok()?;
    if let Ok(inner_str) = serde_json::from_str::<String>(&raw) {
      if let Ok(v) = serde_json::from_str::<Value>(&inner_str) {
        return Some(v);
      }
    }
    serde_json::from_str::<Value>(&raw).ok()
  }

  fn is_valid_absolute_or_unc_download_path(p: &str) -> bool {
    let bytes = p.as_bytes();
    // Windows drive-rooted path: e.g. D:\Downloads or D:/Downloads (rejects drive-relative "D:foo")
    if bytes.len() >= 3
      && bytes[0].is_ascii_alphabetic()
      && bytes[1] == b':'
      && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
      return true;
    }
    // Windows UNC path: \\server\share or \\server\share\dir
    if let Some(rest) = p.strip_prefix("\\\\") {
      let mut parts = rest.split('\\').filter(|s| !s.is_empty());
      return parts.next().is_some() && parts.next().is_some();
    }
    // POSIX absolute path (for non-Windows hosts / tests)
    #[cfg(not(windows))]
    if p.starts_with('/') {
      return true;
    }
    false
  }

  fn validate_download_dir(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
      return Ok(String::new());
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
      return Err("La carpeta de descargas contiene caracteres no válidos".into());
    }
    if !Self::is_valid_absolute_or_unc_download_path(trimmed) {
      return Err("La carpeta de descargas debe ser una ruta absoluta (p. ej. D:\\Downloads) o UNC (p. ej. \\\\server\\share)".into());
    }
    let pb = PathBuf::from(trimmed);
    if pb.exists() {
      if !pb.is_dir() {
        return Err("Esa ruta es un archivo, no una carpeta".into());
      }
    } else if let Err(e) = fs::create_dir_all(&pb) {
      return Err(format!("No se puede crear o acceder a la carpeta de descargas: {e}"));
    }
    Ok(trimmed.to_string())
  }

  fn effective_downloads_dir(custom: &str) -> PathBuf {
    let trimmed = custom.trim();
    if !trimmed.is_empty() && Self::is_valid_absolute_or_unc_download_path(trimmed) {
      let pb = PathBuf::from(trimmed);
      if pb.is_dir() || (!pb.exists() && fs::create_dir_all(&pb).is_ok()) {
        return pb;
      }
    }
    dirs::download_dir().unwrap_or_else(|| std::env::temp_dir())
  }

  fn unique_downloads_dest(suggested: &str, custom_dir: &str) -> PathBuf {
    let dl_dir = Self::effective_downloads_dir(custom_dir);
    let _ = fs::create_dir_all(&dl_dir);
    let base_name = std::path::Path::new(suggested.trim())
      .file_name()
      .and_then(|s| s.to_str())
      .unwrap_or("");
    let raw_clean: String = base_name
      .chars()
      .filter(|c| !c.is_control())
      .map(|c| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        _ => c,
      })
      .collect();
    let clean = raw_clean.trim_start_matches('.').trim().to_string();
    let safe = if clean.is_empty() || clean == "." || clean == ".." {
      format!("site-file-{}", now_ms())
    } else {
      clean
    };
    let mut candidate = dl_dir.join(&safe);
    if !candidate.exists() {
      return candidate;
    }
    let stem = candidate
      .file_stem()
      .and_then(|s| s.to_str())
      .unwrap_or("site-file")
      .to_string();
    let ext = candidate
      .extension()
      .and_then(|s| s.to_str())
      .map(|s| s.to_string());
    for n in 1..999 {
      let name = match &ext {
        Some(e) => format!("{stem} ({n}).{e}"),
        None => format!("{stem} ({n})"),
      };
      candidate = dl_dir.join(name);
      if !candidate.exists() {
        return candidate;
      }
    }
    let ts_name = match &ext {
      Some(e) => format!("{stem}-{}.{e}", now_ms()),
      None => format!("{stem}-{}", now_ms()),
    };
    dl_dir.join(ts_name)
  }

  fn normalized_proxy_key(acc: &AccountRecord) -> String {
    acc
      .proxy_url
      .as_deref()
      .unwrap_or("")
      .trim()
      .to_lowercase()
  }

  fn effective_warm_limit(st: &InnerState) -> usize {
    if st.store.settings.isolate_same_proxy_keep_alive {
      return 1;
    }
    st.store.settings.same_proxy_warm_limit.clamp(1, MAX_WARM_VIEWS as i32) as usize
  }

  fn reclaim_idle_background_views_locked(
    app: &AppHandle,
    st: &mut InnerState,
    force_all: bool,
  ) -> usize {
    if !force_all && !st.store.settings.pause_background_connections {
      return 0;
    }
    let now = now_ms();
    let threshold_ms: i64 = if force_all { 0 } else { 4 * 60 * 1000 };
    let to_evict: Vec<String> = st
      .warm_pool
      .iter()
      .filter(|(acc_id, entry)| {
        if st.active_account_id.as_deref() == Some(acc_id.as_str()) {
          return false;
        }
        if st.split_secondary_account_id.as_deref() == Some(acc_id.as_str()) {
          return false;
        }
        if entry.is_foreground {
          return false;
        }
        if st.syncing_account_ids.contains(*acc_id) {
          return false;
        }
        force_all || (now - entry.last_used_ms >= threshold_ms)
      })
      .map(|(k, _)| k.clone())
      .collect();
    let count = to_evict.len();
    for id in to_evict {
      if let Some(rem) = st.warm_pool.remove(&id) {
        if let Some(wv) = app.get_webview(&rem.webview_label) {
          let _ = wv.close();
        }
      }
    }
    count
  }

  fn release_same_proxy_peers_locked(
    app: &AppHandle,
    st: &mut InnerState,
    target_id: &str,
    reserving: bool,
  ) {
    let Some(target) = st.store.accounts.iter().find(|a| a.id == target_id).cloned() else {
      return;
    };
    let limit = Self::effective_warm_limit(st);
    let tp = Self::normalized_proxy_key(&target);
    let extra = if reserving && !st.warm_pool.contains_key(target_id) {
      1
    } else {
      0
    };
    loop {
      let same_group: Vec<String> = st
        .warm_pool
        .keys()
        .filter(|id| {
          st.store
            .accounts
            .iter()
            .find(|a| &a.id == *id)
            .map(Self::normalized_proxy_key)
            .unwrap_or_default()
            == tp
        })
        .cloned()
        .collect();
      if same_group.len() + extra <= limit {
        break;
      }
      let victim = same_group
        .into_iter()
        .filter(|id| {
          id != target_id
            && st.active_account_id.as_deref() != Some(id.as_str())
        })
        .min_by_key(|id| st.warm_pool.get(id).map(|e| e.last_used_ms).unwrap_or(0));
      let Some(vid) = victim else { break };
      if let Some(removed) = st.warm_pool.remove(&vid) {
        if let Some(wv) = app.get_webview(&removed.webview_label) {
          let _ = wv.close();
        }
      }
    }
  }

  /// 构造 WebView2 `--proxy-server` 参数，避免 `additional_browser_args` 覆盖 `wry` 的 `proxy_url`
  fn format_webview2_proxy_server_arg(proxy: &Url) -> Option<String> {
    let (scheme, default_port) = match proxy.scheme() {
      "socks5" | "socks5h" => ("socks5", 1080u16),
      "http" => ("http", 8080u16),
      "https" => ("https", 443u16),
      _ => return None,
    };
    let host = proxy.host_str()?.trim();
    if host.is_empty()
      || !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
    {
      return None;
    }
    let port = proxy.port_or_known_default().unwrap_or(default_port);
    Some(format!("--proxy-server={scheme}://{host}:{port}"))
  }

  /// 解析当前生效的 Windows WebView2 GPU 渲染模式（命令行/环境变量优先，其次读取设置）
  pub fn resolve_effective_gpu_mode(saved_mode: &str) -> &'static str {
    let cli_disable_gpu = std::env::args().any(|a| a == "--disable-gpu" || a == "--software-gpu");
    if cli_disable_gpu
      || matches!(
        std::env::var("SITE_DISABLE_GPU").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
      )
    {
      return "software";
    }
    if let Ok(env_mode) = std::env::var("SITE_GPU_MODE") {
      match env_mode.trim().to_ascii_lowercase().as_str() {
        "software" | "disable" | "cpu" => return "software",
        "hardware" | "d3d11" | "force" => return "hardware",
        "auto" => return "auto",
        _ => {}
      }
    }
    match saved_mode.trim() {
      "software" => "software",
      "hardware" => "hardware",
      _ => "auto",
    }
  }

  /// 返回对应 GPU 渲染模式的 WebView2 启动参数（供 manager 与所有账号 WebView2 共用）
  pub fn gpu_browser_args_for_mode(mode: &str) -> &'static str {
    match mode {
      "software" => "--disable-gpu --disable-gpu-compositing",
      "hardware" => "--ignore-gpu-blocklist --use-angle=d3d11",
      _ => "",
    }
  }

  pub fn effective_gpu_mode_sync(&self) -> &'static str {
    let saved = self
      .inner
      .try_lock()
      .map(|st| st.store.settings.windows_gpu_mode.clone())
      .unwrap_or_else(|_| "auto".to_string());
    Self::resolve_effective_gpu_mode(&saved)
  }

  /// 判断 `window.open` / `target="_blank"` 是否应保留在 WebView2 应用内弹窗（仅 Site 域与 OAuth 授权流），
  /// 其余外部链接（如 GitHub 仓库、文档、网盘/文件直链）直接交由系统默认浏览器打开。
  fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let pattern = pattern.trim().to_ascii_lowercase();
    if pattern == "*" {
      return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
      return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    host == pattern
  }

  fn is_in_app_popup_url(url: &Url, site: Option<&SiteRecord>) -> bool {
    let scheme = url.scheme();
    if scheme == "about" {
      return true;
    }
    if scheme != "https" && scheme != "http" {
      return false;
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if let Some(site) = site {
      if site.allowed_hosts.is_empty() {
        return true;
      }
      if let Ok(home) = Url::parse(&site.home_url) {
        if let Some(home_host) = home.host_str() {
          if Self::host_matches_pattern(&host, home_host)
            || Self::host_matches_pattern(&host, &format!("*.{home_host}"))
          {
            return true;
          }
        }
      }
      if site
        .allowed_hosts
        .iter()
        .any(|pat| Self::host_matches_pattern(&host, pat))
      {
        return true;
      }
    }
    let sso_hosts = [
      "accounts.google.com",
      "login.microsoftonline.com",
      "login.live.com",
      "appleid.apple.com",
      "idmsa.apple.com",
      "meta.com",
      "www.meta.com",
      "facebook.com",
      "www.facebook.com",
    ];
    if sso_hosts.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
      return true;
    }
    let full = url.as_str().to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();
    path.starts_with("/oauth")
      || path.contains("/oauth/")
      || path.starts_with("/authorize")
      || path.starts_with("/auth/")
      || path.starts_with("/login")
      || path.starts_with("/signin")
      || path.starts_with("/connect")
      || full.contains("client_id=")
      || full.contains("redirect_uri=")
      || full.contains("response_type=")
      || full.contains("oauth_token=")
  }

  /// 组合账号 WebView2 的启动参数，确保代理参数、GPU 渲染模式与默认禁用项同时生效
  fn build_account_browser_args_with_gpu(proxy: Option<&Url>, gpu_mode: &str) -> String {
    let mut args = String::from(
      "--disable-popup-blocking --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
    );
    let gpu_args = Self::gpu_browser_args_for_mode(gpu_mode);
    if !gpu_args.is_empty() {
      args.push(' ');
      args.push_str(gpu_args);
    }
    if let Some(proxy_arg) = proxy.and_then(Self::format_webview2_proxy_server_arg) {
      args.push(' ');
      args.push_str(&proxy_arg);
    }
    args
  }

  #[cfg_attr(not(test), allow(dead_code))]
  fn build_account_browser_args(proxy: Option<&Url>) -> String {
    Self::build_account_browser_args_with_gpu(proxy, "auto")
  }

  async fn ensure_account_view(
    self: &Arc<Self>,
    app: &AppHandle,
    account_id: &str,
    foreground: bool,
  ) -> Result<String, String> {
    let (existing_label, acc, site, profile_dir, sidebar_collapsed, mini_mode, measured_layout, saved_gpu_mode) = {
      let mut st = self.inner.lock().await;
      let acc = st
        .store
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .cloned()
        .ok_or_else(|| "La cuenta no existe".to_string())?;
      if let Some(entry) = st.warm_pool.get_mut(account_id) {
        entry.last_used_ms = now_ms();
        let lbl = entry.webview_label.clone();
        if foreground {
          Self::apply_layout_locked(app, &mut st);
        }
        return Ok(lbl);
      }
      Self::release_same_proxy_peers_locked(app, &mut st, account_id, true);
      while st.warm_pool.len() >= MAX_WARM_VIEWS {
        let victim = st
          .warm_pool
          .iter()
          .filter(|(k, _)| {
            k.as_str() != account_id
              && st.active_account_id.as_deref() != Some(k.as_str())
              && st.split_secondary_account_id.as_deref() != Some(k.as_str())
          })
          .min_by_key(|(_, e)| e.last_used_ms)
          .map(|(k, _)| k.clone());
        let Some(vid) = victim else { break };
        if let Some(rem) = st.warm_pool.remove(&vid) {
          if let Some(wv) = app.get_webview(&rem.webview_label) {
            let _ = wv.close();
          }
        }
      }
      let site = acc
        .site_id
        .as_deref()
        .and_then(|sid| st.store.sites.iter().find(|x| x.id == sid).cloned())
        .or_else(|| st.store.sites.first().cloned());
      let prof = safe_profile_dir(&st.user_data_dir, &acc.id)?;
      let _ = fs::create_dir_all(&prof);
      (
        None::<String>,
        acc,
        site,
        prof,
        st.sidebar_collapsed,
        st.mini_mode,
        st.measured_layout,
        st.store.settings.windows_gpu_mode.clone(),
      )
    };
    let _ = existing_label;

    let label = format!("acc-{}", acc.id);
    let main_win = app
      .get_window("main")
      .ok_or_else(|| "La ventana principal no existe".to_string())?;
    let (left_w, top_inset, stage_w, stage_h) =
      Self::stage_bounds_for_window(app, sidebar_collapsed, mini_mode, measured_layout);

    // 在创建 WebviewBuilder 前先解析并启动/复用本地代理中转；
    // wry v0.58 在显式传入 additional_browser_args 时会跳过自动拼接 proxy_url 生成的 --proxy-server。
    let resolved_proxy: Option<Url> = if let Some(px) =
      acc.proxy_url.as_deref().filter(|s| !s.trim().is_empty())
    {
      // 带认证的 SOCKS5/HTTP 代理无法被 WebView2 直接使用；
      // 经由本地无认证回环中转服务完成上游认证（见 proxy_relay.rs）。
      let effective = match parse_authenticated_upstream(px) {
        Some(upstream) => {
          let key = px.trim().to_string();
          // 切换代理时复用该账号已有的中转端口：
          // 原地替换上游可保持 WebView2 代理地址不变，重建视图即可生效而无需重启应用。
          let existing = {
            let mut st = self.inner.lock().await;
            match st.proxy_relays.get_mut(&acc.id) {
              Some(relay) => {
                if relay.key != key {
                  relay.swap_upstream(upstream.clone(), key.clone());
                }
                Some(relay.port)
              }
              None => None,
            }
          };
          match existing {
            Some(port) => Some(format!("socks5://127.0.0.1:{port}")),
            None => match ProxyRelay::start(upstream, key).await {
              Ok(relay) => {
                let port = relay.port;
                let mut st = self.inner.lock().await;
                if let Some(old) = st.proxy_relays.insert(acc.id.clone(), relay) {
                  old.stop();
                }
                Some(format!("socks5://127.0.0.1:{port}"))
              }
              Err(_) => None,
            },
          }
        }
        None => Some(px.trim().to_string()),
      };
      effective.and_then(|eff| Url::parse(&eff).ok())
    } else {
      None
    };

    let gpu_mode = Self::resolve_effective_gpu_mode(&saved_gpu_mode);
    let browser_args = Self::build_account_browser_args_with_gpu(resolved_proxy.as_ref(), gpu_mode);

    let home_url = site
      .as_ref()
      .map(|x| x.home_url.clone())
      .filter(|u| Url::parse(u).is_ok())
      .unwrap_or_else(|| "about:blank".to_string());
    let url = Url::parse(&home_url).unwrap_or_else(|_| Url::parse("about:blank").unwrap());
    let site_for_popup = site.clone();
    let mut builder = tauri::webview::WebviewBuilder::new(
      label.clone(),
      tauri::WebviewUrl::External(url),
    )
    .disable_drag_drop_handler()
    .data_directory(profile_dir)
    .focused(foreground)
    .additional_browser_args(&browser_args)
    .on_new_window(move |url, _features| {
      if Self::is_in_app_popup_url(&url, site_for_popup.as_ref()) {
        tauri::webview::NewWindowResponse::Allow
      } else {
        if is_safe_external_http_url(url.as_str()) {
          let _ = open::that(url.as_str());
        }
        tauri::webview::NewWindowResponse::Deny
      }
    })
    .initialization_script(site_scripts::BACKGROUND_RAF_INIT_JS)
    .initialization_script(site_scripts::BACKGROUND_SUSPEND_INIT_JS);

    if let Some(ua) = site
      .as_ref()
      .and_then(|x| x.user_agent.as_deref())
      .filter(|s| !s.trim().is_empty())
    {
      builder = builder.user_agent(ua.trim());
    }
    if let Some(tz) = acc.timezone.as_deref().filter(|s| !s.trim().is_empty()) {
      builder = builder.initialization_script(&site_scripts::timezone_override_js(tz));
    }

    let mgr_dl = Arc::clone(self);
    let app_dl = app.clone();
    builder = builder.on_download(move |_wv, event| {
      mgr_dl.handle_download_event(&app_dl, event)
    });

    let mgr_load = Arc::clone(self);
    let app_load = app.clone();
    let acc_id_load = acc.id.clone();
    builder = builder.on_page_load(move |_wv, payload| {
      if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
        let mgr_c = Arc::clone(&mgr_load);
        let app_c = app_load.clone();
        let aid = acc_id_load.clone();
        tauri::async_runtime::spawn(async move {
          {
            let mut st = mgr_c.inner.lock().await;
            if let Some(e) = st.warm_pool.get_mut(&aid) {
              e.ready = true;
            }
          }
          mgr_c.probe_account_view(&app_c, &aid).await;
        });
      }
    });

    let wv = main_win
      .add_child(
        builder,
        LogicalPosition::new(left_w, top_inset),
        LogicalSize::new(stage_w, stage_h),
      )
      .map_err(|e| format!("No se pudo crear la vista de la cuenta: {e}"))?;

    // Windows WebView2: Chromium's DownloadRequestLimiter silently blocks the 2nd+
    // programmatic download in the same session when the MultipleAutomaticDownloads
    // permission prompt is suppressed. Explicitly allow only that permission kind.
    #[cfg(windows)]
    {
      let _ = wv.with_webview(|platform_wv| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
          COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
          COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION,
          COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        };
        use webview2_com::PermissionRequestedEventHandler;
        if let Ok(core) = platform_wv.controller().CoreWebView2() {
          let handler = PermissionRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
              let mut kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
              if args.PermissionKind(&mut kind).is_ok()
                && kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS
              {
                let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
              }
            }
            Ok(())
          }));
          let mut token: i64 = 0;
          let _ = core.add_PermissionRequested(&handler, &mut token);
        }
      });
    }

    if !foreground {
      let _ = wv.hide();
    }

    {
      let mut st = self.inner.lock().await;
      st.warm_pool.insert(
        acc.id.clone(),
        WarmEntry {
          account_id: acc.id.clone(),
          webview_label: label.clone(),
          ready: false,
          is_foreground: foreground,
          last_used_ms: now_ms(),
        },
      );
      Self::apply_layout_locked(app, &mut st);
    }
    self.emit_snapshot(app).await;
    Ok(label)
  }

  fn handle_download_event(
    self: &Arc<Self>,
    app: &AppHandle,
    event: tauri::webview::DownloadEvent<'_>,
  ) -> bool {
    match event {
      tauri::webview::DownloadEvent::Requested { url, destination } => {
        let suggested = destination
          .file_name()
          .and_then(|n| n.to_str())
          .map(|s| s.to_string())
          .or_else(|| {
            url
              .path_segments()
              .and_then(|s| s.last())
              .filter(|s| !s.is_empty())
              .map(|s| s.to_string())
          })
          .unwrap_or_else(|| format!("site-file-{}", now_ms()));
        let custom_dir = self
          .download_dir_cache
          .read()
          .ok()
          .map(|g| g.clone())
          .unwrap_or_default();
        let dest = Self::unique_downloads_dest(&suggested, &custom_dir);
        *destination = dest.clone();
        let dl_id = uuid::Uuid::new_v4().to_string();
        let url_key = url.as_str().to_string();
        let fname = dest
          .file_name()
          .and_then(|n| n.to_str())
          .unwrap_or("file")
          .to_string();
        let path_str = dest.to_string_lossy().to_string();

        // Register synchronously BEFORE returning so fast/small files cannot race Finished ahead of Requested.
        if let Ok(mut tracker) = self.download_tracker.lock() {
          tracker.pending.push_back(PendingDownloadEntry {
            id: dl_id.clone(),
            url: url_key,
            dest: dest.clone(),
          });
          while tracker.pending.len() > 64 {
            tracker.pending.pop_front();
          }
          if tracker.finished.len() > 64 {
            tracker.finished.clear();
          }
        }

    let mgr = Arc::clone(self);
        let app_c = app.clone();
        tauri::async_runtime::spawn(async move {
          let early_finished = mgr
            .download_tracker
            .lock()
            .ok()
            .and_then(|mut t| t.finished.remove(&dl_id));

          let initial_done = {
            let mut st = mgr.inner.lock().await;
            let (status, final_path_str, recv, tot, err) =
              if let Some((final_path, success)) = early_finished {
                let sz = fs::metadata(&final_path).map(|m| m.len() as i64).unwrap_or(0);
                if success {
                  ("done".to_string(), final_path.to_string_lossy().to_string(), sz, sz, None)
                } else {
                  (
                    "error".to_string(),
                    final_path.to_string_lossy().to_string(),
                    sz,
                    0,
                    Some("Descarga incompleta".to_string()),
                  )
                }
              } else {
                ("downloading".to_string(), path_str, 0, 0, None)
              };
            let is_done = status != "downloading";
            st.downloads.insert(
              0,
              DownloadItemRecord {
                id: dl_id.clone(),
                filename: fname,
                path: final_path_str,
                received_bytes: recv,
                total_bytes: tot,
                status,
                error: err,
                updated_at_ms: now_ms(),
              },
            );
            if st.downloads.len() > 12 {
              st.downloads.truncate(12);
            }
            is_done
          };
          mgr.emit_snapshot(&app_c).await;
          if initial_done {
            return;
          }

          // Poll on-disk file growth every 180ms while downloading.
          // Also acts as a completion fallback for WebView2 dangerous-extension files (e.g. .js/.bat/.ps1)
          // where the final file is already written and renamed on disk (no .crdownload) but WebView2's
          // suppressed SmartScreen prompt prevents StateChanged from firing COMPLETED.
          let mut last_size: i64 = 0;
          let mut last_mtime: Option<std::time::SystemTime> = None;
          let mut stable_ticks: u32 = 0;
          let mut total_ticks: u32 = 0;
          loop {
            tokio::time::sleep(Duration::from_millis(180)).await;
            total_ticks = total_ticks.saturating_add(1);
            let late_finished = mgr
              .download_tracker
              .lock()
              .ok()
              .and_then(|mut t| t.finished.remove(&dl_id));
            let mut changed = false;
            let still_active = {
              let mut st = mgr.inner.lock().await;
              if let Some(item) = st.downloads.iter_mut().find(|d| d.id == dl_id) {
                if item.status != "downloading" {
                  false
                } else if total_ticks >= 1500 {
                  // Safety cap (~4.5 min) so abandoned/unnotified downloads do not poll forever
                  if let Ok(mut tracker) = mgr.download_tracker.lock() {
                    tracker.pending.retain(|e| e.id != dl_id);
                  }
                  false
                } else if let Some((final_path, success)) = late_finished {
                  let final_size = fs::metadata(&final_path).map(|m| m.len() as i64).unwrap_or(0);
                  item.path = final_path.to_string_lossy().to_string();
                  if success {
                    item.status = "done".into();
                    item.received_bytes = final_size.max(item.received_bytes);
                    item.total_bytes = final_size.max(item.total_bytes);
                    item.error = None;
                  } else if item.status != "canceled" {
                    item.status = "error".into();
                    item.error = Some("Descarga incompleta".into());
                  }
                  item.updated_at_ms = now_ms();
                  changed = true;
                  false
                } else {
                  if let Ok(meta) = fs::metadata(&item.path) {
                    let sz = meta.len() as i64;
                    let mt = meta.modified().ok();
                    if sz != item.received_bytes {
                      item.received_bytes = sz;
                      item.updated_at_ms = now_ms();
                      changed = true;
                    }
                    let crdl = PathBuf::from(format!("{}.crdownload", item.path));
                    if sz > 0 && !crdl.exists() {
                      if sz == last_size && mt == last_mtime {
                        stable_ticks = stable_ticks.saturating_add(1);
                      } else {
                        last_size = sz;
                        last_mtime = mt;
                        stable_ticks = 0;
                      }
                      // ~2.5s of unchanged finalized file with no .crdownload sibling and readable handle
                      if stable_ticks >= 14 && fs::File::open(&item.path).is_ok() {
                        item.status = "done".into();
                        item.received_bytes = sz;
                        item.total_bytes = sz;
                        item.error = None;
                        item.updated_at_ms = now_ms();
                        changed = true;
                        if let Ok(mut tracker) = mgr.download_tracker.lock() {
                          tracker.pending.retain(|e| e.id != dl_id);
                        }
                        false
                      } else {
                        true
                      }
                    } else {
                      stable_ticks = 0;
                      true
                    }
                  } else {
                    stable_ticks = 0;
                    true
                  }
                }
              } else {
                false
              }
            };
            if changed {
              mgr.emit_snapshot(&app_c).await;
            }
            if !still_active {
              break;
            }
          }
        });
        true
      }
      tauri::webview::DownloadEvent::Finished { url, path, success } => {
        let url_key = url.as_str().to_string();
        let matched = self.download_tracker.lock().ok().and_then(|mut tracker| {
          let idx = path
            .as_ref()
            .and_then(|p| tracker.pending.iter().position(|e| &e.dest == p))
            .or_else(|| tracker.pending.iter().position(|e| e.url == url_key))
            .or_else(|| {
              let target_name = path.as_ref().and_then(|p| p.file_name())?;
              tracker
                .pending
                .iter()
                .position(|e| e.dest.file_name() == Some(target_name))
            })?;
          let entry = tracker.pending.remove(idx)?;
          let final_path = path.unwrap_or(entry.dest);
          tracker
            .finished
            .insert(entry.id.clone(), (final_path.clone(), success));
          Some((entry.id, final_path))
        });

        let Some((dl_id, final_path)) = matched else {
          return true;
        };

    let mgr = Arc::clone(self);
        let app_c = app.clone();
        tauri::async_runtime::spawn(async move {
          let updated = {
            let mut st = mgr.inner.lock().await;
            let final_size = fs::metadata(&final_path).map(|m| m.len() as i64).unwrap_or(0);
            if let Some(item) = st.downloads.iter_mut().find(|d| d.id == dl_id) {
              if let Ok(mut tracker) = mgr.download_tracker.lock() {
                tracker.finished.remove(&dl_id);
              }
              item.path = final_path.to_string_lossy().to_string();
              if success {
                item.status = "done".into();
                item.received_bytes = final_size.max(item.received_bytes);
                item.total_bytes = final_size.max(item.total_bytes);
                item.error = None;
              } else if item.status != "canceled" && item.status != "done" {
                item.status = "error".into();
                item.error = Some("Descarga incompleta".into());
              }
              item.updated_at_ms = now_ms();
              true
            } else {
              false
            }
          };
          if updated {
            mgr.emit_snapshot(&app_c).await;
          }
        });
        true
      }
      _ => true,
    }
  }








  pub async fn probe_account_view(self: &Arc<Self>, _app: &AppHandle, _account_id: &str) {}

  pub async fn run_startup_tasks(self: &Arc<Self>, app: &AppHandle) {
    let active = {
      let st = self.inner.lock().await;
      st.active_account_id.clone()
    };
    if let Some(aid) = active {
      let _ = self.ensure_account_view(app, &aid, true).await;
    }
    // 5s live probe loop (foreground + lightweight background needs_auth check; throttles 4x when hidden & idle)
    let mgr_probe = Arc::clone(self);
    let app_probe = app.clone();
    tauri::async_runtime::spawn(async move {
      let mut idle_ticks: u32 = 0;
      loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let window_hidden = app_probe
          .get_window("main")
          .map(|w| !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false))
          .unwrap_or(true);
        let (fg, bg_ids, has_active_work) = {
          let st = mgr_probe.inner.lock().await;
          let fg = st.active_account_id.clone();
          let bgs: Vec<String> = st
            .warm_pool
            .iter()
            .filter(|(k, e)| Some((*k).clone()) != fg && e.ready)
            .map(|(k, _)| k.clone())
            .collect();
          let active_work = false;
          (fg, bgs, active_work)
        };
        if window_hidden && !has_active_work {
          idle_ticks = idle_ticks.wrapping_add(1);
          if idle_ticks % 4 != 0 {
            continue;
          }
        } else {
          idle_ticks = 0;
        }
        if let Some(id) = fg {
          mgr_probe.probe_account_view(&app_probe, &id).await;
        }
        for bg in bg_ids {
        }
        let freed = {
          let mut st = mgr_probe.inner.lock().await;
          Self::reclaim_idle_background_views_locked(&app_probe, &mut st, false)
        };
        if freed > 0 {
          let _ = mgr_probe.emit_snapshot(&app_probe).await;
        }
      }
    });

    // Startup 3.5s silent update check + 30-minute background polling
    let mgr_upd = Arc::clone(self);
    let app_upd = app.clone();
    tauri::async_runtime::spawn(async move {
      tokio::time::sleep(Duration::from_millis(3500)).await;
      loop {
        let enabled = mgr_upd.inner.lock().await.store.settings.auto_check_updates;
        if enabled {
          let _ = mgr_upd.perform_update_check(&app_upd, true).await;
        }
        tokio::time::sleep(Duration::from_secs(1800)).await;
      }
    });

    // Optional startup auto-warmup for signed-in accounts
    let mgr_warm = Arc::clone(self);
    let app_warm = app.clone();
    tauri::async_runtime::spawn(async move {
      tokio::time::sleep(Duration::from_millis(4500)).await;
      let enabled = mgr_warm.inner.lock().await.store.settings.auto_warmup_on_start;
      if enabled {
        let _ = mgr_warm.warmup_account_containers(&app_warm, None).await;
      }
    });

  }

  pub async fn perform_update_check(&self, app: &AppHandle, silent: bool) -> ManagerSnapshot {
    let ver = {
      let mut st = self.inner.lock().await;
      if st.update_state.status == "downloading" || st.update_state.status == "installing" {
        return self.make_snapshot_locked(&st);
      }
      st.update_state.status = "checking".into();
      st.update_state.message = Some("Buscando la última versión en GitHub…".into());
      st.update_state.current_version.clone()
    };
    self.emit_snapshot(app).await;
    let res = fetch_latest_github_release(&ver).await;
    {
      let mut st = self.inner.lock().await;
      st.update_state = res.clone();
      if !silent {
        if res.has_update {
          st.notice = Some(format!(
            "Nueva versión v{}: pulsa «Actualizar» para instalarla",
            res.latest_version.as_deref().unwrap_or("")
          ));
        } else if let Some(msg) = &res.message {
          st.notice = Some(msg.clone());
        }
      }
    }
    self.emit_snapshot(app).await
  }

  pub async fn dispatch(
    self: &Arc<Self>,
    app: &AppHandle,
    method: &str,
    args: Vec<Value>,
  ) -> Result<Value, String> {
    let arg0 = args.first().cloned().unwrap_or(Value::Null);
    let arg1 = args.get(1).cloned().unwrap_or(Value::Null);
    let arg2 = args.get(2).cloned().unwrap_or(Value::Null);

    match method {
      "getSnapshot" => {
        let st = self.inner.lock().await;
        Ok(serde_json::to_value(self.make_snapshot_locked(&st)).unwrap_or(Value::Null))
      }

      "setSection" => {
        let sec = arg0.as_str().unwrap_or("accounts").to_string();
        let active_to_open = {
          let mut st = self.inner.lock().await;
          st.active_section = sec.clone();
          st.notice = None;
          if sec == "accounts" {
            st.active_account_id.clone()
          } else {
            None
          }
        };
        if let Some(aid) = active_to_open {
          let _ = self.ensure_account_view(app, &aid, true).await;
        }
        {
          let mut st = self.inner.lock().await;
          Self::apply_layout_locked(app, &mut st);
        }
        if sec == "accounts" {
          self.schedule_layout_watchdog(app);
        }
        Ok(serde_json::to_value(self.emit_snapshot(app).await).unwrap())
      }

      "setModalOpen" => {
        let open = arg0.as_bool().unwrap_or(false);
        {
          let mut st = self.inner.lock().await;
          st.modal_open = open;
          Self::apply_layout_locked(app, &mut st);
        }
        if !open {
          self.schedule_layout_watchdog(app);
        }
        Ok(Value::Bool(true))
      }

      "setSidebarCollapsed" => {
        let collapsed = arg0.as_bool().unwrap_or(false);
        {
          let mut st = self.inner.lock().await;
          st.sidebar_collapsed = collapsed;
          Self::apply_sidebar_layout_smooth(app, &mut st);
        }
        Ok(Value::Bool(true))
      }

      "reportStageLayout" => {
        let num = |k: &str| {
          arg0
            .get(k)
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && *v > 0.0)
        };
        if let (Some(vw), Some(vh)) = (num("viewportWidth"), num("viewportHeight")) {
          let mut st = self.inner.lock().await;
          let prev = st.measured_layout;
          // Keep the last good value for anything the current view can't
          // measure (collapsed sidebar, mini mode, non-account section).
          let prev_sw = prev.and_then(|p| p.sidebar_width);
          let next_sw = num("sidebarWidth").or(prev_sw);
          let prev_st = prev.and_then(|p| p.stage_top);
          let next_st = num("stageTop").or(prev_st);
          let prev_tb = prev.and_then(|p| p.top_bar_height);
          let next_tb = num("topBarHeight").or(prev_tb);
          let prev_vw = prev.map(|p| p.viewport_width);
          let prev_vh = prev.map(|p| p.viewport_height);
          let viewport_changed = prev_vw.map(|v| (v - vw).abs() > 1.0).unwrap_or(true)
            || prev_vh.map(|v| (v - vh).abs() > 1.0).unwrap_or(true);
          let sidebar_changed = match (prev_sw, next_sw) {
            (Some(a), Some(b)) => (a - b).abs() > 1.5,
            _ => false,
          };
          let stage_top_changed = match (prev_st, next_st) {
            (Some(a), Some(b)) => (a - b).abs() > 1.0,
            (None, Some(_)) => true,
            _ => false,
          };
          let top_bar_changed = match (prev_tb, next_tb) {
            (Some(a), Some(b)) => (a - b).abs() > 1.0,
            (None, Some(_)) => true,
            _ => false,
          };
          st.measured_layout = Some(MeasuredStageLayout {
            sidebar_width: next_sw,
            stage_top: next_st,
            top_bar_height: next_tb,
            viewport_width: vw,
            viewport_height: vh,
          });
          if sidebar_changed && !viewport_changed && !stage_top_changed && !top_bar_changed {
            Self::apply_sidebar_layout_smooth(app, &mut st);
          } else if viewport_changed || stage_top_changed || top_bar_changed {
            Self::apply_layout_locked(app, &mut st);
          }
        }
        Ok(Value::Bool(true))
      }

      "startWindowDrag" => {
        if let Some(win) = app.get_window("main") {
          let _ = win.start_dragging();
        }
        Ok(Value::Bool(true))
      }

      "toggleWindowZoom" => {
        if let Some(win) = app.get_window("main") {
          if win.is_maximized().unwrap_or(false) {
            let _ = win.unmaximize();
          } else {
            let _ = win.maximize();
          }
        }
        Ok(Value::Bool(true))
      }

      "setMiniMode" => {
        let next = arg0.as_bool().unwrap_or(false);
        let mut st = self.inner.lock().await;
        if next != st.mini_mode {
          st.mini_mode = next;
          if let Some(win) = app.get_window("main") {
            if next {
              if let (Ok(sz), Ok(sf)) = (win.inner_size(), win.scale_factor()) {
                let sf = sf.max(0.5);
                st.pre_mini_size = Some(((sz.width as f64) / sf, (sz.height as f64) / sf));
              }
              let _ = win.unmaximize();
              let _ = win.set_min_size(Some(tauri::Size::Logical(LogicalSize::new(360.0, 500.0))));
              let _ = win.set_size(tauri::Size::Logical(LogicalSize::new(420.0, 680.0)));
              let _ = win.set_always_on_top(true);
            } else {
              let _ = win.set_always_on_top(false);
              let _ = win.set_min_size(Some(tauri::Size::Logical(LogicalSize::new(980.0, 640.0))));
              let (rw, rh) = st.pre_mini_size.unwrap_or((1360.0, 880.0));
              let _ = win.set_size(tauri::Size::Logical(LogicalSize::new(rw, rh)));
            }
          }
          Self::apply_layout_locked(app, &mut st);
        }
        Ok(json!({ "mini": st.mini_mode }))
      }

      "setSplitView" => {
        let raw_id = arg0.as_str().unwrap_or("").trim().to_string();
        let raw_ratio = arg1.as_f64().unwrap_or(-1.0);
        let ensure_id: Option<String> = {
          let mut st = self.inner.lock().await;
          if raw_ratio > 0.0 {
            st.split_ratio = raw_ratio.clamp(0.28, 0.72);
          }
          if raw_id.is_empty() {
            st.split_secondary_account_id = None;
            None
          } else if st.store.accounts.iter().any(|a| a.id == raw_id)
            && st.active_account_id.as_deref() != Some(raw_id.as_str())
          {
            st.split_secondary_account_id = Some(raw_id.clone());
            Some(raw_id)
          } else {
            None
          }
        };
        if let Some(sec_id) = ensure_id {
          let _ = self.ensure_account_view(app, &sec_id, true).await;
        }
        let mut st = self.inner.lock().await;
        Self::apply_layout_locked(app, &mut st);
        Ok(json!({
          "secondaryAccountId": st.split_secondary_account_id,
          "ratio": st.split_ratio
        }))
      }

      "setActiveSiteZoom" => {
        let delta = arg0.as_f64().unwrap_or(0.0);
        let (acc_id, next_zoom) = {
          let mut st = self.inner.lock().await;
          let Some(id) = st.active_account_id.clone() else {
            return Ok(json!({ "zoomPercent": 100 }));
          };
          let cur = st.active_zoom.get(&id).copied().unwrap_or(1.0);
          let next = if delta == 0.0 { 1.0 } else { (cur + delta).clamp(0.6, 1.8) };
          st.active_zoom.insert(id.clone(), next);
          (id, next)
        };
        if let Some(wv) = self.active_site_webview(app).await {
          let _ = wv.eval(&format!("document.documentElement.style.zoom = '{next_zoom:.2}';"));
        }
        let _ = acc_id;
        Ok(json!({ "zoomPercent": (next_zoom * 100.0).round() as i64 }))
      }

      "freeBackgroundMemory" => {
        let (freed, warm_count) = {
          let mut st = self.inner.lock().await;
          let f = Self::reclaim_idle_background_views_locked(app, &mut st, true);
          (f, st.warm_pool.len())
        };
        if freed > 0 {
          let _ = self.emit_snapshot(app).await;
        }
        Ok(json!({ "freed": freed, "warmCount": warm_count }))
      }

      "setNativeLanguage" => {
        let raw = arg0.as_str().unwrap_or("").trim().to_string();
        if !crate::native_i18n::NativeLang::is_valid_pref(&raw) {
          return Err(format!("unsupported native language: {raw}"));
        }
        let changed = {
          let mut st = self.inner.lock().await;
          if st.store.settings.native_language == raw {
            false
          } else {
            st.store.settings.native_language = raw.clone();
            save_store_atomic(&st.store, &st.store_path);
            true
          }
        };
        if changed {
          crate::refresh_tray_menu(app, crate::native_i18n::NativeLang::from_pref(&raw));
        }
        Ok(json!({ "ok": true, "changed": changed }))
      }

      "sendTestNotification" => {
        let (test_title, test_body) = self.native_lang().await.test_notification();
        match app
          .notification()
          .builder()
          .title(test_title)
          .body(test_body)
          .show()
        {
          Ok(_) => Ok(json!({ "ok": true })),
          Err(e) => Ok(json!({ "ok": false, "error": format!("Notificación fallida: {e}") })),
        }
      }



      "createSite" | "updateSite" => {
        let is_update = method == "updateSite";
        let name = arg0.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let home_url = arg0.get("homeUrl").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if name.is_empty() {
          return Err("El sitio necesita un nombre".into());
        }
        let parsed = Url::parse(&home_url).map_err(|e| format!("URL de inicio invalida: {e}"))?;
        if parsed.scheme() != "https" && parsed.scheme() != "http" {
          return Err("La URL de inicio debe ser http:// o https://".into());
        }
        let allowed_hosts: Vec<String> = arg0
          .get("allowedHosts")
          .and_then(|v| v.as_array())
          .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase())).filter(|s| !s.is_empty()).collect())
          .unwrap_or_default();
        let color = arg0.get("color").and_then(|v| v.as_str()).unwrap_or("#3b82f6").trim().to_string();
        let user_agent = arg0.get("userAgent").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        {
          let mut st = self.inner.lock().await;
          if is_update {
            let id = arg0.get("id").and_then(|v| v.as_str()).ok_or("Falta id del sitio")?.to_string();
            let slot = st.store.sites.iter_mut().find(|x| x.id == id).ok_or("El sitio no existe")?;
            slot.name = name.chars().take(64).collect();
            slot.home_url = home_url;
            slot.allowed_hosts = allowed_hosts;
            slot.color = color;
            slot.user_agent = user_agent;
            st.notice = Some("Sitio guardado".into());
          } else {
            st.store.sites.push(SiteRecord {
              id: uuid::Uuid::new_v4().to_string(),
              name: name.chars().take(64).collect(),
              home_url,
              allowed_hosts,
              color,
              user_agent,
              created_at_ms: now_ms(),
            });
            st.notice = Some("Sitio creado".into());
          }
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "deleteSite" => {
        let id = arg0.as_str().map(String::from)
          .or_else(|| arg0.get("id").and_then(|v| v.as_str()).map(String::from))
          .ok_or("Falta id del sitio")?;
        {
          let mut st = self.inner.lock().await;
          if st.store.accounts.iter().any(|a| a.site_id.as_deref() == Some(id.as_str())) {
            return Err("El sitio tiene cuentas: muevelas o eliminalas primero".into());
          }
          st.store.sites.retain(|x| x.id != id);
          st.notice = Some("Sitio eliminado".into());
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "createAccount" => {
        let raw_alias = arg0.get("alias").and_then(|v| v.as_str()).unwrap_or("").trim();
        let note = arg0.get("note").and_then(|v| v.as_str()).unwrap_or("").chars().take(120).collect::<String>();
        let proxy_url = normalize_account_proxy(arg0.get("proxyUrl").and_then(|v| v.as_str()))?;
        let timezone = arg0
          .get("timezone")
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(String::from);
        let tags: Vec<String> = arg0
          .get("tags")
          .and_then(|v| v.as_array())
          .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect())
          .unwrap_or_default();
        let pinned = arg0.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
        let site_id = arg0
          .get("siteId")
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(String::from);
        let ck_raw = arg0.get("cookieText").and_then(|v| v.as_str()).unwrap_or("").trim();
        let cookies = if ck_raw.is_empty() { vec![] } else { parse_cookie_input(ck_raw)? };
        let email_hint = if cookies.is_empty() { None } else { extract_email_hint_from_cookies(&cookies) };
        let (exp_ms, sess_only) = summarize_cookie_expiry(&cookies);

        let id = uuid::Uuid::new_v4().to_string();
        let new_id = {
          let mut st = self.inner.lock().await;
          let count = st.store.accounts.len() + 1;
          let alias = if !raw_alias.is_empty() {
            raw_alias.chars().take(48).collect()
          } else if let Some(em) = &email_hint {
            em.clone()
          } else if cookies.is_empty() {
            format!("Cuenta {count}")
          } else {
            format!("Cuenta {count}")
          };
          let resolved_site_id = site_id
            .filter(|sid| st.store.sites.iter().any(|x| &x.id == sid))
            .or_else(|| st.store.sites.first().map(|x| x.id.clone()));
          st.store.accounts.push(AccountRecord {
            site_id: resolved_site_id,
            id: id.clone(),
            alias,
            email: email_hint,
            display_name: None,
            note,
            created_at_ms: now_ms(),
            auto_alias: raw_alias.is_empty(),
            proxy_url,
            timezone,
            avatar_url: None,
            auth_state: if cookies.is_empty() { "unknown".into() } else { "authenticated".into() },
            cookie_expires_at_ms: exp_ms,
            cookie_session_only: sess_only,
            last_synced_at_ms: None,
            pinned,
            tags,
            email_locked: false,
            site_url: None,
          });
          st.active_account_id = Some(id.clone());
          st.store.last_active_account_id = Some(id.clone());
          st.notice = None;
          st.active_section = "accounts".into();
          st.notice = Some("Contenedor de cuenta aislado creado".into());
          id
        };
        let _ = self.ensure_account_view(app, &new_id, true).await;
        if !cookies.is_empty() {
          self.inject_cookies_native(app, &new_id, &cookies).await;
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "selectAccount" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?.to_string();
        {
          let mut st = self.inner.lock().await;
          if !st.store.accounts.iter().any(|a| a.id == id) {
            return Err("La cuenta no existe".into());
          }
          let prev_active = st.active_account_id.clone();
          if st.split_secondary_account_id.as_deref() == Some(id.as_str()) {
            st.split_secondary_account_id = prev_active.filter(|p| p != &id);
          }
          st.active_account_id = Some(id.clone());
          st.store.last_active_account_id = Some(id.clone());
          st.notice = None;
          st.active_section = "accounts".into();
        }
        let _ = self.ensure_account_view(app, &id, true).await;
        self.schedule_layout_watchdog(app);
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "updateAccount" => {
        let id = arg0.get("accountId").and_then(|v| v.as_str()).ok_or("Falta accountId")?.to_string();
        let mut needs_recreate = false;
        let mut imported_cookies: Vec<CookieSpec> = vec![];
        {
          let mut st = self.inner.lock().await;
          let idx = st.store.accounts.iter().position(|a| a.id == id).ok_or("La cuenta no existe")?;
          if let Some(a) = arg0.get("alias").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            let next: String = a.chars().take(48).collect();
            if next != st.store.accounts[idx].alias && !next.starts_with("Cuenta") {
              st.store.accounts[idx].alias = next;
              st.store.accounts[idx].auto_alias = false;
            }
          }
          if let Some(n) = arg0.get("note").and_then(|v| v.as_str()) {
            st.store.accounts[idx].note = n.chars().take(120).collect();
          }
          if arg0.get("email").is_some() {
            let raw_em = arg0.get("email").and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase();
            if raw_em.is_empty() {
              st.store.accounts[idx].email = None;
              st.store.accounts[idx].email_locked = false;
            } else if st.store.accounts[idx].email.as_deref() != Some(raw_em.as_str()) {
              st.store.accounts[idx].email = Some(raw_em.chars().take(120).collect());
              st.store.accounts[idx].email_locked = true;
            }
          }
          if let Some(tags_arr) = arg0.get("tags").and_then(|v| v.as_array()) {
            st.store.accounts[idx].tags = tags_arr
              .iter()
              .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
              .filter(|s| !s.is_empty())
              .collect();
          }
          if let Some(pin) = arg0.get("pinned").and_then(|v| v.as_bool()) {
            st.store.accounts[idx].pinned = pin;
          }
          if arg0.get("siteId").is_some() {
            let next_site = arg0
              .get("siteId")
              .and_then(|v| v.as_str())
              .map(str::trim)
              .filter(|s| !s.is_empty())
              .map(String::from)
              .filter(|sid| st.store.sites.iter().any(|x| &x.id == sid));
            if st.store.accounts[idx].site_id != next_site {
              st.store.accounts[idx].site_id = next_site;
              needs_recreate = true;
            }
          }
          if arg0.get("proxyUrl").is_some() {
            let np = normalize_account_proxy(arg0.get("proxyUrl").and_then(|v| v.as_str()))?;
            if st.store.accounts[idx].proxy_url != np {
              let still_needs_relay = np
                .as_deref()
                .and_then(parse_authenticated_upstream)
                .is_some();
              if !still_needs_relay {
                if let Some(relay) = st.proxy_relays.remove(&id) {
                  relay.stop();
                }
              }
              st.store.accounts[idx].proxy_url = np;
              needs_recreate = true;
            }
          }
          if arg0.get("timezone").is_some() {
            let ntz = arg0
              .get("timezone")
              .and_then(|v| v.as_str())
              .map(str::trim)
              .filter(|s| !s.is_empty())
              .map(String::from);
            if st.store.accounts[idx].timezone != ntz {
              st.store.accounts[idx].timezone = ntz;
              needs_recreate = true;
            }
          }
          if let Some(ck) = arg0.get("cookieText").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            let parsed = parse_cookie_input(ck)?;
            let (exp, sess) = summarize_cookie_expiry(&parsed);
            st.store.accounts[idx].cookie_expires_at_ms = exp;
            st.store.accounts[idx].cookie_session_only = sess;
            st.store.accounts[idx].auth_state = "authenticated".into();
            if st.store.accounts[idx].email.is_none() {
              st.store.accounts[idx].email = extract_email_hint_from_cookies(&parsed);
            }
            imported_cookies = parsed;
          }
          if needs_recreate {
            if let Some(rem) = st.warm_pool.remove(&id) {
              if let Some(wv) = app.get_webview(&rem.webview_label) {
                let _ = wv.close();
              }
            }
          }
          st.notice = Some("Configuración de la cuenta guardada".into());
        }
        if needs_recreate || !imported_cookies.is_empty() {
          let is_fg = self.inner.lock().await.active_account_id.as_deref() == Some(id.as_str());
          let _ = self.ensure_account_view(app, &id, is_fg).await;
          if !imported_cookies.is_empty() {
            self.inject_cookies_native(app, &id, &imported_cookies).await;
          }
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "togglePinAccount" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?;
        {
          let mut st = self.inner.lock().await;
          if let Some(a) = st.store.accounts.iter_mut().find(|a| a.id == id) {
            a.pinned = !a.pinned;
          }
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "deleteAccount" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?.to_string();
        if !is_safe_account_id(&id) {
          return Err("ID de cuenta no válido".into());
        }
        let prof_dir = {
          let mut st = self.inner.lock().await;
          let existed = st.store.accounts.iter().any(|a| a.id == id);
          if !existed {
            return Err("La cuenta no existe".into());
          }
          if let Some(rem) = st.warm_pool.remove(&id) {
            if let Some(wv) = app.get_webview(&rem.webview_label) {
              let _ = wv.close();
            }
          }
          st.store.accounts.retain(|a| a.id != id);
          if st.split_secondary_account_id.as_deref() == Some(id.as_str()) {
            st.split_secondary_account_id = None;
          }
          if st.active_account_id.as_deref() == Some(id.as_str()) {
            st.active_account_id = st.store.accounts.first().map(|a| a.id.clone());
            st.store.last_active_account_id = st.active_account_id.clone();
          }
          st.account_errors.remove(&id);
          if let Some(relay) = st.proxy_relays.remove(&id) {
            relay.stop();
          }
          st.notice = Some("Cuenta y su contenedor eliminados".into());
          safe_profile_dir(&st.user_data_dir, &id)?
        };
        if prof_dir.exists() {
          let _ = fs::remove_dir_all(prof_dir);
        }
        {
          let mut st = self.inner.lock().await;
          Self::apply_layout_locked(app, &mut st);
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "reorderAccounts" => {
        if let Some(ids) = arg0.as_array() {
          let order: Vec<String> = ids.iter().filter_map(|v| v.as_str().map(String::from)).collect();
          let mut st = self.inner.lock().await;
          let mut map: HashMap<String, AccountRecord> = st
            .store
            .accounts
            .drain(..)
            .map(|a| (a.id.clone(), a))
            .collect();
          for id in order {
            if let Some(a) = map.remove(&id) {
              st.store.accounts.push(a);
            }
          }
          for (_, rem) in map {
            st.store.accounts.push(rem);
          }
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "clearAccountSession" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?.to_string();
        if !is_safe_account_id(&id) {
          return Err("ID de cuenta no válido".into());
        }
        let prof_dir = {
          let mut st = self.inner.lock().await;
          if !st.store.accounts.iter().any(|a| a.id == id) {
            return Err("La cuenta no existe".into());
          }
          if let Some(rem) = st.warm_pool.remove(&id) {
            if let Some(wv) = app.get_webview(&rem.webview_label) {
              let _ = wv.close();
            }
          }
          if let Some(a) = st.store.accounts.iter_mut().find(|a| a.id == id) {
            a.email = None;
            a.email_locked = false;
            a.avatar_url = None;
            a.auth_state = "logged_out".into();
            a.cookie_expires_at_ms = None;
            a.cookie_session_only = false;
          }
          st.notice = Some("Sesión limpiada: inicia sesión de nuevo".into());
          safe_profile_dir(&st.user_data_dir, &id)?
        };
        if prof_dir.exists() {
          let _ = fs::remove_dir_all(&prof_dir);
        }
        let is_fg = self.inner.lock().await.active_account_id.as_deref() == Some(id.as_str());
        let _ = self.ensure_account_view(app, &id, is_fg).await;
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }


      "copyAccountCookies" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?;
        let fmt = arg1.as_str().unwrap_or("netscape");
        let _ = self.ensure_account_view(app, id, false).await?;
        let specs = self.export_cookies_native(app, id).await;
        let formatted = format_cookies_export(&specs, fmt);
        if let Ok(mut cb) = arboard::Clipboard::new() {
          let _ = cb.set_text(formatted);
        }
        {
          let mut st = self.inner.lock().await;
          st.notice = Some(format!("{} cookies copiadas ({fmt})", specs.len()));
        }
        self.emit_snapshot(app).await;
        Ok(json!({ "count": specs.len(), "format": fmt }))
      }

      "testProxy" => {
        let raw = arg0.as_str().unwrap_or("");
        let res = test_proxy_connection(raw).await;
        Ok(serde_json::to_value(res).unwrap())
      }

      "reloadActiveSite" => {
        if let Some(wv) = self.active_site_webview(app).await {
          let _ = wv.eval("location.reload();");
        }
        Ok(Value::Bool(true))
      }

      "navigateActiveSite" => {
        let action = arg0.as_str().unwrap_or("home");
        if let Some(wv) = self.active_site_webview(app).await {
          match action {
            "back" => { let _ = wv.eval("history.back();"); }
            "forward" => { let _ = wv.eval("history.forward();"); }
            _ => { let _ = wv.eval("location.href = 'https://example.com/';"); }
          }
        }
        Ok(Value::Bool(true))
      }

      "copyActiveSiteUrl" => {
        let url_str = self
          .active_site_webview(app)
          .await
          .and_then(|wv| wv.url().ok())
          .map(|u| u.to_string())
          .unwrap_or_else(|| "https://example.com/".into());
        let write_clipboard = arg0.as_bool().unwrap_or(true);
        if write_clipboard {
          if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(url_str.clone());
          }
          {
            let mut st = self.inner.lock().await;
            st.notice = Some("Enlace de la página copiado".into());
          }
          self.emit_snapshot(app).await;
        }
        Ok(json!({ "url": url_str }))
      }







      "openAccountUrl" => {
        let id = arg0.as_str().ok_or("Falta el ID de la cuenta")?.to_string();
        let raw_url = arg1.as_str().unwrap_or("").trim().to_string();
        let parsed = url::Url::parse(&raw_url)
          .map_err(|_| "Enlace no válido".to_string())?;
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if parsed.scheme() != "https" || (host != "example.com" && !host.ends_with(".example.com")) {
          return Err("Solo se pueden abrir enlaces https del sitio dentro del contenedor de la cuenta".into());
        }
        {
          let mut st = self.inner.lock().await;
          st.active_account_id = Some(id.clone());
          st.active_section = "accounts".into();
        }
        let lbl = self.ensure_account_view(app, &id, true).await?;
        if let Some(wv) = app.get_webview(&lbl) {
          let _ = wv.navigate(parsed);
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "openExternalUrl" => {
        if let Some(u) = arg0.as_str().filter(|s| is_safe_external_http_url(s)) {
          let _ = open::that(u.trim());
        }
        Ok(Value::Bool(true))
      }

      "revealDownload" => {
        let p = arg0.as_str().unwrap_or("").trim();
        if !p.is_empty() && PathBuf::from(p).exists() {
          #[cfg(windows)]
          {
            use std::os::windows::process::CommandExt;
            let norm = PathBuf::from(p)
              .canonicalize()
              .ok()
              .map(|cp| {
                let s = cp.to_string_lossy().into_owned();
                s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
              })
              .unwrap_or_else(|| p.replace('/', "\\"));
            let safe = norm.replace('"', "");
            let _ = std::process::Command::new("explorer")
              .raw_arg(format!("/select,\"{safe}\""))
              .spawn();
          }
          #[cfg(not(windows))]
          {
            let _ = open::that(PathBuf::from(p).parent().unwrap_or(std::path::Path::new(".")));
          }
        } else {
          let custom_dir = self
            .download_dir_cache
            .read()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
          let dl = Self::effective_downloads_dir(&custom_dir);
          let _ = open::that(dl);
        }
        Ok(Value::Bool(true))
      }

      "openDownload" => {
        let p = arg0.as_str().unwrap_or("").trim();
        if !p.is_empty() && PathBuf::from(p).exists() {
          let _ = open::that(PathBuf::from(p));
          Ok(Value::Bool(true))
        } else {
          Ok(Value::Bool(false))
        }
      }

      "openDataDir" => {
        let dir = {
          let st = self.inner.lock().await;
          st.user_data_dir.clone()
        };
        let _ = open::that(dir);
        Ok(Value::Bool(true))
      }

      "pickDownloadDir" => {
        let cur_dir = self
          .download_dir_cache
          .read()
          .ok()
          .map(|g| g.clone())
          .unwrap_or_default();
        let start_dir = Self::effective_downloads_dir(&cur_dir);
        let picked = tokio::task::spawn_blocking(move || {
          rfd::FileDialog::new()
            .set_directory(&start_dir)
            .pick_folder()
            .map(|p| p.to_string_lossy().to_string())
        })
        .await
        .ok()
        .flatten();
        Ok(picked.map(Value::String).unwrap_or(Value::Null))
      }

      "cancelDownload" => {
        let id = arg0.as_str().unwrap_or("");
        {
          let mut st = self.inner.lock().await;
          if let Some(d) = st.downloads.iter_mut().find(|x| x.id == id) {
            d.status = "canceled".into();
            d.updated_at_ms = now_ms();
          }
        }
        Ok(serde_json::to_value(self.emit_snapshot(app).await).unwrap())
      }

      "clearFinishedDownloads" => {
        {
          let mut st = self.inner.lock().await;
          st.downloads.retain(|d| d.status == "downloading");
        }
        Ok(serde_json::to_value(self.emit_snapshot(app).await).unwrap())
      }


















      "warmupAccounts" => {
        let ids_opt: Option<Vec<String>> = arg0.as_array().map(|arr| {
          arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect()
        });
        Ok(self.warmup_account_containers(app, ids_opt).await)
      }






      // ---- Group Chat ----
















      // ---- External Agents ----


      // ---- Site Code Providers ----









      // ---- Skills & Plugins ----














      // ---- Settings & Adapters ----


      "updateSettings" => {
        {
          let mut st = self.inner.lock().await;
          if let Some(t) = arg0.get("theme").and_then(|v| v.as_str()) {
            st.store.settings.theme = t.into();
          }
          if let Some(gm) = arg0.get("windowsGpuMode").and_then(|v| v.as_str()) {
            if matches!(gm, "auto" | "software" | "hardware") {
              st.store.settings.windows_gpu_mode = gm.to_string();
            }
          }
          if let Some(m) = arg0.get("minimizeToTray").and_then(|v| v.as_bool()) {
            st.store.settings.minimize_to_tray = m;
            self.minimize_to_tray_flag.store(m, Ordering::Relaxed);
          }
          if let Some(lim) = arg0.get("sameProxyWarmLimit").and_then(|v| v.as_i64()) {
            let c = lim.clamp(1, MAX_WARM_VIEWS as i64) as i32;
            st.store.settings.same_proxy_warm_limit = c;
            st.store.settings.isolate_same_proxy_keep_alive = c <= 1;
          } else if let Some(iso) = arg0.get("isolateSameProxyKeepAlive").and_then(|v| v.as_bool()) {
            st.store.settings.isolate_same_proxy_keep_alive = iso;
            st.store.settings.same_proxy_warm_limit = if iso { 1 } else { st.store.settings.same_proxy_warm_limit.max(2) };
          }
          if let Some(pcam) = arg0.get("proxyConflictAlertMode").and_then(|v| v.as_str()) {
            if matches!(pcam, "soft" | "strict" | "off") {
              st.store.settings.proxy_conflict_alert_mode = pcam.to_string();
            }
          }
          if let Some(pbg) = arg0.get("pauseBackgroundConnections").and_then(|v| v.as_bool()) {
            st.store.settings.pause_background_connections = pbg;
          }
          if let Some(dn) = arg0.get("desktopNotifications").and_then(|v| v.as_bool()) {
            st.store.settings.desktop_notifications = dn;
          }
          if let Some(iv) = arg0.get("silentSyncIntervalMins").and_then(|v| v.as_i64()) {
            st.store.settings.silent_sync_interval_mins = iv.clamp(0, 120) as i32;
          }
          if let Some(dl_raw) = arg0.get("downloadDir").and_then(|v| v.as_str()) {
            let validated = Self::validate_download_dir(dl_raw)?;
            st.store.settings.download_dir = validated.clone();
            if let Ok(mut guard) = self.download_dir_cache.write() {
              *guard = validated;
            }
          }
          if let Some(acu) = arg0.get("autoCheckUpdates").and_then(|v| v.as_bool()) {
            st.store.settings.auto_check_updates = acu;
          }
          if let Some(aw) = arg0.get("autoWarmupOnStart").and_then(|v| v.as_bool()) {
            st.store.settings.auto_warmup_on_start = aw;
          }
        }
        Ok(serde_json::to_value(self.persist_and_emit(app).await).unwrap())
      }

      "checkForUpdates" => {
        let silent = arg0.as_bool().unwrap_or(false);
        Ok(serde_json::to_value(self.perform_update_check(app, silent).await).unwrap())
      }

      "installUpdate" => {
        let (dl_url, exp_size, exp_sha) = {
          let mut st = self.inner.lock().await;
          let url = st
            .update_state
            .download_url
            .clone()
            .filter(|u| !u.is_empty())
            .ok_or("Esta versión no trae instalador de Windows: descárgalo desde GitHub")?;
          let sz = st.update_state.asset_size;
          let sha = st.update_state.asset_sha256.clone();
          st.update_state.status = "downloading".into();
          st.update_state.progress = 0.05;
          st.update_state.message = Some("Descargando instalador de Windows…".into());
          (url, sz, sha)
        };
        self.emit_snapshot(app).await;
        let mgr_prog = Arc::clone(self);
        let app_prog = app.clone();
        let res = download_and_launch_windows_installer(&dl_url, exp_size, exp_sha.as_deref(), move |prog, msg| {
          let m = Arc::clone(&mgr_prog);
          let a = app_prog.clone();
          tauri::async_runtime::spawn(async move {
            {
              let mut st = m.inner.lock().await;
              st.update_state.status = if prog >= 1.0 { "installing".into() } else { "downloading".into() };
              st.update_state.progress = prog;
              st.update_state.message = Some(msg);
            }
            m.emit_snapshot(&a).await;
          });
        })
        .await;
        match res {
          Ok(_) => {
            let snap = self.emit_snapshot(app).await;
            let app_exit = app.clone();
            tauri::async_runtime::spawn(async move {
              tokio::time::sleep(Duration::from_millis(800)).await;
              app_exit.exit(0);
            });
            Ok(serde_json::to_value(snap).unwrap())
          }
          Err(e) => {
            {
              let mut st = self.inner.lock().await;
              st.update_state.status = "error".into();
              st.update_state.message = Some(e.clone());
            }
            self.emit_snapshot(app).await;
            Err(e)
          }
        }
      }

      // ---- Backup & WebDAV ----
      "exportEncryptedBackup" => {
        let pass = arg0.as_str().unwrap_or("");
        let payload = self.build_backup_payload(app).await;
        let env = encrypt_backup_payload(&payload, pass)?;
        if let Some(path) = rfd::FileDialog::new()
          .set_file_name("site-switcher-backup.sitebackup")
          .save_file()
        {
          fs::write(&path, serde_json::to_string_pretty(&env).unwrap()).map_err(|e| e.to_string())?;
          {
            let mut st = self.inner.lock().await;
            st.notice = Some(format!("{} cuentas exportadas cifradas", env.summary.account_count));
          }
          self.emit_snapshot(app).await;
          return Ok(json!({
            "savedPath": path.to_string_lossy(),
            "accountCount": env.summary.account_count,
            "cookieAccountCount": env.summary.cookie_account_count
          }));
        }
        Ok(json!({ "savedPath": Value::Null, "accountCount": env.summary.account_count, "cookieAccountCount": env.summary.cookie_account_count }))
      }

      "importEncryptedBackup" => {
        let pass = arg0.as_str().unwrap_or("");
        if let Some(path) = rfd::FileDialog::new().pick_file() {
          let raw = fs::read(&path).map_err(|e| e.to_string())?;
          let payload = decrypt_backup_envelope(&raw, pass)?;
          let summary = self.merge_backup_payload(app, payload).await;
          let snap = self.persist_and_emit(app).await;
          return Ok(json!({ "snapshot": snap, "summary": summary }));
        }
        let snap = self.emit_snapshot(app).await;
        Ok(json!({ "snapshot": snap, "summary": Value::Null }))
      }

      "importLegacyChromeExport" => {
        if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
          let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
          let accounts = parse_legacy_chrome_export(&raw)?;
          let count = accounts.len();
          let mut pending_cookies: Vec<(String, Vec<CookieSpec>)> = Vec::new();
          {
            let mut st = self.inner.lock().await;
            for item in accounts {
              let (exp, sess) = summarize_cookie_expiry(&item.cookies);
              let new_id = uuid::Uuid::new_v4().to_string();
              if !item.cookies.is_empty() {
                pending_cookies.push((new_id.clone(), item.cookies.clone()));
              }
              let first_site_id = st.store.sites.first().map(|x| x.id.clone());
              st.store.accounts.push(AccountRecord {
                site_id: first_site_id,
                id: new_id,
                alias: item.alias,
                email: extract_email_hint_from_cookies(&item.cookies),
                display_name: None,
                note: item.note,
                created_at_ms: item.saved_at,
                auto_alias: false,
                proxy_url: None,
                timezone: None,
                avatar_url: None,
                auth_state: if item.cookies.is_empty() { "unknown".into() } else { "authenticated".into() },
                cookie_expires_at_ms: exp,
                cookie_session_only: sess,
                last_synced_at_ms: None,
                pinned: false,
                tags: vec![],
                email_locked: false,
                site_url: None,
              });
            }
            if st.active_account_id.is_none() {
              st.active_account_id = st.store.accounts.first().map(|a| a.id.clone());
            }
            st.notice = Some(format!("{count} cuentas antiguas importadas"));
          }
          let active_id = self.inner.lock().await.active_account_id.clone();
          for (acc_id, cookies) in pending_cookies {
            let is_fg = active_id.as_deref() == Some(acc_id.as_str());
            if self.ensure_account_view(app, &acc_id, is_fg).await.is_ok() {
              self.inject_cookies_native(app, &acc_id, &cookies).await;
            }
          }
          let snap = self.persist_and_emit(app).await;
          return Ok(json!({ "snapshot": snap, "imported": count }));
        }
        let snap = self.emit_snapshot(app).await;
        Ok(json!({ "snapshot": snap, "imported": 0 }))
      }

      "testWebDav" => {
        let cfg: WebDavConfig = serde_json::from_value(arg0).map_err(|_| "Configuración WebDAV no válida")?;
        {
          let mut st = self.inner.lock().await;
          st.store.settings.webdav = cfg.clone();
          save_store_atomic(&st.store, &st.store_path);
        }
        self.emit_snapshot(app).await;
        Ok(serde_json::to_value(test_webdav_connection(&cfg).await?).unwrap())
      }

      "pushWebDav" => {
        let cfg: WebDavConfig = serde_json::from_value(arg0).map_err(|_| "Configuración WebDAV no válida")?;
        let pass = arg1.as_str().unwrap_or("");
        {
          let mut st = self.inner.lock().await;
          st.store.settings.webdav = cfg.clone();
          save_store_atomic(&st.store, &st.store_path);
        }
        self.emit_snapshot(app).await;
        let payload = self.build_backup_payload(app).await;
        let res = push_encrypted_webdav(&cfg, &payload, pass).await?;
        {
          let mut st = self.inner.lock().await;
          st.notice = Some(format!("{} cuentas subidas cifradas a WebDAV", res.account_count));
        }
        self.emit_snapshot(app).await;
        Ok(serde_json::to_value(res).unwrap())
      }

      "pullWebDav" => {
        let cfg: WebDavConfig = serde_json::from_value(arg0).map_err(|_| "Configuración WebDAV no válida")?;
        let pass = arg1.as_str().unwrap_or("");
        {
          let mut st = self.inner.lock().await;
          st.store.settings.webdav = cfg.clone();
          save_store_atomic(&st.store, &st.store_path);
        }
        self.emit_snapshot(app).await;
        let payload = pull_encrypted_webdav(&cfg, pass).await?;
        let summary = self.merge_backup_payload(app, payload).await;
        let snap = self.persist_and_emit(app).await;
        Ok(json!({ "snapshot": snap, "summary": summary }))
      }

      "githubConnect" => {
        self.start_github_connect(app).await?;
        Ok(Value::Bool(true))
      }

      "testGitHub" => {
        let cfg: GitHubSyncConfig = serde_json::from_value(arg0).map_err(|_| "Configuración de GitHub no válida")?;
        let login = crate::github_sync::github_whoami(&cfg).await?;
        Ok(json!({ "login": login }))
      }

      "pushGitHub" => {
        let mut cfg: GitHubSyncConfig = serde_json::from_value(arg0).map_err(|_| "Configuración de GitHub no válida")?;
        let pass = arg1.as_str().unwrap_or("");
        // Si el repo viene sin usuario, completarlo con el login del token.
        if !cfg.repo.contains('/') {
          let login = crate::github_sync::github_whoami(&cfg).await?;
          cfg.repo = format!("{login}/{}", cfg.repo.trim().trim_matches('/'));
        }
        {
          let mut st = self.inner.lock().await;
          st.store.settings.github = cfg.clone();
          save_store_atomic(&st.store, &st.store_path);
        }
        self.emit_snapshot(app).await;
        let payload = self.build_backup_payload(app).await;
        let res = crate::github_sync::push_github_backup(&cfg, &payload, pass).await?;
        {
          let mut st = self.inner.lock().await;
          st.notice = Some(format!(
            "{} cuentas respaldadas en GitHub ({}){}",
            res.account_count,
            res.repo,
            if res.created_repo { " — repo privado creado" } else { "" }
          ));
        }
        self.emit_snapshot(app).await;
        Ok(serde_json::to_value(res).unwrap())
      }

      "pullGitHub" => {
        let mut cfg: GitHubSyncConfig = serde_json::from_value(arg0).map_err(|_| "Configuración de GitHub no válida")?;
        let pass = arg1.as_str().unwrap_or("");
        if !cfg.repo.contains('/') {
          let login = crate::github_sync::github_whoami(&cfg).await?;
          cfg.repo = format!("{login}/{}", cfg.repo.trim().trim_matches('/'));
        }
        {
          let mut st = self.inner.lock().await;
          st.store.settings.github = cfg.clone();
          save_store_atomic(&st.store, &st.store_path);
        }
        self.emit_snapshot(app).await;
        let payload = crate::github_sync::pull_github_backup(&cfg, pass).await?;
        let summary = self.merge_backup_payload(app, payload).await;
        let snap = self.persist_and_emit(app).await;
        Ok(json!({ "snapshot": snap, "summary": summary }))
      }

      _ => Err(format!("Método desconocido: {method}")),
    }
  }


  /// Flujo de conexión con GitHub igual que ThowiLabs-MCP: GitHub App por
  /// manifiesto (un clic), instalación y autorización de usuario, con un
  /// servidor local temporal en 127.0.0.1 para los callbacks.
  async fn start_github_connect(self: &Arc<Self>, app: &AppHandle) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
      .await
      .map_err(|e| format!("No se pudo abrir el puerto local: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let base = format!("http://127.0.0.1:{port}");
    let state = uuid::Uuid::new_v4().to_string();
    let suffix = &state[..8];
    let manifest = json!({
      "name": format!("SiteSwitcher {suffix}"),
      "url": "https://github.com/ThowiLabs/site-switcher",
      "redirect_url": format!("{base}/manifest/callback"),
      "callback_urls": [format!("{base}/user/callback")],
      "setup_url": format!("{base}/setup"),
      "description": "GitHub App de SiteSwitcher para guardar respaldos cifrados en un repo privado.",
      "public": false,
      "default_permissions": { "contents": "write", "administration": "write" },
      "request_oauth_on_install": false,
      "setup_on_update": false,
    })
    .to_string();
    let mgr = Arc::clone(self);
    let app_handle = app.clone();
    let base_task = base.clone();
    tokio::spawn(async move {
      let deadline = std::time::Instant::now() + Duration::from_secs(3600);
      loop {
        if std::time::Instant::now() > deadline {
          break;
        }
        let accept = tokio::time::timeout(Duration::from_secs(30), listener.accept()).await;
        let Ok(Ok((mut sock, _))) = accept else { continue };
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = req
          .lines()
          .next()
          .and_then(|l| l.split_whitespace().nth(1))
          .unwrap_or("/")
          .to_string();
        let parsed = Url::parse(&format!("http://127.0.0.1{target}")).ok();
        let path = parsed.as_ref().map(|u| u.path().to_string()).unwrap_or_default();
        let query: HashMap<String, String> = parsed
          .as_ref()
          .map(|u| u.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect())
          .unwrap_or_default();
        let respond = |status: &str, body: String| {
          format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        };
        let redirect = |loc: &str| {
          format!("HTTP/1.1 303 See Other\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        };
        let page = |title: &str, text: &str| {
          format!("<!doctype html><html lang=\"es\"><meta charset=\"utf-8\"><title>{title}</title><body style=\"font-family:system-ui;background:#0b1220;color:#e5edf7;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center;max-width:420px;padding:24px\"><h1>{title}</h1><p>{text}</p></div></body></html>")
        };
        let mut done = false;
        let out = if path == "/start" {
          let esc = manifest.replace('&', "&amp;").replace('"', "&quot;");
          respond("200 OK", format!(
            "<!doctype html><html lang=\"es\"><meta charset=\"utf-8\"><title>Conectar con GitHub</title><body style=\"font-family:system-ui;background:#0b1220;color:#e5edf7;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><h1>Conectando con GitHub…</h1><p>Un momento.</p><form id=\"f\" method=\"post\" action=\"https://github.com/settings/apps/new?state={state}\"><input type=\"hidden\" name=\"manifest\" value=\"{esc}\"></form><script>document.getElementById('f').submit()</script></div></body></html>"
          ))
        } else if path == "/manifest/callback" {
          if query.get("state").map(|v| v.as_str()) != Some(state.as_str()) {
            respond("403 Forbidden", page("Error", "Estado no válido. Vuelve a SiteSwitcher e inténtalo de nuevo."))
          } else if let Some(code) = query.get("code") {
            match crate::github_sync::convert_manifest(code).await {
              Ok(conv) => {
                {
                  let mut st = mgr.inner.lock().await;
                  let gh = &mut st.store.settings.github;
                  gh.app_id = conv.id;
                  gh.app_slug = conv.slug.clone();
                  gh.app_name = conv.name.clone();
                  gh.client_id = conv.client_id.clone();
                  gh.client_secret = conv.client_secret.clone();
                  gh.pem = conv.pem.clone();
                  gh.login = conv.owner_login.clone();
                  save_store_atomic(&st.store, &st.store_path);
                }
                redirect(&format!("https://github.com/apps/{}/installations/new?state={state}", conv.slug))
              }
              Err(e) => respond("502 Bad Gateway", page("Error", &e)),
            }
          } else {
            respond("400 Bad Request", page("Error", "GitHub no devolvió el código."))
          }
        } else if path == "/setup" {
          if query.get("state").map(|v| v.as_str()) != Some(state.as_str()) {
            respond("403 Forbidden", page("Error", "Estado no válido."))
          } else {
            let installation_id: i64 = query
              .get("installation_id")
              .and_then(|v| v.parse().ok())
              .unwrap_or(0);
            let client_id = {
              let mut st = mgr.inner.lock().await;
              st.store.settings.github.installation_id = installation_id;
              save_store_atomic(&st.store, &st.store_path);
              st.store.settings.github.client_id.clone()
            };
            redirect(&format!(
              "https://github.com/login/oauth/authorize?client_id={client_id}&redirect_uri={}&state={state}",
              urlencoding(&format!("{base_task}/user/callback"))
            ))
          }
        } else if path == "/user/callback" {
          if query.get("state").map(|v| v.as_str()) != Some(state.as_str()) {
            respond("403 Forbidden", page("Error", "Estado no válido."))
          } else if let Some(code) = query.get("code") {
            let (client_id, client_secret) = {
              let st = mgr.inner.lock().await;
              (
                st.store.settings.github.client_id.clone(),
                st.store.settings.github.client_secret.clone(),
              )
            };
            match crate::github_sync::exchange_user_code(
              &client_id,
              &client_secret,
              code,
              &format!("{base_task}/user/callback"),
            )
            .await
            {
              Ok(token) => {
                {
                  let mut st = mgr.inner.lock().await;
                  st.store.settings.github.token = token;
                  st.notice = Some("Conectado con GitHub".into());
                  save_store_atomic(&st.store, &st.store_path);
                }
                mgr.emit_snapshot(&app_handle).await;
                done = true;
                respond("200 OK", page("Conectado con GitHub", "Ya puedes cerrar esta pestaña y volver a SiteSwitcher."))
              }
              Err(e) => respond("502 Bad Gateway", page("Error", &e)),
            }
          } else {
            respond("400 Bad Request", page("Error", "GitHub no devolvió el código."))
          }
        } else {
          respond("404 Not Found", page("No encontrado", ""))
        };
        let _ = sock.write_all(out.as_bytes()).await;
        let _ = sock.shutdown().await;
        if done {
          break;
        }
      }
    });
    let _ = open::that(format!("{base}/start"));
    Ok(())
  }

  async fn active_site_webview(&self, app: &AppHandle) -> Option<tauri::Webview> {
    let label = {
      let st = self.inner.lock().await;
      let id = st.active_account_id.as_ref()?;
      st.warm_pool.get(id)?.webview_label.clone()
    };
    app.get_webview(&label)
  }

  async fn inject_cookies_native(&self, app: &AppHandle, account_id: &str, cookies: &[CookieSpec]) -> usize {
    let label = {
      let st = self.inner.lock().await;
      match st.warm_pool.get(account_id) {
        Some(e) => e.webview_label.clone(),
        None => return 0,
      }
    };
    let Some(wv) = app.get_webview(&label) else {
      return 0;
    };
    let allowed: Vec<CookieSpec> = cookies
      .iter()
      .filter(|c| !c.name.trim().is_empty() && is_site_allowed_cookie_domain(&c.domain))
      .cloned()
      .collect();
    if allowed.is_empty() {
      return 0;
    }

    let wv_native = wv.clone();
    let (injected_count, fallback_js) = tokio::task::spawn_blocking(move || {
      let mut ok_count = 0usize;
      let mut js_fallback = String::new();
      for c in allowed {
        let mut ck = WebCookie::new(c.name.clone(), c.value.clone());
        let dom = c.domain.trim();
        ck.set_domain(if dom.is_empty() { "example.com".to_string() } else { dom.to_string() });
        let path = c.path.trim();
        ck.set_path(if path.is_empty() { "/".to_string() } else { path.to_string() });
        let mut secure = c.secure;
        if let Some(ss) = c.same_site.as_deref() {
          match ss.trim().to_ascii_lowercase().as_str() {
            "strict" => ck.set_same_site(Some(SameSite::Strict)),
            "lax" => ck.set_same_site(Some(SameSite::Lax)),
            "none" | "no_restriction" => {
              ck.set_same_site(Some(SameSite::None));
              secure = true;
            }
            _ => {}
          }
        }
        ck.set_secure(secure);
        ck.set_http_only(c.http_only);
        if let Some(exp) = c.expiration_date {
          if exp.is_finite() && exp > 0.0 {
            let secs = if exp > 10_000_000_000.0 { (exp / 1000.0) as i64 } else { exp as i64 };
            if let Ok(dt) = OffsetDateTime::from_unix_timestamp(secs) {
              ck.set_expires(Expiration::DateTime(dt));
            }
          }
        }
        if wv_native.set_cookie(ck).is_ok() {
          ok_count += 1;
        } else if !c.http_only {
          let mut line = format!("{}={}; path={}", c.name, c.value, if path.is_empty() { "/" } else { path });
          if !dom.is_empty() {
            line.push_str(&format!("; domain={dom}"));
          }
          if secure {
            line.push_str("; secure");
          }
          if let Ok(js_str) = serde_json::to_string(&line) {
            js_fallback.push_str(&format!("try{{document.cookie={js_str};}}catch(_){{}}"));
          }
        }
      }
      (ok_count, js_fallback)
    })
    .await
    .unwrap_or((0, String::new()));

    if !fallback_js.is_empty() {
      let _ = wv.eval(&format!("(() => {{{fallback_js}}})();"));
    }
    if injected_count > 0 {
      let on_site = wv
        .url()
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("example.com") || h.to_ascii_lowercase().ends_with(".example.com")))
        .unwrap_or(false);
      if on_site {
        let _ = wv.eval("location.reload();");
      } else {
        let _ = wv.navigate(Url::parse("https://example.com/").unwrap());
      }
    }
    injected_count
  }

  async fn export_cookies_native(&self, app: &AppHandle, account_id: &str) -> Vec<CookieSpec> {
    let label = {
      let st = self.inner.lock().await;
      match st.warm_pool.get(account_id) {
        Some(e) => e.webview_label.clone(),
        None => return vec![],
      }
    };
    let Some(wv) = app.get_webview(&label) else {
      return vec![];
    };
    let wv_native = wv.clone();
    let native_specs: Vec<CookieSpec> = tokio::task::spawn_blocking(move || {
      let Ok(list) = wv_native.cookies() else {
        return vec![];
      };
      let mut out = Vec::new();
      for c in list {
        let domain = c.domain().unwrap_or("example.com").to_string();
        if !is_site_allowed_cookie_domain(&domain) {
          continue;
        }
        let exp_secs = c.expires_datetime().map(|dt| dt.unix_timestamp() as f64);
        let same_site = c.same_site().map(|s| match s {
          SameSite::Strict => "strict".to_string(),
          SameSite::Lax => "lax".to_string(),
          SameSite::None => "none".to_string(),
        });
        out.push(CookieSpec {
          name: c.name().to_string(),
          value: c.value().to_string(),
          domain: domain.clone(),
          path: c.path().unwrap_or("/").to_string(),
          secure: c.secure().unwrap_or(false),
          http_only: c.http_only().unwrap_or(false),
          same_site,
          expiration_date: exp_secs,
          host_only: Some(!domain.starts_with('.')),
          session: Some(exp_secs.is_none()),
        });
      }
      out
    })
    .await
    .unwrap_or_default();

    if !native_specs.is_empty() {
      return native_specs;
    }
    if let Some(val) = Self::eval_json(&wv, "JSON.stringify(document.cookie || '')").await {
      if let Some(raw) = val.as_str() {
        if let Ok(parsed) = parse_cookie_input(raw) {
          return parsed;
        }
      }
    }
    vec![]
  }


  async fn build_backup_payload(self: &Arc<Self>, app: &AppHandle) -> BackupPayload {
    let accounts = {
      let st = self.inner.lock().await;
      st.store.accounts.clone()
    };
    let mut account_cookies: HashMap<String, Vec<CookieSpec>> = HashMap::new();
    for acc in &accounts {
      let already_warm = {
        let st = self.inner.lock().await;
        st.warm_pool.contains_key(&acc.id)
      };
      if !already_warm {
        let _ = self.ensure_account_view(app, &acc.id, false).await;
      }
      let specs = self.export_cookies_native(app, &acc.id).await;
      if !specs.is_empty() {
        account_cookies.insert(acc.id.clone(), specs);
      }
    }
    let st = self.inner.lock().await;
    let mut backup_accounts = st.store.accounts.clone();
    for acc in backup_accounts.iter_mut() {
      acc.site_url = acc
        .site_id
        .as_ref()
        .and_then(|sid| st.store.sites.iter().find(|x| &x.id == sid))
        .map(|site| site.home_url.clone());
    }
    BackupPayload {
      version: 1,
      exported_at_ms: now_ms(),
      sites: st.store.sites.clone(),
      accounts: backup_accounts,
      account_cookies,
    }
  }

  async fn merge_backup_payload(self: &Arc<Self>, app: &AppHandle, payload: BackupPayload) -> SyncImportSummary {
    let mut s = SyncImportSummary {
      added_accounts: 0,
      updated_accounts: 0,
      imported_cookie_accounts: 0,
    };
    let remapped_ids = {
      let mut st = self.inner.lock().await;
      let mut remapped_ids: HashMap<String, String> = HashMap::new();
      for site in payload.sites {
        if let Some(ex) = st.store.sites.iter_mut().find(|x| x.id == site.id) {
          *ex = site;
        } else {
          st.store.sites.push(site);
        }
      }
      for mut acc in payload.accounts {
        if let Some(url) = acc.site_url.clone().filter(|u| !u.trim().is_empty()) {
          let known = acc
            .site_id
            .as_ref()
            .map(|sid| st.store.sites.iter().any(|x| &x.id == sid))
            .unwrap_or(false);
          if !known {
            if let Some(site) = st.store.sites.iter().find(|x| x.home_url == url) {
              acc.site_id = Some(site.id.clone());
            } else {
              let host = url
                .split("://")
                .nth(1)
                .unwrap_or(&url)
                .split('/')
                .next()
                .unwrap_or("Sitio")
                .to_string();
              let site = crate::models::SiteRecord {
                id: uuid::Uuid::new_v4().to_string(),
                name: host,
                home_url: url,
                allowed_hosts: vec![],
                color: "#6366f1".into(),
                user_agent: None,
                created_at_ms: now_ms(),
              };
              acc.site_id = Some(site.id.clone());
              st.store.sites.push(site);
            }
          }
        }
        if !is_safe_account_id(&acc.id) {
          let old_id = acc.id.clone();
          let new_id = uuid::Uuid::new_v4().to_string();
          remapped_ids.insert(old_id, new_id.clone());
          acc.id = new_id;
        }
        if let Some(ex) = st.store.accounts.iter_mut().find(|a| a.id == acc.id) {
          if ex.email.is_none() { ex.email = acc.email; }
          if ex.proxy_url.is_none() { ex.proxy_url = acc.proxy_url; }
          if ex.timezone.is_none() { ex.timezone = acc.timezone; }
          s.updated_accounts += 1;
        } else {
          st.store.accounts.push(acc);
          s.added_accounts += 1;
        }
      }
      if st.active_account_id.is_none() {
        st.active_account_id = st.store.accounts.first().map(|a| a.id.clone());
      }
      remapped_ids
    };
    let active_id = self.inner.lock().await.active_account_id.clone();
    for (raw_acc_id, cookies) in payload.account_cookies {
      if cookies.is_empty() {
        continue;
      }
      let acc_id = remapped_ids.get(&raw_acc_id).cloned().unwrap_or(raw_acc_id);
      if !is_safe_account_id(&acc_id) {
        continue;
      }
      let exists = {
        let st = self.inner.lock().await;
        st.store.accounts.iter().any(|a| a.id == acc_id)
      };
      if !exists {
        continue;
      }
      let is_fg = active_id.as_deref() == Some(acc_id.as_str());
      if self.ensure_account_view(app, &acc_id, is_fg).await.is_ok() {
        if self.inject_cookies_native(app, &acc_id, &cookies).await > 0 {
          s.imported_cookie_accounts += 1;
        }
      }
    }
    s
  }

  // ---- Group Chat Engine ----














  #[allow(clippy::too_many_arguments)]




  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  pub(crate) fn schedule_layout_watchdog(self: &Arc<Self>, app: &AppHandle) {
    let seq = self
      .layout_watchdog_seq
      .fetch_add(1, Ordering::SeqCst)
      .wrapping_add(1);
    let mgr = Arc::clone(self);
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
      for delay_ms in [300u64, 700u64, 2000u64] {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        if mgr.layout_watchdog_seq.load(Ordering::SeqCst) != seq {
          return;
        }
        mgr.recompute_bounds(&app_c).await;
      }
    });
  }


  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]

  #[allow(clippy::too_many_arguments)]








  // MARK: - Multi-Account Shared Relay Vault & Auto-Handoff














  fn guess_mime_type(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
      "png" => "image/png",
      "jpg" | "jpeg" => "image/jpeg",
      "webp" => "image/webp",
      "gif" => "image/gif",
      "mp4" => "video/mp4",
      "mov" => "video/quicktime",
      "webm" => "video/webm",
      "mp3" => "audio/mpeg",
      "wav" => "audio/wav",
      "pdf" => "application/pdf",
      "json" => "application/json",
      "md" | "markdown" => "text/markdown",
      "csv" => "text/csv",
      "txt" | "log" => "text/plain",
      "zip" => "application/zip",
      _ => "application/octet-stream",
    }
  }

  pub async fn warmup_account_containers(
    self: &Arc<Self>,
    app: &AppHandle,
    requested_ids: Option<Vec<String>>,
  ) -> Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARMUP_INFLIGHT: AtomicBool = AtomicBool::new(false);
    struct WarmupGuard;
    impl Drop for WarmupGuard {
      fn drop(&mut self) {
        WARMUP_INFLIGHT.store(false, Ordering::SeqCst);
      }
    }
    if WARMUP_INFLIGHT
      .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
      .is_err()
    {
      let warm_cnt = self.inner.lock().await.warm_pool.len();
      return json!({
        "ok": true,
        "warmedCount": warm_cnt,
        "accounts": [],
        "inProgress": true
      });
    }
    let _guard = WarmupGuard;

    let targets: Vec<(String, String)> = {
      let st = self.inner.lock().await;
      if let Some(ids) = requested_ids.filter(|v| !v.is_empty()) {
        let set: HashSet<String> = ids.into_iter().collect();
        st.store
          .accounts
          .iter()
          .filter(|a| set.contains(&a.id))
          .map(|a| (a.id.clone(), a.alias.clone()))
          .collect()
      } else {
        st.store
          .accounts
          .iter()
          .filter(|a| a.auth_state != "logged_out")
          .take(MAX_WARM_VIEWS)
          .map(|a| (a.id.clone(), a.alias.clone()))
          .collect()
      }
    };
    let mut skipped_same_proxy: Vec<String> = Vec::new();
    for (idx, (id, alias)) in targets.iter().enumerate() {
      let (should_skip_already, should_skip_limit, should_skip_proxy, is_fg) = {
        let st = self.inner.lock().await;
        if st.warm_pool.contains_key(id) {
          (true, false, false, false)
        } else if st.warm_pool.len() >= MAX_WARM_VIEWS {
          (false, true, false, false)
        } else {
          let limit = Self::effective_warm_limit(&st);
          let tp = st
            .store
            .accounts
            .iter()
            .find(|a| a.id == *id)
            .map(Self::normalized_proxy_key)
            .unwrap_or_default();
          let same_cnt = st
            .warm_pool
            .keys()
            .filter(|k| {
              *k != id
                && st
                  .store
                  .accounts
                  .iter()
                  .find(|a| a.id == **k)
                  .map(Self::normalized_proxy_key)
                  .unwrap_or_default()
                  == tp
            })
            .count();
          let fg = st.active_account_id.as_deref() == Some(id.as_str())
            || st.split_secondary_account_id.as_deref() == Some(id.as_str());
          (false, false, same_cnt >= limit, fg)
        }
      };
      if should_skip_already {
        continue;
      }
      if should_skip_limit {
        break;
      }
      if should_skip_proxy {
        skipped_same_proxy.push(alias.clone());
        continue;
      }
      let _ = self.ensure_account_view(app, id, is_fg).await;
      let label_opt = {
        let st = self.inner.lock().await;
        st.warm_pool.get(id).map(|x| x.webview_label.clone())
      };
      if let Some(wv) = label_opt.and_then(|l| app.get_webview(&l)) {
        let _ = wv.eval("window.__siteSetBgSuspended && window.__siteSetBgSuspended(false);");
      }
      if idx + 1 < targets.len() {
        tokio::time::sleep(Duration::from_millis(650)).await;
      }
    }
    let warmed: Vec<Value> = {
      let st = self.inner.lock().await;
      targets
        .iter()
        .filter_map(|(id, alias)| {
          let e = st.warm_pool.get(id)?;
          Some(json!({
            "id": id,
            "alias": alias,
            "ready": e.ready,
          }))
        })
        .collect()
    };
    let _ = self.emit_snapshot(app).await;
    json!({
      "ok": true,
      "warmedCount": warmed.len(),
      "accounts": warmed,
      "skippedSameProxy": skipped_same_proxy
    })
  }


}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn validates_safe_account_ids() {
    assert!(is_safe_account_id("a1b2c3d4-e5f6-4789-abcd-0123456789ef"));
    assert!(is_safe_account_id("legacy_acc_1"));
    assert!(!is_safe_account_id(""));
    assert!(!is_safe_account_id("../evil"));
    assert!(!is_safe_account_id("foo/bar"));
    assert!(!is_safe_account_id("foo\\bar"));
    assert!(!is_safe_account_id("acc.with.dots"));
  }

  #[test]

  #[test]
  fn download_dir_path_validation_accepts_absolute_and_unc_only() {
    assert!(AppManager::is_valid_absolute_or_unc_download_path("D:\\Downloads"));
    assert!(AppManager::is_valid_absolute_or_unc_download_path("D:/SiteFiles/out"));
    assert!(AppManager::is_valid_absolute_or_unc_download_path("\\\\nas01\\share\\site"));
    assert!(AppManager::is_valid_absolute_or_unc_download_path("\\\\192.168.1.10\\public"));
    assert!(!AppManager::is_valid_absolute_or_unc_download_path("D:relative\\path"));
    assert!(!AppManager::is_valid_absolute_or_unc_download_path("downloads\\site"));
    assert!(!AppManager::is_valid_absolute_or_unc_download_path("\\\\onlyserver"));
    assert!(!AppManager::is_valid_absolute_or_unc_download_path("\\\\"));
    assert!(AppManager::validate_download_dir("   ").unwrap().is_empty());
    assert!(AppManager::validate_download_dir("D:\\bad\npath").is_err());
    assert!(AppManager::validate_download_dir("relative/dir").is_err());
  }

  #[test]
  fn account_browser_args_includes_proxy_server_when_configured() {
    let base = "--disable-popup-blocking --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
    assert_eq!(AppManager::build_account_browser_args(None), base);

    let socks = Url::parse("socks5://127.0.0.1:12321").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&socks)),
      format!("{base} --proxy-server=socks5://127.0.0.1:12321")
    );

    let socks5h = Url::parse("socks5h://127.0.0.1:10808").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&socks5h)),
      format!("{base} --proxy-server=socks5://127.0.0.1:10808")
    );

    let http = Url::parse("http://127.0.0.1:7890").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&http)),
      format!("{base} --proxy-server=http://127.0.0.1:7890")
    );

    let http_default = Url::parse("http://proxy.example.com:80").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&http_default)),
      format!("{base} --proxy-server=http://proxy.example.com:80")
    );

    let https = Url::parse("https://proxy.example.com:8443").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&https)),
      format!("{base} --proxy-server=https://proxy.example.com:8443")
    );

    let ipv6 = Url::parse("socks5://[::1]:1080").unwrap();
    assert_eq!(
      AppManager::build_account_browser_args(Some(&ipv6)),
      format!("{base} --proxy-server=socks5://[::1]:1080")
    );

    let ftp = Url::parse("ftp://127.0.0.1:21").unwrap();
    assert_eq!(AppManager::build_account_browser_args(Some(&ftp)), base);
  }
}

fn urlencoding(s: &str) -> String {
  let mut out = String::new();
  for b in s.bytes() {
    match b {
      b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
      _ => out.push_str(&format!("%{b:02X}")),
    }
  }
  out
}
