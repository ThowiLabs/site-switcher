mod crypto_backup;
mod github_sync;
mod manager;
mod models;
mod site_scripts;
mod native_i18n;
mod proxy_relay;
mod updater;

use manager::AppManager;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, State};

static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static SINGLE_INSTANCE_MUTEX_HANDLE: AtomicUsize = AtomicUsize::new(0);
const TRAY_ID: &str = "site-switcher-tray";

fn build_tray_menu(app: &AppHandle, lang: native_i18n::NativeLang) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
  let show_item = MenuItemBuilder::with_id("tray_toggle", lang.tray_toggle()).build(app)?;
  let upd_item = MenuItemBuilder::with_id("tray_update", lang.tray_check_update()).build(app)?;
  let quit_item = MenuItemBuilder::with_id("tray_quit", lang.tray_quit()).build(app)?;
  MenuBuilder::new(app)
    .item(&show_item)
    .item(&upd_item)
    .separator()
    .item(&quit_item)
    .build()
}

/// Rebuilds the tray menu after the renderer reports a different UI language.
pub(crate) fn refresh_tray_menu(app: &AppHandle, lang: native_i18n::NativeLang) {
  let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
  if let Ok(menu) = build_tray_menu(app, lang) {
    let _ = tray.set_menu(Some(menu));
  }
}

#[tauri::command]
async fn dispatch(
  app: AppHandle,
  mgr: State<'_, Arc<AppManager>>,
  webview: tauri::Webview,
  method: String,
  args: Vec<Value>,
) -> Result<Value, String> {
  if webview.label() != "manager" {
    return Err("Solo la vista principal puede usar el puente local".into());
  }
  mgr.dispatch(&app, &method, args).await
}

fn toggle_main_window(app: &AppHandle) {
  if let Some(win) = app.get_window("main") {
    if win.is_visible().unwrap_or(false) && win.is_focused().unwrap_or(false) {
      let _ = win.hide();
    } else {
      let _ = win.unminimize();
      let _ = win.show();
      let _ = win.set_focus();
    }
  }
}

