use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis() as i64)
    .unwrap_or(0)
}


/// Un sitio web configurable (proposito general): URL de inicio y dominios
/// permitidos para popups/OAuth. Cada cuenta pertenece a un sitio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteRecord {
  pub id: String,
  #[serde(default)]
  pub name: String,
  #[serde(default)]
  pub home_url: String,
  #[serde(default)]
  pub allowed_hosts: Vec<String>,
  #[serde(default)]
  pub color: String,
  #[serde(default)]
  pub user_agent: Option<String>,
  #[serde(default = "now_ms")]
  pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
  #[serde(default)]
  pub site_id: Option<String>,
  pub id: String,
  pub alias: String,
  pub email: Option<String>,
  pub display_name: Option<String>,
  #[serde(default)]
  pub note: String,
  #[serde(default = "now_ms")]
  pub created_at_ms: i64,
  #[serde(default)]
  pub auto_alias: bool,
  pub proxy_url: Option<String>,
  pub timezone: Option<String>,
  pub avatar_url: Option<String>,
  #[serde(default = "default_unknown")]
  pub auth_state: String,
  pub cookie_expires_at_ms: Option<i64>,
  #[serde(default)]
  pub cookie_session_only: bool,
  pub last_synced_at_ms: Option<i64>,
  #[serde(default)]
  pub pinned: bool,
  #[serde(default)]
  pub tags: Vec<String>,
  #[serde(default)]
  pub email_locked: bool,
  /// URL del sitio de la cuenta; se rellena al exportar el respaldo para que
  /// cada cuenta lleve la URL de su sitio aunque falte la lista de sitios.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub site_url: Option<String>,
}

fn default_unknown() -> String {
  "unknown".to_string()
}




fn default_true() -> bool {
  true
}




















#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavConfig {
  #[serde(default)]
  pub url: String,
  #[serde(default)]
  pub username: String,
  #[serde(default)]
  pub password: String,
  #[serde(default = "default_dav_file")]
  pub filename: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubSyncConfig {
  #[serde(default)]
  pub token: String,
  #[serde(default)]
  pub app_id: i64,
  #[serde(default)]
  pub app_slug: String,
  #[serde(default)]
  pub app_name: String,
  #[serde(default)]
  pub client_id: String,
  #[serde(default)]
  pub client_secret: String,
  #[serde(default)]
  pub pem: String,
  #[serde(default)]
  pub installation_id: i64,
  #[serde(default)]
  pub login: String,
  #[serde(default = "default_github_repo")]
  pub repo: String,
  #[serde(default = "default_github_file")]
  pub filename: String,
}

impl Default for GitHubSyncConfig {
  fn default() -> Self {
    Self { token: String::new(), app_id: 0, app_slug: String::new(), app_name: String::new(), client_id: String::new(), client_secret: String::new(), pem: String::new(), installation_id: 0, login: String::new(), repo: default_github_repo(), filename: default_github_file() }
  }
}

fn default_github_repo() -> String {
  "site-switcher-backups".to_string()
}
fn default_github_file() -> String {
  "site-switcher-backup.sitebackup".to_string()
}

fn default_dav_file() -> String {
  "site-switcher-sync.sitebackup".to_string()
}

impl Default for WebDavConfig {
  fn default() -> Self {
    Self {
      url: String::new(),
      username: String::new(),
      password: String::new(),
      filename: default_dav_file(),
    }
  }
}

pub fn generate_random_hex(byte_count: usize) -> String {
  use rand::RngCore;
  let mut buf = vec![0u8; byte_count];
  rand::rngs::OsRng.fill_bytes(&mut buf);
  buf.iter().map(|b| format!("{:02x}", b)).collect()
}
















#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
  pub x: i32,
  pub y: i32,
  pub width: u32,
  pub height: u32,
  #[serde(default)]
  pub maximized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
  #[serde(default = "default_system")]
  pub theme: String,
  #[serde(default = "default_gpu_mode")]
  pub windows_gpu_mode: String,
  #[serde(default = "default_true")]
  pub minimize_to_tray: bool,
  #[serde(default = "default_shortcut")]
  pub global_shortcut: String,
  #[serde(default)]
  pub isolate_same_proxy_keep_alive: bool,
  #[serde(default = "default_warm_limit")]
  pub same_proxy_warm_limit: i32,
  #[serde(default = "default_proxy_conflict_alert_mode")]
  pub proxy_conflict_alert_mode: String,
  #[serde(default)]
  pub pause_background_connections: bool,
  #[serde(default = "default_true")]
  pub desktop_notifications: bool,
  #[serde(default = "default_sync_mins")]
  pub silent_sync_interval_mins: i32,
  #[serde(default)]
  pub download_dir: String,
  #[serde(default)]
  pub webdav: WebDavConfig,
  #[serde(default)]
  pub github: GitHubSyncConfig,
  #[serde(default = "default_true")]
  pub auto_check_updates: bool,
  #[serde(default)]
  pub auto_warmup_on_start: bool,
  #[serde(default)]
  pub window_bounds: Option<WindowBounds>,
  /// Resolved UI language reported by the renderer ("zh-CN", "zh-TW", "en-US", "ko-KR", "ru-RU",
  /// "vi-VN", "id-ID"), used for the tray menu, toast notifications and native dialogs. Empty = zh-CN.
  #[serde(default)]
  pub native_language: String,
}

