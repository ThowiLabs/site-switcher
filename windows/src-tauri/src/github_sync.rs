//! Sincronización del respaldo cifrado con un repo privado de GitHub.
//! Conexión como en ThowiLabs-MCP: GitHub App creada por manifiesto
//! (un clic, sin rellenar formularios), instalación y autorización de
//! usuario. Alternativa: token personal. Cada subida es un commit con
//! la fecha del respaldo.
use crate::crypto_backup::{decrypt_backup_envelope, encrypt_backup_payload};
use crate::models::{now_ms, BackupPayload, GitHubSyncConfig};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubSyncResult {
  pub repo: String,
  pub commit_message: String,
  pub account_count: usize,
  pub created_repo: bool,
}

#[derive(Debug, Clone)]
pub struct ManifestConversion {
  pub id: i64,
  pub slug: String,
  pub name: String,
  pub client_id: String,
  pub client_secret: String,
  pub pem: String,
  pub owner_login: String,
}

fn api_client(token: Option<&str>) -> Result<reqwest::Client, String> {
  let mut headers = reqwest::header::HeaderMap::new();
  if let Some(t) = token.filter(|t| !t.trim().is_empty()) {
    headers.insert(
      reqwest::header::AUTHORIZATION,
      reqwest::header::HeaderValue::from_str(&format!("Bearer {}", t.trim()))
        .map_err(|_| "Token de GitHub no válido".to_string())?,
    );
  }
  headers.insert(
    reqwest::header::ACCEPT,
    reqwest::header::HeaderValue::from_static("application/vnd.github+json"),
  );
  headers.insert(
    reqwest::header::USER_AGENT,
    reqwest::header::HeaderValue::from_static("SiteSwitcher"),
  );
  reqwest::Client::builder()
    .default_headers(headers)
    .build()
    .map_err(|e| format!("No se pudo crear el cliente de GitHub: {e}"))
}

async fn gh_error(resp: reqwest::Response, ctx: &str) -> String {
  let status = resp.status();
  let body: Value = resp.json().await.unwrap_or(Value::Null);
  let msg = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
  format!("{ctx} (HTTP {status}): {msg}")
}

/// Convierte el código del manifiesto en las credenciales de la GitHub App.
pub async fn convert_manifest(code: &str) -> Result<ManifestConversion, String> {
  let c = api_client(None)?;
  let resp = c
    .post(format!(
      "https://api.github.com/app-manifests/{}/conversions",
      code.trim()
    ))
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if !resp.status().is_success() {
    return Err(gh_error(resp, "No se pudo crear la GitHub App").await);
  }
  let b: Value = resp.json().await.map_err(|e| e.to_string())?;
  let get = |k: &str| b.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
  let conv = ManifestConversion {
    id: b.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
    slug: get("slug"),
    name: get("name"),
    client_id: get("client_id"),
    client_secret: get("client_secret"),
    pem: get("pem"),
    owner_login: b
      .get("owner")
      .and_then(|o| o.get("login"))
      .and_then(|v| v.as_str())
      .unwrap_or("")
      .to_string(),
  };
  if conv.id <= 0 || conv.slug.is_empty() || conv.pem.is_empty() {
    return Err("GitHub devolvió una app incompleta".into());
  }
  Ok(conv)
}

/// Intercambia el código OAuth de usuario por un access token.
pub async fn exchange_user_code(
  client_id: &str,
  client_secret: &str,
  code: &str,
  redirect_uri: &str,
) -> Result<String, String> {
  let c = api_client(None)?;
  let resp = c
    .post("https://github.com/login/oauth/access_token")
    .header(reqwest::header::ACCEPT, "application/json")
    .form(&[
      ("client_id", client_id),
      ("client_secret", client_secret),
      ("code", code),
      ("redirect_uri", redirect_uri),
    ])
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  let b: Value = resp.json().await.map_err(|e| e.to_string())?;
  if let Some(t) = b.get("access_token").and_then(|v| v.as_str()) {
    return Ok(t.to_string());
  }
  Err(format!(
    "GitHub no autorizó: {}",
    b.get("error_description")
      .or_else(|| b.get("error"))
      .and_then(|v| v.as_str())
      .unwrap_or("error desconocido")
  ))
}

pub async fn github_whoami(cfg: &GitHubSyncConfig) -> Result<String, String> {
  if cfg.token.trim().is_empty() {
    return Err("Conecta primero con GitHub o pega un token".into());
  }
  let c = api_client(Some(&cfg.token))?;
  let resp = c
    .get("https://api.github.com/user")
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if !resp.status().is_success() {
    return Err(gh_error(resp, "GitHub rechazó la conexión").await);
  }
  let b: Value = resp.json().await.map_err(|e| e.to_string())?;
  Ok(b.get("login").and_then(|v| v.as_str()).unwrap_or("").to_string())
}