pub fn run() {
  if !acquire_single_instance_or_wake_existing() {
    return;
  }
  let app_version = env!("CARGO_PKG_VERSION").to_string();
  let mgr = Arc::new(AppManager::new(&app_version));

  #[cfg(target_os = "linux")]
  apply_linux_render_mode(mgr.effective_gpu_mode_sync());

  let builder = tauri::Builder::default();
  // Linux: a second launch focuses the running window instead of adding a second tray icon
  // (Windows does the same with a named mutex in acquire_single_instance_or_wake_existing).
  #[cfg(target_os = "linux")]
  let builder = {
    let mgr_wake = Arc::clone(&mgr);
    builder.plugin(tauri_plugin_single_instance::init(move |app, _argv, _cwd| {
      if let Some(win) = app.get_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
      }
      let m = Arc::clone(&mgr_wake);
      let a = app.clone();
      tauri::async_runtime::spawn(async move {
        m.recompute_bounds(&a).await;
        m.schedule_layout_watchdog(&a);
      });
    }))
  };

  builder
    .plugin(tauri_plugin_notification::init())
    .manage(Arc::clone(&mgr))
    .setup(move |app| {
      let tray_lang = native_i18n::NativeLang::from_pref(&mgr.native_language_sync());
      let tray_menu = build_tray_menu(app.handle(), tray_lang)?;

      let mgr_tray = Arc::clone(&mgr);
      let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("SiteSwitcher")
        .menu(&tray_menu)
        .on_menu_event(move |app_handle, ev| match ev.id().as_ref() {
          "tray_toggle" => toggle_main_window(app_handle),
          "tray_update" => {
            let m = Arc::clone(&mgr_tray);
            let a = app_handle.clone();
            tauri::async_runtime::spawn(async move {
              let _ = m.perform_update_check(&a, false).await;
            });
          }
          "tray_quit" => {
            QUIT_REQUESTED.store(true, Ordering::SeqCst);
            if let Some(tray) = app_handle.remove_tray_by_id(TRAY_ID) {
              let _ = tray.set_visible(false);
            }
            app_handle.exit(0);
          }
          _ => {}
        })
        .on_tray_icon_event(|tray, event| {
          if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
          } = event
          {
            toggle_main_window(tray.app_handle());
          }
        });
      if let Some(icon) = app.default_window_icon() {
        tray_builder = tray_builder.icon(icon.clone());
      }
      let _ = tray_builder.build(app)?;

      let main_window = tauri::window::WindowBuilder::new(app, "main")
        .title("SiteSwitcher")
        .inner_size(1360.0, 880.0)
        .min_inner_size(980.0, 640.0)
        .build()?;

      if let Some(saved) = mgr.saved_window_bounds_sync() {
        let w = saved.width.max(980);
        let h = saved.height.max(640);
        let visible_on_monitor = main_window
          .available_monitors()
          .ok()
          .map(|mons| {
            mons.iter().any(|mon| {
              let mp = mon.position();
              let ms = mon.size();
              let mx1 = mp.x;
              let my1 = mp.y;
              let mx2 = mp.x.saturating_add(ms.width as i32);
              let my2 = mp.y.saturating_add(ms.height as i32);
              let wx1 = saved.x;
              let wy1 = saved.y;
              let wx2 = saved.x.saturating_add(w as i32);
              let wy2 = saved.y.saturating_add(h as i32);
              let overlap_w = wx2.min(mx2) - wx1.max(mx1);
              let overlap_h = wy2.min(my2) - wy1.max(my1);
              overlap_w >= 120 && overlap_h >= 80
            })
          })
          .unwrap_or(false);
        let _ = main_window.set_size(tauri::PhysicalSize::new(w, h));
        if visible_on_monitor {
          let _ = main_window.set_position(tauri::PhysicalPosition::new(saved.x, saved.y));
        }
        if saved.maximized {
          let _ = main_window.maximize();
        }
      }

      let init_scale = main_window.scale_factor().unwrap_or(1.0);
      let init_phys = main_window
        .inner_size()
        .unwrap_or(tauri::PhysicalSize::new(1360, 880));
      let init_w = (init_phys.width as f64 / init_scale).max(980.0);
      let init_h = (init_phys.height as f64 / init_scale).max(640.0);

      let gpu_mode = mgr.effective_gpu_mode_sync();
      let gpu_args = AppManager::gpu_browser_args_for_mode(gpu_mode);
      let mut manager_builder =
        tauri::webview::WebviewBuilder::new("manager", tauri::WebviewUrl::App("index.html".into()))
          .disable_drag_drop_handler()
          .on_navigation(|url| {
            url.scheme() == "tauri"
              || url.domain() == Some("tauri.localhost")
              || (cfg!(dev) && url.host_str() == Some("localhost"))
          });
      if !gpu_args.is_empty() {
        manager_builder = manager_builder.additional_browser_args(gpu_args);
      }

      let _manager_wv = main_window.add_child(
        manager_builder,
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(init_w, init_h),
      )?;

      spawn_single_instance_wake_listener(app.handle().clone(), Arc::clone(&mgr));

      let app_for_ev = app.handle().clone();
      let mgr_for_ev = Arc::clone(&mgr);
      main_window.on_window_event(move |event| match event {
        tauri::WindowEvent::Resized(_)
        | tauri::WindowEvent::Moved(_)
        | tauri::WindowEvent::ScaleFactorChanged { .. } => {
          let a = app_for_ev.clone();
          let m = Arc::clone(&mgr_for_ev);
          tauri::async_runtime::spawn(async move {
            m.recompute_bounds(&a).await;
            m.save_window_bounds_from_window(&a, false).await;
          });
        }
        tauri::WindowEvent::Focused(true) => {
          let a = app_for_ev.clone();
          let m = Arc::clone(&mgr_for_ev);
          tauri::async_runtime::spawn(async move {
            m.recompute_bounds(&a).await;
          });
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
          mgr_for_ev.flush_window_bounds_sync(&app_for_ev);
          if !QUIT_REQUESTED.load(Ordering::SeqCst) {
            let minimize = mgr_for_ev.minimize_to_tray_enabled_fast();
            if minimize {
              api.prevent_close();
              if let Some(win) = app_for_ev.get_window("main") {
                let _ = win.hide();
              }
            }
          }
        }
        _ => {}
      });

      let app_boot = app.handle().clone();
      let mgr_boot = Arc::clone(&mgr);
      tauri::async_runtime::spawn(async move {
        mgr_boot.run_startup_tasks(&app_boot).await;
      });

      Ok(())
    })
    .invoke_handler(tauri::generate_handler![dispatch])
    .build(tauri::generate_context!())
    .expect("error while building SiteSwitcher Windows app")
    .run(|app_handle, event| {
      if matches!(event, tauri::RunEvent::Exit) {
        if let Some(tray) = app_handle.remove_tray_by_id("site-switcher-tray") {
          let _ = tray.set_visible(false);
        }
      }
    });
}