fn default_system() -> String {
  "system".to_string()
}
fn default_gpu_mode() -> String {
  "auto".to_string()
}
fn default_shortcut() -> String {
  "CommandOrControl+Shift+M".to_string()
}
fn default_warm_limit() -> i32 {
  8
}
fn default_proxy_conflict_alert_mode() -> String {
  "soft".to_string()
}
fn default_sync_mins() -> i32 {
  15
}

impl Default for AppSettings {
  fn default() -> Self {
    Self {
      theme: default_system(),
      windows_gpu_mode: default_gpu_mode(),
      minimize_to_tray: true,
      global_shortcut: default_shortcut(),
      isolate_same_proxy_keep_alive: false,
      same_proxy_warm_limit: 8,
      proxy_conflict_alert_mode: default_proxy_conflict_alert_mode(),
      pause_background_connections: false,
      desktop_notifications: true,
      silent_sync_interval_mins: 15,
      download_dir: String::new(),
      webdav: WebDavConfig::default(),
      github: GitHubSyncConfig::default(),
      auto_check_updates: true,
      auto_warmup_on_start: false,
      window_bounds: None,
      native_language: String::new(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
  pub status: String,
  pub current_version: String,
  pub latest_version: Option<String>,
  pub has_update: bool,
  pub release_title: Option<String>,
  pub release_notes: Option<String>,
  pub release_url: Option<String>,
  pub download_url: Option<String>,
  pub asset_name: Option<String>,
  pub asset_size: Option<i64>,
  #[serde(default)]
  pub asset_sha256: Option<String>,
  pub published_at: Option<String>,
  pub checked_at_ms: Option<i64>,
  pub progress: f64,
  pub message: Option<String>,
}

impl UpdateState {
  pub fn initial(ver: &str) -> Self {
    Self {
      status: "idle".to_string(),
      current_version: ver.to_string(),
      latest_version: None,
      has_update: false,
      release_title: None,
      release_notes: None,
      release_url: None,
      download_url: None,
      asset_name: None,
      asset_size: None,
      asset_sha256: None,
      published_at: None,
      checked_at_ms: None,
      progress: 0.0,
      message: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieSpec {
  pub name: String,
  pub value: String,
  pub domain: String,
  pub path: String,
  pub secure: bool,
  pub http_only: bool,
  pub same_site: Option<String>,
  pub expiration_date: Option<f64>,
  pub host_only: Option<bool>,
  pub session: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPageError {
  pub account_id: String,
  pub message: String,
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItemRecord {
  pub id: String,
  pub filename: String,
  pub path: String,
  pub received_bytes: i64,
  pub total_bytes: i64,
  pub status: String,
  pub error: Option<String>,
  pub updated_at_ms: i64,
}
















#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreFile {
  #[serde(default = "default_store_ver")]
  pub version: i32,
  #[serde(default)]
  pub sites: Vec<SiteRecord>,
  #[serde(default)]
  pub accounts: Vec<AccountRecord>,
  pub last_active_account_id: Option<String>,
  #[serde(default)]
  pub mcp_gateway_token: String,
  #[serde(default)]
  pub settings: AppSettings,
}

fn default_store_ver() -> i32 {
  3
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerSnapshot {
  pub platform: String,
  pub app_version: String,
  pub active_section: String,
  pub sites: Vec<SiteRecord>,
  pub accounts: Vec<AccountRecord>,
  pub active_account_id: Option<String>,
  pub warm_account_ids: Vec<String>,
  pub account_errors: Vec<AccountPageError>,
  pub syncing_account_ids: Vec<String>,
  pub settings: AppSettings,
  pub global_shortcut_active: bool,
  pub global_shortcut_error: Option<String>,
  pub notice: Option<String>,
  pub user_data_dir: String,
  pub update_state: UpdateState,
  pub downloads: Vec<DownloadItemRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
  pub ok: bool,
  pub status_code: Option<i32>,
  pub latency_ms: i64,
  pub message: String,
  /// Exit IP seen through the tested proxy chain. None when no proxy was
  /// configured (the lookup does not run then) or when it failed; the
  /// failure lands in `exit_ip_error` and is never masked by a direct
  /// lookup, which would report the machine's real IP instead.
  #[serde(default)]
  pub exit_ip: Option<String>,
  /// Two-letter country code for the exit IP, when the endpoint gives one.
  #[serde(default)]
  pub exit_country: Option<String>,
  /// Why the exit IP lookup failed, with proxy credentials redacted.
  /// `ok` keeps describing example.com connectivity only.
  #[serde(default)]
  pub exit_ip_error: Option<String>,
}

fn default_backup_version() -> i32 {
  1
}
fn default_backup_kdf() -> String {
  "pbkdf2-sha256".to_string()
}
fn default_backup_iterations() -> u32 {
  120_000
}
fn default_backup_cipher() -> String {
  "AES-256-GCM".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPayload {
  #[serde(default = "default_backup_version")]
  pub version: i32,
  #[serde(default = "now_ms")]
  pub exported_at_ms: i64,
  #[serde(default)]
  pub sites: Vec<SiteRecord>,
  #[serde(default)]
  pub accounts: Vec<AccountRecord>,
  #[serde(default)]
  pub account_cookies: HashMap<String, Vec<CookieSpec>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
  #[serde(default)]
  pub account_count: usize,
  #[serde(default)]
  pub cookie_account_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEnvelope {
  pub format: String,
  #[serde(default = "default_backup_version")]
  pub version: i32,
  #[serde(default = "default_backup_kdf")]
  pub kdf: String,
  #[serde(default = "default_backup_iterations")]
  pub iterations: u32,
  #[serde(default = "default_backup_cipher")]
  pub cipher: String,
  pub salt: String,
  pub iv: String,
  pub tag: String,
  pub ciphertext: String,
  #[serde(default = "now_ms", alias = "createdAtMs")]
  pub exported_at_ms: i64,
  #[serde(default)]
  pub summary: BackupSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncImportSummary {
  pub added_accounts: usize,
  pub updated_accounts: usize,
  pub imported_cookie_accounts: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavTestResult {
  pub ok: bool,
  pub status_code: Option<i32>,
  pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavPushResult {
  pub ok: bool,
  pub remote_url: String,
  pub account_count: usize,
  pub size_bytes: usize,
}








pub fn default_sites(ts: i64) -> Vec<SiteRecord> {
  let preset = |id: &str, name: &str, home: &str, hosts: &[&str], color: &str| SiteRecord {
    id: id.to_string(),
    name: name.to_string(),
    home_url: home.to_string(),
    allowed_hosts: hosts.iter().map(|h| h.to_string()).collect(),
    color: color.to_string(),
    user_agent: None,
    created_at_ms: ts,
  };
  vec![
    preset("preset-github", "GitHub", "https://github.com/", &["*.github.com", "*.githubusercontent.com"], "#e8eaed"),
    preset("preset-chatgpt", "ChatGPT", "https://chatgpt.com/", &["*.openai.com", "auth.openai.com"], "#10a37f"),
    preset("preset-claude", "Claude", "https://claude.ai/", &["*.claude.ai", "*.anthropic.com"], "#d97757"),
    preset("preset-gemini", "Gemini", "https://gemini.google.com/", &["*.google.com"], "#4285f4"),
    preset("preset-x", "X", "https://x.com/", &["*.x.com", "*.twitter.com"], "#e8eaed"),
    preset("preset-reddit", "Reddit", "https://www.reddit.com/", &["*.reddit.com"], "#ff4500"),
    preset("preset-gmail", "Gmail", "https://mail.google.com/", &["*.google.com"], "#ea4335"),
    preset("preset-whatsapp", "WhatsApp Web", "https://web.whatsapp.com/", &["*.whatsapp.com", "*.whatsapp.net"], "#25d366"),
  ]
}

pub fn create_default_store() -> StoreFile {
  let ts = now_ms();
  StoreFile {
    version: 3,
    sites: default_sites(ts),
    accounts: vec![],
    last_active_account_id: None,
    mcp_gateway_token: String::new(),
    settings: AppSettings::default(),
  }
}

pub fn load_store(path: &Path) -> StoreFile {
  let Ok(raw) = fs::read_to_string(path) else {
    return create_default_store();
  };
  let Ok(mut parsed) = serde_json::from_str::<StoreFile>(&raw) else {
    return create_default_store();
  };
  if parsed.sites.is_empty() {
    parsed.sites = default_sites(now_ms());
  }
  // Restaurar «varios sitios abiertos sin cerrarse»: los ajustes guardados con
  // los valores por defecto antiguos (límite 2 + pausar fondo) cerraban las
  // vistas al cambiar de cuenta.
  if parsed.settings.same_proxy_warm_limit <= 2 && parsed.settings.pause_background_connections {
    parsed.settings.same_proxy_warm_limit = 8;
    parsed.settings.pause_background_connections = false;
  }
  parsed
}

pub fn save_store_atomic(store: &StoreFile, path: &Path) {
  if let Some(dir) = path.parent() {
    let _ = fs::create_dir_all(dir);
  }
  let Ok(json) = serde_json::to_string_pretty(store) else {
    return;
  };
  let tmp = path.with_extension(format!("tmp.{}", uuid::Uuid::new_v4()));
  if fs::write(&tmp, json).is_ok() {
    if fs::rename(&tmp, path).is_err() {
      let _ = fs::copy(&tmp, path);
      let _ = fs::remove_file(&tmp);
    }
  }
}