fn repo_parts(cfg: &GitHubSyncConfig) -> Result<(String, String), String> {
  let repo = cfg.repo.trim().trim_matches('/');
  let mut it = repo.split('/');
  match (it.next(), it.next(), it.next()) {
    (Some(o), Some(n), None) if !o.is_empty() && !n.is_empty() => {
      Ok((o.to_string(), n.to_string()))
    }
    _ => Err("Repo no válido: usa el formato usuario/nombre".into()),
  }
}

fn file_path(cfg: &GitHubSyncConfig) -> String {
  if cfg.filename.trim().is_empty() {
    "site-switcher-backup.sitebackup".to_string()
  } else {
    cfg.filename.trim().trim_start_matches('/').to_string()
  }
}

async fn ensure_private_repo(
  c: &reqwest::Client,
  owner: &str,
  name: &str,
) -> Result<bool, String> {
  let resp = c
    .get(format!("https://api.github.com/repos/{owner}/{name}"))
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if resp.status().is_success() {
    let b: Value = resp.json().await.unwrap_or(Value::Null);
    if b.get("private").and_then(|v| v.as_bool()) == Some(false) {
      return Err(format!(
        "El repo {owner}/{name} existe pero es público: usa un repo privado para el respaldo"
      ));
    }
    return Ok(false);
  }
  if resp.status().as_u16() != 404 {
    return Err(gh_error(resp, "No se pudo comprobar el repo").await);
  }
  let resp = c
    .post("https://api.github.com/user/repos")
    .json(&json!({
      "name": name,
      "private": true,
      "description": "Respaldos cifrados de SiteSwitcher (historial de commits = historial de respaldos)",
      "auto_init": true,
    }))
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if !resp.status().is_success() {
    return Err(gh_error(resp, "No se pudo crear el repo privado").await);
  }
  Ok(true)
}

fn backup_date_label() -> String {
  let secs = now_ms() / 1000;
  let days = secs.div_euclid(86_400);
  let tod = secs.rem_euclid(86_400);
  let (h, mi) = (tod / 3600, (tod % 3600) / 60);
  let z = days + 719_468;
  let era = z.div_euclid(146_097);
  let doe = z.rem_euclid(146_097);
  let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
  let y = yoe + era * 400;
  let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  let mp = (5 * doy + 2) / 153;
  let d = doy - (153 * mp + 2) / 5 + 1;
  let m = if mp < 10 { mp + 3 } else { mp - 9 };
  let y = if m <= 2 { y + 1 } else { y };
  format!("Respaldo {y:04}-{m:02}-{d:02} {h:02}:{mi:02} UTC")
}

pub async fn push_github_backup(
  cfg: &GitHubSyncConfig,
  payload: &BackupPayload,
  passphrase: &str,
) -> Result<GitHubSyncResult, String> {
  if cfg.token.trim().is_empty() {
    return Err("Conecta primero con GitHub o pega un token".into());
  }
  let (owner, name) = repo_parts(cfg)?;
  let c = api_client(Some(&cfg.token))?;
  let created_repo = ensure_private_repo(&c, &owner, &name).await?;
  let env = encrypt_backup_payload(payload, passphrase)?;
  let content = serde_json::to_vec_pretty(&env).map_err(|e| e.to_string())?;
  let url = format!(
    "https://api.github.com/repos/{owner}/{name}/contents/{}",
    file_path(cfg)
  );
  let mut sha: Option<String> = None;
  let resp = c
    .get(&url)
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if resp.status().is_success() {
    let b: Value = resp.json().await.unwrap_or(Value::Null);
    sha = b.get("sha").and_then(|v| v.as_str()).map(String::from);
  }
  let message = backup_date_label();
  let mut body = json!({ "message": message, "content": B64.encode(&content) });
  if let Some(sha) = sha {
    body["sha"] = json!(sha);
  }
  let resp = c
    .put(&url)
    .json(&body)
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if !resp.status().is_success() {
    return Err(gh_error(resp, "No se pudo subir el respaldo a GitHub").await);
  }
  Ok(GitHubSyncResult {
    repo: format!("{owner}/{name}"),
    commit_message: message,
    account_count: env.summary.account_count,
    created_repo,
  })
}

pub async fn pull_github_backup(
  cfg: &GitHubSyncConfig,
  passphrase: &str,
) -> Result<BackupPayload, String> {
  if cfg.token.trim().is_empty() {
    return Err("Conecta primero con GitHub o pega un token".into());
  }
  let (owner, name) = repo_parts(cfg)?;
  let c = api_client(Some(&cfg.token))?;
  let resp = c
    .get(format!(
      "https://api.github.com/repos/{owner}/{name}/contents/{}",
      file_path(cfg)
    ))
    .header(reqwest::header::ACCEPT, "application/vnd.github.raw+json")
    .send()
    .await
    .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?;
  if resp.status().as_u16() == 404 {
    return Err(format!("No hay respaldo en {owner}/{name} todavía: sube uno primero"));
  }
  if !resp.status().is_success() {
    return Err(gh_error(resp, "No se pudo bajar el respaldo de GitHub").await);
  }
  let raw = resp.bytes().await.map_err(|e| e.to_string())?;
  decrypt_backup_envelope(&raw, passphrase)
}