/// Linux: "software" rendering mode turns off WebKitGTK's DMA-BUF renderer and compositing,
/// the usual fix for blank or black webviews on some GPU / Wayland driver combinations.
/// The AppImage bundles its own WebKitGTK and graphics libraries, which do not match the host's
/// GPU stack, so it turns off the DMA-BUF renderer by default (the .deb uses the system WebKitGTK).
/// Must run before the first webview is created; variables the user already set win.
#[cfg(target_os = "linux")]
fn apply_linux_render_mode(mode: &str) {
  let keys: &[&str] = if mode == "software" {
    &["WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE"]
  } else if std::env::var_os("APPIMAGE").is_some() {
    &["WEBKIT_DISABLE_DMABUF_RENDERER"]
  } else {
    &[]
  };
  for key in keys {
    if std::env::var_os(key).is_none() {
      std::env::set_var(key, "1");
    }
  }
}

#[cfg(target_os = "windows")]
static HOTKEY_THREAD_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(target_os = "windows")]
static HOTKEY_PACKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(target_os = "windows")]
pub fn parse_win32_hotkey(raw: &str) -> Option<(u32, u32)> {
  const MOD_ALT: u32 = 0x0001;
  const MOD_CONTROL: u32 = 0x0002;
  const MOD_SHIFT: u32 = 0x0004;
  const MOD_WIN: u32 = 0x0008;
  const MOD_NOREPEAT: u32 = 0x4000;
  let mut mods: u32 = MOD_NOREPEAT;
  let mut vk: Option<u32> = None;
  for part in raw.split('+').map(str::trim).filter(|s| !s.is_empty()) {
    match part.to_ascii_lowercase().as_str() {
      "ctrl" | "control" => mods |= MOD_CONTROL,
      "alt" | "option" | "opt" => mods |= MOD_ALT,
      "shift" => mods |= MOD_SHIFT,
      "meta" | "cmd" | "command" | "super" | "win" => mods |= MOD_WIN,
      "space" => vk = Some(0x20),
      other => {
        if other.len() == 1 {
          let b = other.as_bytes()[0].to_ascii_uppercase();
          if b.is_ascii_uppercase() || b.is_ascii_digit() {
            vk = Some(b as u32);
          } else {
            return None;
          }
        } else if let Some(num_s) = other.strip_prefix('f') {
          if let Ok(n) = num_s.parse::<u32>() {
            if (1..=12).contains(&n) {
              vk = Some(0x70 + (n - 1));
            } else {
              return None;
            }
          } else {
            return None;
          }
        } else {
          return None;
        }
      }
    }
  }
  let has_primary = (mods & (MOD_CONTROL | MOD_ALT | MOD_WIN)) != 0;
  if !has_primary {
    return None;
  }
  vk.map(|k| (mods, k))
}

#[cfg(target_os = "windows")]
fn encode_wide_z(s: &str) -> Vec<u16> {
  s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ensures only one SiteSwitcher process runs per Windows user session.
/// If an existing instance is already running (foreground or hidden in tray),
/// signals it to restore & focus its main window and returns `false` so the
/// duplicate launch exits immediately without creating a second tray icon.
#[cfg(target_os = "windows")]
fn acquire_single_instance_or_wake_existing() -> bool {
  const ERROR_ALREADY_EXISTS: u32 = 183;
  const EVENT_MODIFY_STATE: u32 = 0x0002;
  const SW_RESTORE: i32 = 9;

  #[link(name = "kernel32")]
  extern "system" {
    fn CreateMutexW(
      lp_mutex_attributes: *const std::ffi::c_void,
      b_initial_owner: i32,
      lp_name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn GetLastError() -> u32;
    fn OpenEventW(
      dw_desired_access: u32,
      b_inherit_handle: i32,
      lp_name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn SetEvent(h_event: *mut std::ffi::c_void) -> i32;
    fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
  }

  #[link(name = "user32")]
  extern "system" {
    fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
    fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> *mut std::ffi::c_void;
    fn ShowWindow(h_wnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
    fn SetForegroundWindow(h_wnd: *mut std::ffi::c_void) -> i32;
  }

  let mutex_name = encode_wide_z("Local\\SiteSwitcherSingleInstanceMutex");
  let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
  if handle.is_null() {
    // Fail-open if OS refuses mutex creation so app still launches
    return true;
  }
  let err = unsafe { GetLastError() };
  if err == ERROR_ALREADY_EXISTS {
    unsafe {
      // ASFW_ANY (0xFFFFFFFF): allow the running instance to foreground itself when woken
      let _ = AllowSetForegroundWindow(0xFFFF_FFFF);
    }
    let wake_name = encode_wide_z("Local\\SiteSwitcherSingleInstanceWake");
    let ev = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wake_name.as_ptr()) };
    if !ev.is_null() {
      unsafe {
        let _ = SetEvent(ev);
        let _ = CloseHandle(ev);
      }
    } else {
      let title = encode_wide_z("SiteSwitcher");
      let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
      if !hwnd.is_null() {
        unsafe {
          let _ = ShowWindow(hwnd, SW_RESTORE);
          let _ = SetForegroundWindow(hwnd);
        }
      }
    }
    unsafe {
      let _ = CloseHandle(handle);
    }
    return false;
  }
  SINGLE_INSTANCE_MUTEX_HANDLE.store(handle as usize, Ordering::SeqCst);
  true
}

#[cfg(not(target_os = "windows"))]
fn acquire_single_instance_or_wake_existing() -> bool {
  true
}

#[cfg(target_os = "windows")]
fn spawn_single_instance_wake_listener(app: AppHandle, mgr: Arc<AppManager>) {
  std::thread::spawn(move || {
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
      fn CreateEventW(
        lp_event_attributes: *const std::ffi::c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
      ) -> *mut std::ffi::c_void;
      fn WaitForSingleObject(h_handle: *mut std::ffi::c_void, dw_milliseconds: u32) -> u32;
      fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    let wake_name = encode_wide_z("Local\\SiteSwitcherSingleInstanceWake");
    let ev = unsafe { CreateEventW(std::ptr::null(), 0, 0, wake_name.as_ptr()) };
    if ev.is_null() {
      return;
    }
    loop {
      let res = unsafe { WaitForSingleObject(ev, INFINITE) };
      if res != WAIT_OBJECT_0 {
        break;
      }
      if let Some(win) = app.get_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
      }
      let m = Arc::clone(&mgr);
      let a = app.clone();
      tauri::async_runtime::spawn(async move {
        m.recompute_bounds(&a).await;
        m.schedule_layout_watchdog(&a);
      });
    }
    unsafe {
      let _ = CloseHandle(ev);
    }
  });
}

#[cfg(not(target_os = "windows"))]
fn spawn_single_instance_wake_listener(_app: AppHandle, _mgr: Arc<AppManager>) {}
