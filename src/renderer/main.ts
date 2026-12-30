import {
  COMMON_TIMEZONE_PRESETS,
  LOCAL_PROXY_PRESETS,
  normalizeProxyInput,
} from "../shared/account-network";
import type {
  AccountRecord,
  AppSection,
  LanguageMode,
  ManagerSnapshot,
  ResolvedLang,
} from "../shared/types";
import type { SiteDesktopApi } from "./bridge";
import { createNativeSiteApi } from "./bridge";
import { loadLanguagePref, resolveLang, saveLanguagePref } from "./i18n";
import { BRAND_LOGO_SVG, ICO } from "./icons";

const api: SiteDesktopApi = createNativeSiteApi();
let snapshot: ManagerSnapshot | null = null;
let languagePref: LanguageMode = loadLanguagePref();
let sidebarCollapsed = false;
let sidebarWidth = Number(localStorage.getItem("site_sidebar_w") || 284) || 284;
let sidebarCompact = localStorage.getItem("site_sidebar_compact") === "1";
let sitesMenuOpen = false;
let ghMethod: "app" | "token" = "app";
let downloadToast: { id: string; filename: string; path: string } | null = null;
let downloadToastTimer: number | null = null;
const seenFinishedDownloads = new Set<string>();
let downloadsSeeded = false;
let miniMode = false;
let splitSecondaryId: string | null = null;
let accountSearch = "";
let selectedTag = "";
let toast: { text: string; isError: boolean } | null = null;
let toastTimer: number | null = null;
let lastHtml = "";
let privacyPin = "";
try { privacyPin = localStorage.getItem("site_privacy_pin") || ""; } catch { /* ignore */ }
let appLocked = Boolean(privacyPin);
let lockError = "";

type ModalState =
  | null
  | { kind: "account"; editingId: string | null; siteId: string; alias: string; email: string; note: string; tags: string; proxyUrl: string; timezone: string; cookieText: string; proxyTestMsg: string }
  | { kind: "site"; editingId: string | null; name: string; homeUrl: string; allowedHosts: string; color: string; userAgent: string }
  | { kind: "update" }
  | { kind: "downloads" }
  | { kind: "pin_setup"; pin1: string; pin2: string; error: string }
  | { kind: "confirm"; title: string; message: string; confirmLabel: string; action: "delete_account" | "clear_session" | "delete_site"; targetId: string };
let modal: ModalState = null;

// Textos en español / inglés / chino según idioma resuelto.
function L(es: string, en: string, zh: string): string {
  const lang = resolveLang(languagePref);
  if (lang === "es-ES") return es;
  if (lang === "zh-CN" || lang === "zh-TW") return zh;
  return en;
}
function esc(s: unknown): string {
  return String(s ?? "")
    .replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;").replaceAll("'", "&#39;");
}
function showToast(text: string, isError = false): void {
  toast = { text, isError };
  if (toastTimer) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => { toast = null; render(); }, 4200);
  render();
}
async function runAction<T>(fn: () => Promise<T>, successMsg?: string): Promise<T | null> {
  try {
    const r = await fn();
    if (successMsg) showToast(successMsg);
    return r;
  } catch (e) {
    showToast(e instanceof Error ? e.message : String(e), true);
    return null;
  }
}
function applyTheme(): void {
  const theme = snapshot?.settings.theme || "system";
  const dark = theme === "dark" || (theme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  if (snapshot) document.documentElement.dataset.platform = snapshot.platform;
}
function siteOf(acc: AccountRecord) {
  return snapshot?.sites.find((s) => s.id === acc.siteId) || snapshot?.sites[0] || null;
}
function activeAccount(): AccountRecord | null {
  return snapshot?.accounts.find((a) => a.id === snapshot?.activeAccountId) || null;
}
function avatarHtml(acc: AccountRecord): string {
  if (acc.avatarUrl) return `<img src="${esc(acc.avatarUrl)}" alt="" />`;
  const site = siteOf(acc);
  const color = site?.color || "#6366f1";
  return `<span style="background:${esc(color)};color:#fff;width:100%;height:100%;display:flex;align-items:center;justify-content:center;font-weight:600">${esc((acc.alias || "?").slice(0, 1).toUpperCase())}</span>`;
}
function formatBytes(n?: number | null): string {
  if (!n) return "0 B";
  const u = ["B", "KB", "MB", "GB"];
  let v = n, i = 0;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return `${v.toFixed(i ? 1 : 0)} ${u[i]}`;
}

async function openModal(next: ModalState): Promise<void> {
  modal = next;
  await api.setModalOpen(Boolean(next)).catch(() => undefined);
  render();
}
async function closeModal(): Promise<void> { await openModal(null); }

function renderTopBar(): string {
  if (!snapshot) return "";
  if (miniMode) {
    const chips = snapshot.accounts.map((acc) => `
      <button class="mini-acc-chip ${acc.id === snapshot?.activeAccountId ? "active" : ""}" data-select-acc="${esc(acc.id)}" data-no-drag="1" title="${esc(acc.alias)} — ${L("clic derecho: ventana dividida", "right-click: split view", "右键分屏")}">
        <span class="mini-acc-av">${avatarHtml(acc)}</span><span>${esc(acc.alias.slice(0, 10))}</span>
      </button>`).join("");
    return `<header class="topbar mini-topbar" data-window-drag="1">
      <div class="topbar-left" style="gap:6px;flex:1;min-width:0"><div class="mini-acc-rail" data-no-drag="1">${chips}</div></div>
      <div class="topbar-right"><button class="top-icon-btn" id="btn-toggle-mini" data-no-drag="1" title="${L("Restaurar ventana", "Restore window", "恢复完整窗口")}">${ICO.layout}</button></div>
    </header>`;
  }
  const sec = snapshot.activeSection;
  const isDark = document.documentElement.dataset.theme === "dark";
  const upd = snapshot.updateState;
  const updateBtn = upd?.hasUpdate && upd.latestVersion
    ? `<button class="update-pill pulse" id="btn-update" data-no-drag="1">${ICO.sparkles} ${L("Actualizar", "Update", "更新")} v${esc(upd.latestVersion)}</button>`
    : `<button class="version-pill" id="btn-update" data-no-drag="1">v${esc(snapshot.appVersion)}</button>`;
  const navBtn = (s: AppSection, icon: string, label: string) =>
    `<button class="nav-pill ${sec === s ? "active" : ""}" data-nav="${s}" data-no-drag="1">${icon}<span>${label}</span>${s === "accounts" && snapshot?.accounts.length ? `<span class="nav-count">${snapshot.accounts.length}</span>` : ""}</button>`;
  const langLabel = resolveLang(languagePref) === "es-ES" ? "ES" : resolveLang(languagePref).startsWith("zh") ? "中文" : "EN";
  return `<header class="topbar" data-window-drag="1">
    <div class="topbar-left">
      ${sec === "accounts" ? `<button class="top-icon-btn ${sidebarCollapsed ? "" : "active"}" id="btn-toggle-sidebar" data-no-drag="1" title="${L("Mostrar / ocultar barra lateral", "Toggle sidebar", "展开 / 收起侧栏")}">${ICO.sidebar}</button>` : ""}
      <div class="brand-pill"><div class="brand-mark">${BRAND_LOGO_SVG}</div><span class="brand-name">SiteSwitcher</span></div>
      ${updateBtn}
    </div>
    <nav class="topbar-nav expanded" data-no-drag="1">
      ${navBtn("accounts", ICO.accounts, L("Cuentas", "Accounts", "账号"))}
      ${navBtn("sync", ICO.sync, L("Respaldo", "Backup", "备份"))}
      ${navBtn("settings", ICO.settings, L("Ajustes", "Settings", "设置"))}
    </nav>
    <div class="topbar-right">
      <button class="top-icon-btn" id="btn-downloads" data-no-drag="1" title="${L("Descargas", "Downloads", "下载")}">${ICO.download}</button>
      <button class="top-icon-btn top-lang-btn" id="btn-lang" data-no-drag="1" title="${L("Cambiar idioma", "Change language", "切换语言")}">${langLabel}</button>
      <button class="top-icon-btn" id="btn-theme" data-no-drag="1" title="${L("Tema claro / oscuro", "Light / dark theme", "切换深浅色主题")}">${isDark ? ICO.sun : ICO.moon}</button>
      <div class="top-divider"></div>
      <button class="btn sm primary" id="btn-add-account" data-no-drag="1">${ICO.plus} ${L("Añadir cuenta", "Add account", "添加账号")}</button>
    </div>
  </header>`;
}

function renderAccountCard(acc: AccountRecord, idx: number): string {
  const site = siteOf(acc);
  const active = acc.id === snapshot?.activeAccountId;
  const warm = snapshot?.warmAccountIds.includes(acc.id);
  const tags = (acc.tags || []).map((t) => `<span class="acc-tag-pill" title="${esc(t)}">${esc(t)}</span>`).join("");
  return `<div class="acc-card ${active ? "active" : ""}" data-acc-card="${esc(acc.id)}" draggable="true" title="${esc(acc.alias)} — ${L("clic derecho: ventana dividida", "right-click: split view", "右键分屏")}">
    <div class="acc-head">
      <div class="acc-avatar-wrap"><div class="acc-avatar">${avatarHtml(acc)}</div>${warm ? `<span class="acc-status-ring"></span>` : ""}</div>
      <div class="acc-main">
        <div class="acc-name-row"><span class="acc-name">${esc(acc.alias)}</span>${acc.pinned ? `<span class="acc-pin-badge">${ICO.pin}</span>` : ""}<span class="kbd">${idx + 1}</span></div>
        <div class="acc-sub">${site ? `<span style="color:${esc(site.color)}">●</span> ${esc(site.name)}` : ""}${acc.email ? ` · ${esc(acc.email)}` : ""}</div>
        ${tags ? `<div class="acc-tag-row">${tags}</div>` : ""}
      </div>
    </div>
    <div class="acc-ops">
      <button class="icon-op" data-acc-op="edit" data-id="${esc(acc.id)}" title="${L("Editar", "Edit", "编辑")}">${ICO.edit}</button>
      <button class="icon-op" data-acc-op="pin" data-id="${esc(acc.id)}" title="${acc.pinned ? L("Desfijar", "Unpin", "取消置顶") : L("Fijar", "Pin", "置顶")}">${ICO.pin}</button>
      <button class="icon-op" data-acc-op="cookies" data-id="${esc(acc.id)}" title="${L("Copiar cookies", "Copy cookies", "复制 Cookie")}">${ICO.cookie}</button>
      <button class="icon-op" data-acc-op="clear" data-id="${esc(acc.id)}" title="${L("Limpiar sesión", "Clear session", "清理会话")}">${ICO.logout}</button>
      <button class="icon-op" data-acc-op="delete" data-id="${esc(acc.id)}" title="${L("Eliminar", "Delete", "删除")}">${ICO.trash}</button>
    </div>
  </div>`;
}

function renderSidebar(): string {
  if (!snapshot || snapshot.activeSection !== "accounts" || sidebarCollapsed) return "";
  const q = accountSearch.trim().toLowerCase();
  const allTags = [...new Set(snapshot.accounts.flatMap((a) => a.tags || []))];
  const accounts = snapshot.accounts.filter((a) => {
    if (selectedTag && !(a.tags || []).includes(selectedTag)) return false;
    if (!q) return true;
    const site = siteOf(a);
    return [a.alias, a.email || "", a.note || "", site?.name || ""].join(" ").toLowerCase().includes(q);
  });
  const siteRows = snapshot.sites.map((s) => {
    const count = (snapshot?.accounts || []).filter((a) => a.siteId === s.id).length;
    return `<button class="site-menu-row" data-edit-site="${esc(s.id)}" title="${esc(s.homeUrl)}"><span style="color:${esc(s.color)}">●</span><span class="site-menu-name">${esc(s.name)}</span><span class="hint-text">${count || ""}</span></button>`;
  }).join("");
  const w = sidebarCompact ? 68 : sidebarWidth;
  const iconOnly = w <= 96;
  return `<aside class="sidebar accounts-sidebar ${iconOnly ? "compact icon-only" : ""}" style="width:${w}px;min-width:${w}px">
    <div class="sidebar-head">
      <div class="sites-bar">
        <button class="btn sm" id="btn-sites-menu" title="${L("Sitios", "Sites", "站点")}">${ICO.globe}<span class="btn-label"> ${L("Sitios", "Sites", "站点")} (${snapshot.sites.length}) ▾</span></button>
        <button class="btn sm" id="btn-add-site" title="${L("Añadir sitio", "Add site", "添加站点")}">${ICO.plus}</button>
        <span style="flex:1"></span>
      </div>
      ${sitesMenuOpen ? `<div class="sites-menu">${siteRows}</div>` : ""}
      <div class="group-search-box" style="margin-top:8px">${ICO.search}
        <input class="group-search-input" id="acc-search" placeholder="${L("Buscar cuenta / correo / sitio…", "Search account / email / site…", "筛选账号 / 邮箱…")}" value="${esc(accountSearch)}" />
      </div>
    </div>
    <div class="sidebar-body">
      ${accounts.length ? accounts.map((a, i) => renderAccountCard(a, i)).join("") :
        `<div class="hint-text" style="padding:16px">${snapshot.accounts.length ? L("Sin resultados.", "No results.", "无结果。") : L("Aún no hay cuentas. Añade la primera con el botón de arriba.", "No accounts yet. Add the first one above.", "暂无账号。")}</div>`}
    </div>
    <div class="sidebar-foot">
      <button class="btn sm" id="btn-warmup" title="${L("Precargar cuentas", "Warm up accounts", "预热账号")}">${ICO.zap}<span class="btn-label"> ${L("Precargar", "Warm up", "预热")}</span></button>
      <button class="btn sm" id="btn-free-mem" title="${L("Liberar memoria", "Free memory", "释放内存")}">${ICO.trash}<span class="btn-label"> ${L("Liberar memoria", "Free memory", "释放内存")}</span></button>
    </div>
    <div class="sidebar-resize" id="sidebar-resize" title="${L("Arrastra para cambiar el ancho", "Drag to resize", "拖动调整宽度")}"></div>
  </aside>`;
}

function renderAccountsStage(): string {
  if (!snapshot) return "";
  const acc = activeAccount();
  const site = acc ? siteOf(acc) : null;
  const toolbar = acc ? `<div class="stage-toolbar" style="display:flex;gap:6px;align-items:center;padding:6px 10px;flex-wrap:wrap">
      <button class="btn sm" id="btn-nav-back" title="${L("Atrás", "Back", "后退")}">${ICO.arrowLeft}</button>
      <button class="btn sm" id="btn-nav-forward" title="${L("Adelante", "Forward", "前进")}">${ICO.arrowRight}</button>
      <button class="btn sm" id="btn-nav-home" title="${L("Inicio del sitio", "Site home", "站点首页")}">${ICO.home}</button>
      <button class="btn sm" id="btn-reload" title="${L("Recargar", "Reload", "刷新")}">${ICO.refresh}</button>
      <button class="btn sm" id="btn-copy-url" title="${L("Copiar URL actual", "Copy current URL", "复制当前链接")}">${ICO.link}</button>
      <span class="hint-text">${site ? `<span style="color:${esc(site.color)}">●</span> ${esc(site.name)} · ` : ""}${esc(acc.alias)}${acc.proxyUrl ? ` · ${L("proxy propio", "custom proxy", "独立代理")}` : ""}</span>
      <span style="flex:1"></span>
      ${snapshot.accounts.length > 1 ? `<button class="btn sm ${splitSecondaryId ? "primary" : ""}" id="btn-split">${ICO.columns} ${L("Pantalla dividida", "Split view", "分屏")}</button>` : ""}
      <button class="btn sm" id="btn-mini">${ICO.miniWin} ${L("Mini", "Mini", "迷你窗")}</button>
      <button class="btn sm" id="btn-zoom-out">−</button>
      <button class="btn sm" id="btn-zoom-in">+</button>
    </div>` : "";
  const empty = !acc ? `<div class="home-canvas"><div class="home-card">
      <div class="home-logo">${BRAND_LOGO_SVG}</div>
      <div class="home-kicker">SiteSwitcher</div>
      <h2>${L("Gestiona varias cuentas de cualquier sitio", "Manage multiple accounts for any site", "管理任意站点的多账号")}</h2>
      <p class="home-desc">${L("Cada cuenta vive en su propio contenedor aislado: cookies, sesión y almacenamiento separados. Elige un sitio, crea cuentas y cambia entre ellas al instante, sin cerrar ninguna.", "Each account lives in its own isolated container: separate cookies, session and storage. Pick a site, create accounts and switch instantly without closing any.", "每个账号都有独立容器。")}</p>
      <div class="home-actions">
        <button class="btn primary" id="btn-add-account-empty">${ICO.plus} ${L("Añadir cuenta", "Add account", "添加账号")}</button>
        <button class="btn" id="btn-add-site-empty">${ICO.plus} ${L("Añadir sitio", "Add site", "添加站点")}</button>
      </div>
      <div class="home-sites">${snapshot.sites.map((st) => `<span class="home-site-chip"><span style="color:${esc(st.color)}">●</span> ${esc(st.name)}</span>`).join("")}</div>
      <p class="home-note">${L("Nota: algunos sitios bloquean el inicio de sesión en webviews (p. ej. OAuth de Google) o exigen passkeys/DRM; en esos casos importa las cookies de tu navegador.", "Note: some sites block sign-in inside webviews (e.g. Google OAuth) or require passkeys/DRM; import cookies from your browser then.", "注意：部分站点会拦截 webview 登录。")}</p>
    </div></div>` : "";
  return `<main class="stage">${toolbar}${empty}</main>`;
}

function field(label: string, inner: string, hint = ""): string {
  return `<label class="field"><span>${label}</span>${inner}${hint ? `<small class="hint-text">${hint}</small>` : ""}</label>`;
}

function renderSyncStage(): string {
  if (!snapshot) return "";
  const dav = snapshot.settings.webdav;
  const gh = snapshot.settings.github || { token: "", repo: "site-switcher-backups", filename: "site-switcher-backup.sitebackup" };
  return `<main class="stage"><div class="stage-body" style="overflow:auto;padding:20px;max-width:760px;margin:0 auto;width:100%">
    <h2>${L("Respaldo y migración", "Backup & migrate", "备份与迁移")}</h2>
    <section class="panel-card">
      <div class="panel-card-title">${L("Respaldo cifrado local", "Local encrypted backup", "本地加密备份")}</div>
      <p class="panel-card-desc">${L("Exporta sitios, cuentas y cookies en un archivo cifrado con tu contraseña. Impórtalo en otro equipo para migrar todo.", "Export sites, accounts and cookies to a password-encrypted file. Import it on another machine to migrate everything.", "导出加密备份文件。")}</p>
      ${field(L("Contraseña del respaldo", "Backup password", "备份密码"), `<input class="input" id="sync-pass" type="password" autocomplete="new-password" />`)}
      <div class="card-actions">
        <button class="btn primary" id="btn-export-backup">${ICO.download} ${L("Exportar respaldo", "Export backup", "导出备份")}</button>
        <button class="btn" id="btn-import-backup">${ICO.upload} ${L("Importar respaldo", "Import backup", "导入备份")}</button>
        <button class="btn" id="btn-import-legacy">${L("Importar exportación antigua (Chrome)", "Import legacy Chrome export", "导入旧版导出")}</button>
      </div>
    </section>
    <section class="panel-card">
      <div class="panel-card-title">GitHub</div>
      <p class="panel-card-desc">${L("Guarda el respaldo cifrado en un repo privado de GitHub. Cada subida es un commit con la fecha del respaldo, así el historial de commits es tu historial de respaldos. Si el repo no existe, se crea privado automáticamente.", "Store the encrypted backup in a private GitHub repo. Each upload is a commit dated with the backup, so commit history is your backup history. If the repo does not exist it is created private automatically.", "将加密备份存入 GitHub 私有仓库。")}</p>
      <div class="card-actions" role="tablist">
        <button class="btn sm ${ghMethod === "app" ? "primary" : ""}" id="gh-method-app">${L("Conectar con GitHub", "Connect with GitHub", "连接 GitHub")}</button>
        <button class="btn sm ${ghMethod === "token" ? "primary" : ""}" id="gh-method-token">${L("Usar un token", "Use a token", "使用令牌")}</button>
      </div>
      ${ghMethod === "app" ? `
      ${gh.token && gh.appSlug ? `<p class="hint-text">${L(`Conectado con GitHub${gh.login ? ` como ${esc(gh.login)}` : ""} (app ${esc(gh.appName || gh.appSlug)}).`, `Connected to GitHub${gh.login ? ` as ${esc(gh.login)}` : ""}.`, "已连接 GitHub。")}</p>` : `<p class="hint-text">${L("Un clic y GitHub hace el resto: se crea tu GitHub App, la instalas en tu cuenta y autorizas. Sin rellenar formularios ni pegar claves.", "One click and GitHub does the rest: your GitHub App is created, you install it and authorize. No forms, no keys to paste.", "")}</p>`}
      <div class="card-actions">
        <button class="btn primary" id="btn-gh-connect">${gh.token && gh.appSlug ? L("Volver a conectar", "Reconnect", "") : L("Conectar con GitHub", "Connect with GitHub", "连接 GitHub")}</button>
      </div>
      <input type="hidden" id="gh-token" value="${esc(gh.token)}" />` : `
      ${field(L("Token de GitHub (fine-grained, permiso Contents en el repo)", "GitHub token (fine-grained, Contents permission)", "GitHub 令牌"), `<input class="input" id="gh-token" type="password" value="${esc(gh.token)}" placeholder="github_pat_…" />`, L("Créalo en github.com → Settings → Developer settings → Fine-grained tokens. El archivo subido va cifrado con tu contraseña de respaldo.", "Create it at github.com → Settings → Developer settings → Fine-grained tokens. The uploaded file is encrypted with your backup password.", ""))}`}
      ${field(L("Repo (usuario/nombre, o solo nombre)", "Repo (owner/name, or just name)", "仓库"), `<input class="input" id="gh-repo" value="${esc(gh.repo)}" placeholder="site-switcher-backups" />`)}
      ${field(L("Nombre de archivo", "File name", "文件名"), `<input class="input" id="gh-file" value="${esc(gh.filename)}" />`)}
      <div class="card-actions">
        <button class="btn" id="btn-gh-test">${L("Probar token", "Test token", "测试令牌")}</button>
        <button class="btn primary" id="btn-gh-push">${ICO.upload} ${L("Subir respaldo a GitHub", "Upload backup to GitHub", "上传到 GitHub")}</button>
        <button class="btn" id="btn-gh-pull">${ICO.download} ${L("Bajar y fusionar", "Download & merge", "下载合并")}</button>
      </div>
      <p class="hint-text">${L("Usa la misma contraseña de respaldo de arriba para cifrar el archivo.", "The backup password above encrypts the file.", "")}</p>
    </section>
    <section class="panel-card">
      <div class="panel-card-title">WebDAV</div>
      <p class="panel-card-desc">${L("Sube y baja el mismo respaldo cifrado desde tu servidor WebDAV.", "Upload and download the same encrypted backup from your WebDAV server.", "通过 WebDAV 同步加密备份。")}</p>
      ${field("URL", `<input class="input" id="dav-url" value="${esc(dav.url)}" placeholder="https://dav.example.com/remote.php/dav/files/user/" />`)}
      ${field(L("Usuario", "Username", "用户名"), `<input class="input" id="dav-user" value="${esc(dav.username)}" />`)}
      ${field(L("Contraseña WebDAV", "WebDAV password", "WebDAV 密码"), `<input class="input" id="dav-pass" type="password" value="${esc(dav.password)}" />`)}
      ${field(L("Nombre de archivo", "File name", "文件名"), `<input class="input" id="dav-file" value="${esc(dav.filename)}" />`)}
      <div class="card-actions">
        <button class="btn" id="btn-dav-test">${L("Probar conexión", "Test connection", "测试连接")}</button>
        <button class="btn primary" id="btn-dav-push">${ICO.upload} ${L("Subir respaldo", "Upload backup", "上传备份")}</button>
        <button class="btn" id="btn-dav-pull">${ICO.download} ${L("Bajar y fusionar", "Download & merge", "下载合并")}</button>
      </div>
      <p class="hint-text">${L("Usa la misma contraseña de respaldo de arriba para cifrar el archivo en WebDAV.", "The backup password above encrypts the WebDAV file.", "使用上方备份密码加密。")}</p>
    </section>
  </div></main>`;
}

function renderSettingsStage(): string {
  if (!snapshot) return "";
  const st = snapshot.settings;
  const lang = resolveLang(languagePref);
  const upd = snapshot.updateState;
  const sel = (id: string, value: string, options: Array<[string, string]>) =>
    `<select class="select input" id="${id}">${options.map(([v, l]) => `<option value="${v}" ${v === value ? "selected" : ""}>${l}</option>`).join("")}</select>`;
  const check = (id: string, value: boolean, label: string, hint = "") =>
    `<label class="field" style="flex-direction:row;align-items:center;gap:8px"><input type="checkbox" id="${id}" ${value ? "checked" : ""} /><span>${label}</span>${hint ? `<small class="hint-text">${hint}</small>` : ""}</label>`;
  return `<main class="stage"><div class="stage-body" style="overflow:auto;padding:20px;max-width:760px;margin:0 auto;width:100%">
    <h2>${L("Ajustes", "Settings", "设置")}</h2>
    <section class="panel-card">
      <div class="panel-card-title">${L("Idioma y apariencia", "Language & appearance", "语言与外观")}</div>
      ${field(L("Idioma de la interfaz", "Interface language", "界面语言"),
        sel("set-lang", languagePref, [["auto", L("Automático (sistema)", "Auto (system)", "跟随系统")], ["es-ES", "Español"], ["en-US", "English"], ["zh-CN", "简体中文"], ["zh-TW", "繁體中文"], ["ko-KR", "한국어"], ["ru-RU", "Русский"], ["vi-VN", "Tiếng Việt"], ["id-ID", "Bahasa Indonesia"]]),
        L(`Idioma actual: ${lang}`, `Current language: ${lang}`, `当前语言：${lang}`))}
      ${field(L("Tema", "Theme", "主题"), sel("set-theme", st.theme, [["system", L("Sistema", "System", "跟随系统")], ["light", L("Claro", "Light", "浅色")], ["dark", L("Oscuro", "Dark", "深色")]]))}
      ${check("set-tray", st.minimizeToTray, L("Minimizar a la bandeja al cerrar", "Minimize to tray on close", "关闭时最小化到托盘"))}
    </section>
    <section class="panel-card">
      <div class="panel-card-title">${L("Cuentas y red", "Accounts & network", "账号与网络")}</div>
      ${field(L("Cuentas precargadas por misma red/proxy", "Warm accounts per network/proxy", "同网络预热账号数"),
        sel("set-warm", String(st.sameProxyWarmLimit ?? 8), [["1", L("Solo la activa (más seguro)", "Active only (safest)", "仅当前")], ["2", "2"], ["4", "4"], ["6", "6"], ["8", L("8 (varios sitios abiertos)", "8 (several sites open)", "8")]]))}
      ${check("set-pause-bg", Boolean(st.pauseBackgroundConnections), L("Pausar conexiones en segundo plano", "Pause background connections", "暂停后台连接"))}
      ${check("set-notifications", Boolean(st.desktopNotifications), L("Notificaciones de escritorio", "Desktop notifications", "桌面通知"))}
      ${check("set-autowarm", Boolean(st.autoWarmupOnStart), L("Precargar cuentas al iniciar", "Warm up accounts on start", "启动时预热"))}
      ${field(L("Carpeta de descargas", "Download folder", "下载目录"),
        `<div style="display:flex;gap:8px"><input class="input" id="set-dl-dir" value="${esc(st.downloadDir || "")}" placeholder="${L("Predeterminada del sistema", "System default", "系统默认")}" /><button class="btn" id="btn-pick-dl-dir">${L("Elegir…", "Choose…", "选择…")}</button></div>`)}
    </section>
    <section class="panel-card">
      <div class="panel-card-title">${L("Seguridad", "Security", "安全")}</div>
      <p class="panel-card-desc">${L("PIN de privacidad para bloquear la app al alejarte.", "Privacy PIN to lock the app when you step away.", "隐私 PIN 锁。")}</p>
      <div class="card-actions">
        <button class="btn" id="btn-pin-setup">${privacyPin ? L("Cambiar PIN", "Change PIN", "修改 PIN") : L("Establecer PIN", "Set PIN", "设置 PIN")}</button>
        ${privacyPin ? `<button class="btn" id="btn-pin-clear">${L("Quitar PIN", "Remove PIN", "关闭锁屏")}</button><button class="btn" id="btn-lock-now">${ICO.lock} ${L("Bloquear ahora", "Lock now", "立即锁屏")}</button>` : ""}
      </div>
    </section>
    <section class="panel-card">
      <div class="panel-card-title">${L("Actualizaciones y datos", "Updates & data", "更新与数据")}</div>
      <p class="panel-card-desc">${L("Versión", "Version", "版本")} v${esc(snapshot.appVersion)}${upd?.latestVersion ? ` · ${L("última", "latest", "最新")} v${esc(upd.latestVersion)}` : ""}${upd?.message ? ` · ${esc(upd.message)}` : ""}</p>
      ${check("set-auto-update", Boolean(st.autoCheckUpdates), L("Buscar actualizaciones al iniciar", "Check for updates on start", "启动时检查更新"))}
      <div class="card-actions">
        <button class="btn" id="btn-check-update">${ICO.refresh} ${L("Buscar actualizaciones", "Check for updates", "检查更新")}</button>
        ${upd?.hasUpdate ? `<button class="btn primary" id="btn-install-update">${L("Instalar actualización", "Install update", "立即更新")}</button>` : ""}
        <button class="btn" id="btn-open-data">${ICO.folder} ${L("Abrir carpeta de datos", "Open data folder", "打开数据目录")}</button>
      </div>
      <p class="hint-text mono">${esc(snapshot.userDataDir)}</p>
    </section>
  </div></main>`;
}

function modalShell(title: string, body: string, foot: string): string {
  return `<div class="modal-backdrop" id="modal-backdrop"><div class="modal-box" role="dialog" aria-label="${esc(title)}">
    <div class="modal-head"><strong>${esc(title)}</strong><button class="icon-op" id="btn-modal-close">${ICO.close}</button></div>
    <div class="modal-body">${body}</div>
    <div class="modal-foot">${foot}</div>
  </div></div>`;
}

function renderModal(): string {
  if (!modal || !snapshot) return "";
  if (modal.kind === "account") {
    const m = modal;
    const siteOptions = snapshot.sites.map((s) => `<option value="${esc(s.id)}" ${s.id === m.siteId ? "selected" : ""}>${esc(s.name)} — ${esc(s.homeUrl)}</option>`).join("");
    const tzOptions = COMMON_TIMEZONE_PRESETS.filter((t) => t.value).map((t) => `<option value="${esc(t.value)}"></option>`).join("");
    const proxyOptions = LOCAL_PROXY_PRESETS.map((p) => `<option value="${esc(p.url)}"></option>`).join("");
    return modalShell(m.editingId ? L("Editar cuenta", "Edit account", "编辑账号") : L("Añadir cuenta", "Add account", "添加账号"), `
      ${field(L("Sitio", "Site", "站点"), `<select class="select input" id="m-acc-site">${siteOptions}</select>`)}
      ${field(L("Nombre / alias", "Name / alias", "名称"), `<input class="input" id="m-acc-alias" value="${esc(m.alias)}" placeholder="${L("p. ej. Cuenta principal", "e.g. Main account", "例如：主账号")}" />`)}
      ${field(L("Correo (opcional)", "Email (optional)", "邮箱（可选）"), `<input class="input" id="m-acc-email" value="${esc(m.email)}" />`)}
      ${field(L("Etiquetas (separadas por comas)", "Tags (comma separated)", "标签"), `<input class="input" id="m-acc-tags" value="${esc(m.tags)}" />`)}
      ${field(L("Nota", "Note", "备注"), `<input class="input" id="m-acc-note" value="${esc(m.note)}" />`)}
      ${field("Proxy (http://, https://, socks5://)", `<input class="input" id="m-acc-proxy" list="proxy-presets" value="${esc(m.proxyUrl)}" placeholder="socks5://127.0.0.1:1080" /><datalist id="proxy-presets">${proxyOptions}</datalist>`,
        L("Vacío = conexión directa. Cada cuenta puede salir por un proxy distinto.", "Empty = direct connection. Each account can use a different proxy.", "留空为直连。"))}
      <div class="card-actions"><button class="btn sm" id="btn-test-proxy">${L("Probar proxy", "Test proxy", "测试代理")}</button><span class="hint-text" id="proxy-test-msg">${esc(m.proxyTestMsg)}</span></div>
      ${field(L("Zona horaria (opcional)", "Timezone (optional)", "时区（可选）"), `<input class="input" id="m-acc-tz" list="tz-presets" value="${esc(m.timezone)}" placeholder="America/Mexico_City" /><datalist id="tz-presets">${tzOptions}</datalist>`)}
      ${field(L("Importar cookies (opcional)", "Import cookies (optional)", "导入 Cookie（可选）"),
        `<textarea class="input" id="m-acc-cookies" rows="4" placeholder="Netscape / JSON / Cookie: a=b; c=d">${esc(m.cookieText)}</textarea>`,
        L("Útil si el sitio bloquea el login en la app: exporta las cookies de tu navegador y pégalas aquí.", "Useful if the site blocks sign-in in the app: export cookies from your browser and paste them here.", "站点拦截登录时可用。"))}
    `, `<button class="btn" id="btn-modal-cancel">${L("Cancelar", "Cancel", "取消")}</button>
        <button class="btn primary" id="btn-acc-save">${L("Guardar", "Save", "保存")}</button>`);
  }
  if (modal.kind === "site") {
    const m = modal;
    return modalShell(m.editingId ? L("Editar sitio", "Edit site", "编辑站点") : L("Añadir sitio", "Add site", "添加站点"), `
      ${field(L("Nombre", "Name", "名称"), `<input class="input" id="m-site-name" value="${esc(m.name)}" placeholder="GitHub" />`)}
      ${field(L("URL de inicio", "Home URL", "首页 URL"), `<input class="input" id="m-site-url" value="${esc(m.homeUrl)}" placeholder="https://example.com/" />`)}
      ${field(L("Dominios permitidos para login/popups (uno por línea)", "Allowed hosts for login/popups (one per line)", "允许的域名"),
        `<textarea class="input" id="m-site-hosts" rows="4" placeholder="*.example.com&#10;auth.example.com">${esc(m.allowedHosts)}</textarea>`,
        L("Vacío = se permiten los popups de inicio de sesión habituales (OAuth/SSO).", "Empty = usual sign-in popups (OAuth/SSO) are allowed.", "留空则允许常规登录弹窗。"))}
      ${field(L("Color", "Color", "颜色"), `<input class="input" id="m-site-color" type="color" value="${esc(m.color || "#6366f1")}" />`)}
      ${field("User-Agent (opcional)", `<input class="input" id="m-site-ua" value="${esc(m.userAgent)}" placeholder="${L("Vacío = predeterminado", "Empty = default", "留空为默认")}" />`)}
    `, `${m.editingId ? `<button class="btn danger" id="btn-site-delete">${ICO.trash} ${L("Eliminar sitio", "Delete site", "删除站点")}</button>` : ""}
        <button class="btn" id="btn-modal-cancel">${L("Cancelar", "Cancel", "取消")}</button>
        <button class="btn primary" id="btn-site-save">${L("Guardar", "Save", "保存")}</button>`);
  }
  if (modal.kind === "downloads") {
    const items = snapshot.downloads || [];
    return modalShell(L("Descargas", "Downloads", "下载"),
      items.length ? `<div class="dl-modal-list">${items.map((d) => `
        <div class="dl-modal-item"><div class="dl-modal-item-info">
          <div class="dl-modal-item-name">${esc(d.filename)}</div>
          <div class="dl-modal-item-meta">${esc(d.status)} · ${formatBytes(d.receivedBytes)}${d.totalBytes ? ` / ${formatBytes(d.totalBytes)}` : ""}${d.error ? ` · ${esc(d.error)}` : ""}</div>
        </div><div class="dl-modal-item-ops">
          ${d.status === "downloading" ? `<button class="btn sm" data-dl-cancel="${esc(d.id)}">${L("Cancelar", "Cancel", "取消")}</button>` : ""}
          ${d.path ? `<button class="btn sm primary" data-dl-open="${esc(d.path)}">${L("Abrir", "Open", "打开")}</button><button class="btn sm" data-dl-reveal="${esc(d.path)}">${L("Mostrar", "Reveal", "显示")}</button>` : ""}
        </div></div>`).join("")}</div>`
      : `<p class="hint-text">${L("Todavía no hay descargas.", "No downloads yet.", "暂无下载。")}</p>`,
      `<button class="btn" id="btn-dl-clear">${L("Limpiar terminadas", "Clear finished", "清理已完成")}</button>
       <button class="btn primary" id="btn-modal-cancel">${L("Cerrar", "Close", "关闭")}</button>`);
  }
  if (modal.kind === "pin_setup") {
    const m = modal;
    return modalShell(L("PIN de privacidad", "Privacy PIN", "隐私 PIN"), `
      ${field(L("PIN (4–8 dígitos)", "PIN (4–8 digits)", "PIN（4–8 位）"), `<input class="input" id="m-pin1" type="password" inputmode="numeric" value="${esc(m.pin1)}" />`)}
      ${field(L("Repite el PIN", "Repeat PIN", "再次输入"), `<input class="input" id="m-pin2" type="password" inputmode="numeric" value="${esc(m.pin2)}" />`)}
      ${m.error ? `<p class="hint-text" style="color:#dc2626">${esc(m.error)}</p>` : ""}
    `, `<button class="btn" id="btn-modal-cancel">${L("Cancelar", "Cancel", "取消")}</button>
        <button class="btn primary" id="btn-pin-save">${L("Guardar", "Save", "保存")}</button>`);
  }
  if (modal.kind === "confirm") {
    const m = modal;
    return modalShell(m.title, `<p>${esc(m.message)}</p>`,
      `<button class="btn" id="btn-modal-cancel">${L("Cancelar", "Cancel", "取消")}</button>
       <button class="btn danger" id="btn-confirm-yes">${esc(m.confirmLabel)}</button>`);
  }
  // update
  const upd = snapshot.updateState;
  return modalShell(L("Actualizaciones", "Updates", "更新"), `
    <p>${L("Versión instalada", "Installed version", "当前版本")}: <strong>v${esc(snapshot.appVersion)}</strong></p>
    ${upd?.latestVersion ? `<p>${L("Última versión", "Latest version", "最新版本")}: <strong>v${esc(upd.latestVersion)}</strong></p>` : ""}
    ${upd?.message ? `<p class="hint-text">${esc(upd.message)}</p>` : ""}
    ${upd?.releaseNotes ? `<pre class="hint-text" style="white-space:pre-wrap;max-height:240px;overflow:auto">${esc(upd.releaseNotes.slice(0, 4000))}</pre>` : ""}
  `, `<button class="btn" id="btn-check-update-modal">${ICO.refresh} ${L("Buscar", "Check", "检查")}</button>
      ${upd?.hasUpdate ? `<button class="btn primary" id="btn-install-update-modal">${L("Instalar", "Install", "安装")}</button>` : ""}
      <button class="btn" id="btn-modal-cancel">${L("Cerrar", "Close", "关闭")}</button>`);
}

function renderLockScreen(): string {
  return `<div class="lock-overlay"><div class="lock-card">
    <div class="lock-icon">${ICO.lock}</div>
    <h2>SiteSwitcher</h2>
    <p class="hint-text">${L("Introduce tu PIN para continuar", "Enter your PIN to continue", "输入 PIN 继续")}</p>
    <input class="input" id="lock-pin" type="password" inputmode="numeric" placeholder="PIN" />
    ${lockError ? `<p class="hint-text" style="color:#dc2626">${esc(lockError)}</p>` : ""}
    <button class="btn primary" id="btn-unlock">${L("Desbloquear", "Unlock", "解锁")}</button>
  </div></div>`;
}

function checkFinishedDownloads(): void {
  if (!snapshot) return;
  if (!downloadsSeeded) {
    downloadsSeeded = true;
    for (const d of snapshot.downloads || []) seenFinishedDownloads.add(d.id);
    return;
  }
  for (const d of snapshot.downloads || []) {
    if (d.status === "done" && d.path && !seenFinishedDownloads.has(d.id)) {
      seenFinishedDownloads.add(d.id);
      downloadToast = { id: d.id, filename: d.filename, path: d.path };
      if (downloadToastTimer) window.clearTimeout(downloadToastTimer);
      downloadToastTimer = window.setTimeout(() => { downloadToast = null; render(); }, 15000);
    }
  }
}

function render(): void {
  applyTheme();
  checkFinishedDownloads();
  const root = document.getElementById("app");
  if (!root || !snapshot) return;
  document.documentElement.lang = resolveLang(languagePref);
  if (appLocked && privacyPin) {
    root.innerHTML = renderLockScreen();
    const inp = document.getElementById("lock-pin") as HTMLInputElement | null;
    const unlock = () => {
      if ((inp?.value || "").trim() === privacyPin) { appLocked = false; lockError = ""; void api.setModalOpen(Boolean(modal)); render(); }
      else { lockError = L("PIN incorrecto", "Incorrect PIN", "PIN 不正确"); render(); }
    };
    document.getElementById("btn-unlock")?.addEventListener("click", unlock);
    inp?.addEventListener("keydown", (e) => { if (e.key === "Enter") unlock(); });
    inp?.focus();
    lastHtml = "";
    return;
  }
  const sec = snapshot.activeSection;
  const stage = miniMode ? `<main class="stage"></main>`
    : sec === "sync" ? renderSyncStage()
    : sec === "settings" ? renderSettingsStage()
    : renderAccountsStage();
  const notice = toast ? `<div class="notice-bar" style="${toast.isError ? "border-color:#dc2626" : ""}"><span class="notice-bar-text">${esc(toast.text)}</span></div>`
    : snapshot.notice ? `<div class="notice-bar"><span class="notice-bar-text">${esc(snapshot.notice)}</span></div>` : "";
  const dlWidget = downloadToast ? `<div class="download-widget">
      <div class="download-widget-info"><strong>${L("Descarga terminada", "Download finished", "下载完成")}</strong><span>${esc(downloadToast.filename)}</span></div>
      <button class="btn sm primary" id="btn-dl-widget-open">${L("Abrir", "Open", "打开")}</button>
      <button class="btn sm" id="btn-dl-widget-close">${ICO.close}</button>
    </div>` : "";
  const html = `<div class="app-frame">${renderTopBar()}${notice}
    <div class="workspace">${miniMode ? "" : renderSidebar()}${stage}</div></div>${dlWidget}${renderModal()}`;
  if (html === lastHtml) return;
  const active = document.activeElement as HTMLInputElement | null;
  const focusId = active && (active.tagName === "INPUT" || active.tagName === "TEXTAREA") ? active.id : "";
  const selStart = focusId && active ? active.selectionStart : null;
  const sidebarScroll = document.querySelector(".sidebar-body")?.scrollTop ?? 0;
  lastHtml = html;
  root.innerHTML = html;
  bindEvents();
  const sb = document.querySelector(".sidebar-body");
  if (sb && sidebarScroll) sb.scrollTop = sidebarScroll;
  if (focusId) {
    const el = document.getElementById(focusId) as HTMLInputElement | null;
    if (el) { el.focus({ preventScroll: true }); if (selStart !== null) try { el.setSelectionRange(selStart, selStart); } catch { /* ignore */ } }
  }
  requestAnimationFrame(() => { void reportLayout(); });
}

async function reportLayout(): Promise<void> {
  const sidebar = document.querySelector(".accounts-sidebar") as HTMLElement | null;
  const topbar = document.querySelector(".topbar") as HTMLElement | null;
  const toolbar = document.querySelector(".stage-toolbar") as HTMLElement | null;
  await api.reportStageLayout({
    sidebarWidth: sidebar ? sidebar.getBoundingClientRect().width : 0,
    stageTop: toolbar ? toolbar.getBoundingClientRect().bottom : topbar ? topbar.getBoundingClientRect().bottom : null,
    topBarHeight: topbar ? topbar.getBoundingClientRect().height : null,
    viewportWidth: window.innerWidth,
    viewportHeight: window.innerHeight,
  }).catch(() => undefined);
}

function val(id: string): string {
  return (document.getElementById(id) as HTMLInputElement | null)?.value ?? "";
}
function checked(id: string): boolean {
  return Boolean((document.getElementById(id) as HTMLInputElement | null)?.checked);
}
function on(id: string, ev: string, fn: (e: Event) => void): void {
  document.getElementById(id)?.addEventListener(ev, fn);
}

function openAddAccount(): void {
  void openModal({ kind: "account", editingId: null, siteId: snapshot?.sites[0]?.id || "", alias: "", email: "", note: "", tags: "", proxyUrl: "", timezone: "", cookieText: "", proxyTestMsg: "" });
}
function openAddSite(): void {
  void openModal({ kind: "site", editingId: null, name: "", homeUrl: "", allowedHosts: "", color: "#6366f1", userAgent: "" });
}

function bindEvents(): void {
  document.querySelectorAll<HTMLElement>("[data-nav]").forEach((el) => {
    el.addEventListener("click", () => { void runAction(() => api.setSection(el.dataset.nav as AppSection)); });
  });
  document.querySelectorAll<HTMLElement>("[data-select-acc]").forEach((el) => {
    el.addEventListener("click", () => { void runAction(() => api.selectAccount(el.dataset.selectAcc || "")); });
  });
  document.querySelectorAll<HTMLElement>("[data-acc-card]").forEach((el) => {
    el.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("[data-acc-op]")) return;
      void runAction(() => api.selectAccount(el.dataset.accCard || ""));
    });
    el.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const id = el.dataset.accCard || "";
      if (!id || !snapshot) return;
      if (id === snapshot.activeAccountId) {
        showToast(L("Esa ya es la cuenta activa: clic derecho en otra para dividir", "That is the active account: right-click another to split", "已是当前账号"));
        return;
      }
      if (splitSecondaryId === id) {
        splitSecondaryId = null;
        void api.setSplitView(null).catch(() => undefined);
        showToast(L("Ventana dividida cerrada", "Split view closed", "已关闭分屏"));
      } else {
        splitSecondaryId = id;
        void api.setSplitView(id, 0.5).catch(() => undefined);
        const acc = snapshot.accounts.find((a) => a.id === id);
        showToast(L(`Ventana dividida con «${acc?.alias || ""}»`, `Split view with "${acc?.alias || ""}"`, "分屏"));
      }
      lastHtml = ""; render();
    });
    el.addEventListener("dragstart", (e) => { e.dataTransfer?.setData("text/plain", el.dataset.accCard || ""); });
    el.addEventListener("dragover", (e) => e.preventDefault());
    el.addEventListener("drop", (e) => {
      e.preventDefault();
      const dragged = e.dataTransfer?.getData("text/plain");
      const target = el.dataset.accCard;
      if (!dragged || !target || dragged === target || !snapshot) return;
      const ids = snapshot.accounts.map((a) => a.id).filter((id) => id !== dragged);
      ids.splice(ids.indexOf(target), 0, dragged);
      void runAction(() => api.reorderAccounts(ids));
    });
  });
  document.querySelectorAll<HTMLElement>("[data-acc-op]").forEach((el) => {
    el.addEventListener("click", async (e) => {
      e.stopPropagation();
      const id = el.dataset.id || "";
      const acc = snapshot?.accounts.find((a) => a.id === id);
      if (!acc) return;
      const op = el.dataset.accOp;
      if (op === "edit") {
        void openModal({ kind: "account", editingId: id, siteId: acc.siteId || snapshot?.sites[0]?.id || "", alias: acc.alias, email: acc.email || "", note: acc.note || "", tags: (acc.tags || []).join(", "), proxyUrl: acc.proxyUrl || "", timezone: acc.timezone || "", cookieText: "", proxyTestMsg: "" });
      } else if (op === "pin") {
        void runAction(() => api.togglePinAccount(id));
      } else if (op === "cookies") {
        const r = await runAction(() => api.copyAccountCookies(id, "netscape"));
        if (r) { await navigator.clipboard.writeText(r.text).catch(() => undefined); showToast(L(`${r.count} cookies copiadas`, `${r.count} cookies copied`, `已复制 ${r.count} 条 Cookie`)); }
      } else if (op === "clear") {
        void openModal({ kind: "confirm", title: L("Limpiar sesión", "Clear session", "清理会话"), message: L(`¿Limpiar la sesión de «${acc.alias}»? Tendrás que iniciar sesión de nuevo.`, `Clear session for "${acc.alias}"? You will need to sign in again.`, "清理会话？"), confirmLabel: L("Limpiar", "Clear", "清理"), action: "clear_session", targetId: id });
      } else if (op === "delete") {
        void openModal({ kind: "confirm", title: L("Eliminar cuenta", "Delete account", "删除账号"), message: L(`¿Eliminar la cuenta «${acc.alias}» y su contenedor?`, `Delete account "${acc.alias}" and its container?`, "删除账号？"), confirmLabel: L("Eliminar", "Delete", "删除"), action: "delete_account", targetId: id });
      }
    });
  });
  document.querySelectorAll<HTMLElement>("[data-edit-site]").forEach((el) => {
    el.addEventListener("click", () => {
      const site = snapshot?.sites.find((s) => s.id === el.dataset.editSite);
      if (!site) return;
      void openModal({ kind: "site", editingId: site.id, name: site.name, homeUrl: site.homeUrl, allowedHosts: site.allowedHosts.join("\n"), color: site.color, userAgent: site.userAgent || "" });
    });
  });
  document.querySelectorAll<HTMLElement>("[data-tag]").forEach((el) => {
    el.addEventListener("click", () => { selectedTag = el.dataset.tag || ""; lastHtml = ""; render(); });
  });

  on("btn-toggle-sidebar", "click", async () => {
    sidebarCollapsed = !sidebarCollapsed;
    await api.setSidebarCollapsed(sidebarCollapsed).catch(() => undefined);
    lastHtml = ""; render();
  });
  on("btn-sites-menu", "click", () => { sitesMenuOpen = !sitesMenuOpen; lastHtml = ""; render(); });
  const resizeHandle = document.getElementById("sidebar-resize");
  resizeHandle?.addEventListener("mousedown", (e) => {
    e.preventDefault();
    const startX = e.clientX;
    const startW = sidebarCompact ? 68 : sidebarWidth;
    const move = (ev: MouseEvent) => {
      const next = Math.min(520, Math.max(64, startW + ev.clientX - startX));
      sidebarCompact = false;
      sidebarWidth = next;
      const aside = document.querySelector(".accounts-sidebar") as HTMLElement | null;
      if (aside) { aside.style.width = `${next}px`; aside.style.minWidth = `${next}px`; aside.classList.toggle("compact", next <= 96); aside.classList.toggle("icon-only", next <= 96); }
      void reportLayout();
    };
    const up = () => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      try { localStorage.setItem("site_sidebar_w", String(sidebarWidth)); localStorage.setItem("site_sidebar_compact", "0"); } catch { /* ignore */ }
      lastHtml = ""; render();
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  });
  on("btn-dl-widget-open", "click", () => { if (downloadToast) void runAction(() => api.openDownload(downloadToast!.path)); });
  on("btn-dl-widget-close", "click", () => { downloadToast = null; lastHtml = ""; render(); });
  document.querySelectorAll<HTMLElement>("[data-dl-open]").forEach((el) => {
    el.addEventListener("click", () => { void runAction(() => api.openDownload(el.dataset.dlOpen || "")); });
  });
  on("btn-add-account", "click", openAddAccount);
  on("btn-add-account-empty", "click", openAddAccount);
  on("btn-add-site", "click", openAddSite);
  on("btn-add-site-empty", "click", openAddSite);
  on("btn-update", "click", () => { void openModal({ kind: "update" }); });
  on("btn-downloads", "click", () => { void openModal({ kind: "downloads" }); });
  on("btn-lang", "click", () => {
    const order: LanguageMode[] = ["es-ES", "en-US", "zh-CN", "auto"];
    languagePref = order[(order.indexOf(languagePref) + 1) % order.length] || "es-ES";
    saveLanguagePref(languagePref);
    void api.setNativeLanguage(resolveLang(languagePref)).catch(() => undefined);
    lastHtml = ""; render();
  });
  on("btn-theme", "click", () => {
    const cur = snapshot?.settings.theme || "system";
    const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
    void runAction(() => api.updateSettings({ theme: cur === next ? "system" : next }));
  });
  const search = document.getElementById("acc-search") as HTMLInputElement | null;
  search?.addEventListener("input", () => { accountSearch = search.value; lastHtml = ""; render(); });
  on("btn-warmup", "click", async () => {
    const r = await runAction(() => api.warmupAccounts());
    if (r) showToast(L(`${r.warmedCount} cuentas precargadas`, `${r.warmedCount} accounts warmed up`, `已预热 ${r.warmedCount} 个账号`));
  });
  on("btn-free-mem", "click", async () => {
    const r = await runAction(() => api.freeBackgroundMemory());
    if (r) showToast(L(`${r.freed} contenedores liberados`, `${r.freed} containers freed`, `已释放 ${r.freed} 个容器`));
  });

  on("btn-nav-back", "click", () => { void api.navigateActiveSite("back"); });
  on("btn-nav-forward", "click", () => { void api.navigateActiveSite("forward"); });
  on("btn-nav-home", "click", () => { void api.navigateActiveSite("home"); });
  on("btn-reload", "click", () => { void api.reloadActiveSite(); });
  on("btn-copy-url", "click", async () => {
    const r = await runAction(() => api.copyActiveSiteUrl(true));
    if (r?.url) showToast(L("URL copiada", "URL copied", "链接已复制"));
  });
  on("btn-split", "click", async () => {
    if (splitSecondaryId) { splitSecondaryId = null; await api.setSplitView(null).catch(() => undefined); }
    else {
      const other = snapshot?.accounts.find((a) => a.id !== snapshot?.activeAccountId);
      if (other) { splitSecondaryId = other.id; await api.setSplitView(other.id, 0.5).catch(() => undefined); }
    }
    lastHtml = ""; render();
  });
  const toggleMini = async () => {
    miniMode = !miniMode;
    await api.setMiniMode(miniMode).catch(() => undefined);
    lastHtml = ""; render();
  };
  on("btn-mini", "click", () => { void toggleMini(); });
  on("btn-toggle-mini", "click", () => { void toggleMini(); });
  on("btn-zoom-in", "click", () => { void api.setActiveSiteZoom(1); });
  on("btn-zoom-out", "click", () => { void api.setActiveSiteZoom(-1); });

  // Sync
  const davCfg = () => ({ url: val("dav-url").trim(), username: val("dav-user").trim(), password: val("dav-pass"), filename: val("dav-file").trim() || "site-switcher-sync.sitebackup" });
  on("btn-export-backup", "click", async () => {
    const pass = val("sync-pass");
    if (!pass) { showToast(L("Escribe una contraseña de respaldo", "Enter a backup password", "请输入备份密码"), true); return; }
    const r = await runAction(() => api.exportEncryptedBackup(pass));
    if (r?.savedPath) showToast(L(`Respaldo guardado (${r.accountCount} cuentas)`, `Backup saved (${r.accountCount} accounts)`, "备份已保存"));
  });
  on("btn-import-backup", "click", async () => {
    const pass = val("sync-pass");
    if (!pass) { showToast(L("Escribe la contraseña del respaldo", "Enter the backup password", "请输入备份密码"), true); return; }
    const r = await runAction(() => api.importEncryptedBackup(pass));
    if (r?.summary) showToast(L(`Importadas: ${r.summary.addedAccounts} nuevas, ${r.summary.updatedAccounts} actualizadas`, `Imported: ${r.summary.addedAccounts} new, ${r.summary.updatedAccounts} updated`, "导入完成"));
  });
  on("btn-import-legacy", "click", async () => {
    const r = await runAction(() => api.importLegacyChromeExport());
    if (r) showToast(L(`${r.imported} cuentas importadas`, `${r.imported} accounts imported`, `已导入 ${r.imported} 个账号`));
  });
    const ghCfg = () => ({ ...(snapshot?.settings.github || {}), token: val("gh-token"), repo: val("gh-repo") || "site-switcher-backups", filename: val("gh-file") || "site-switcher-backup.sitebackup" });
  on("gh-method-app", "click", () => { ghMethod = "app"; lastHtml = ""; render(); });
  on("gh-method-token", "click", () => { ghMethod = "token"; lastHtml = ""; render(); });
  on("btn-gh-connect", "click", async () => {
    const r = await runAction(() => api.githubConnect());
    if (r) showToast(L("Se abrió GitHub en tu navegador: sigue los pasos ahí y vuelve aquí", "GitHub opened in your browser: follow the steps there and come back", ""));
  });
  on("btn-gh-test", "click", async () => {
    const r = await runAction(() => api.testGitHub(ghCfg()));
    if (r) showToast(L(`Token válido: ${r.login}`, `Valid token: ${r.login}`, `令牌有效：${r.login}`));
  });
  on("btn-gh-push", "click", async () => {
    const r = await runAction(() => api.pushGitHub(ghCfg(), val("sync-pass")));
    if (r) showToast(L(`Respaldo subido a ${r.repo} (${r.commitMessage})`, `Backup uploaded to ${r.repo}`, "已上传"));
  });
  on("btn-gh-pull", "click", async () => {
    const r = await runAction(() => api.pullGitHub(ghCfg(), val("sync-pass")));
    if (r) showToast(L("Respaldo de GitHub fusionado", "GitHub backup merged", "已合并"));
  });
  on("btn-dav-test", "click", async () => {
    const r = await runAction(() => api.testWebDav(davCfg()));
    if (r) showToast(r.message, !r.ok);
  });
  on("btn-dav-push", "click", async () => {
    const pass = val("sync-pass");
    if (!pass) { showToast(L("Escribe una contraseña de respaldo", "Enter a backup password", "请输入备份密码"), true); return; }
    const r = await runAction(() => api.pushWebDav(davCfg(), pass));
    if (r) showToast(L(`Respaldo subido (${r.accountCount} cuentas)`, `Backup uploaded (${r.accountCount} accounts)`, "备份已上传"));
  });
  on("btn-dav-pull", "click", async () => {
    const pass = val("sync-pass");
    if (!pass) { showToast(L("Escribe la contraseña del respaldo", "Enter the backup password", "请输入备份密码"), true); return; }
    const r = await runAction(() => api.pullWebDav(davCfg(), pass));
    if (r) showToast(L("Respaldo fusionado", "Backup merged", "备份已合并"));
  });

  // Settings
  on("set-lang", "change", () => {
    languagePref = val("set-lang") as LanguageMode;
    saveLanguagePref(languagePref);
    void api.setNativeLanguage(resolveLang(languagePref)).catch(() => undefined);
    lastHtml = ""; render();
  });
  on("set-theme", "change", () => { void runAction(() => api.updateSettings({ theme: val("set-theme") as "system" | "light" | "dark" })); });
  on("set-tray", "change", () => { void runAction(() => api.updateSettings({ minimizeToTray: checked("set-tray") })); });
  on("set-warm", "change", () => { void runAction(() => api.updateSettings({ sameProxyWarmLimit: Number(val("set-warm")) })); });
  on("set-pause-bg", "change", () => { void runAction(() => api.updateSettings({ pauseBackgroundConnections: checked("set-pause-bg") })); });
  on("set-notifications", "change", () => { void runAction(() => api.updateSettings({ desktopNotifications: checked("set-notifications") })); });
  on("set-autowarm", "change", () => { void runAction(() => api.updateSettings({ autoWarmupOnStart: checked("set-autowarm") })); });
  on("set-auto-update", "change", () => { void runAction(() => api.updateSettings({ autoCheckUpdates: checked("set-auto-update") })); });
  on("set-dl-dir", "change", () => { void runAction(() => api.updateSettings({ downloadDir: val("set-dl-dir").trim() })); });
  on("btn-pick-dl-dir", "click", async () => {
    const path = await runAction(() => api.pickDownloadDir?.() ?? Promise.resolve(null));
    if (path) void runAction(() => api.updateSettings({ downloadDir: path }));
  });
  on("btn-pin-setup", "click", () => { void openModal({ kind: "pin_setup", pin1: "", pin2: "", error: "" }); });
  on("btn-pin-clear", "click", () => {
    privacyPin = "";
    try { localStorage.removeItem("site_privacy_pin"); } catch { /* ignore */ }
    lastHtml = ""; render();
  });
  on("btn-lock-now", "click", () => { appLocked = true; lastHtml = ""; render(); });
  on("btn-check-update", "click", () => { void runAction(() => api.checkForUpdates(false)); });
  on("btn-install-update", "click", () => { void runAction(() => api.installUpdate()); });
  on("btn-open-data", "click", () => { void runAction(() => api.openDataDir?.() ?? Promise.resolve(false)); });

  // Modal
  on("btn-confirm-yes", "click", async () => {
    if (!modal || modal.kind !== "confirm") return;
    const m = modal;
    await closeModal();
    if (m.action === "delete_account") void runAction(() => api.deleteAccount(m.targetId), L("Cuenta eliminada", "Account deleted", "账号已删除"));
    else if (m.action === "clear_session") void runAction(() => api.clearAccountSession(m.targetId), L("Sesión limpiada", "Session cleared", "会话已清理"));
    else if (m.action === "delete_site") void runAction(() => api.deleteSite(m.targetId), L("Sitio eliminado", "Site deleted", "站点已删除"));
  });
  on("btn-modal-close", "click", () => { void closeModal(); });
  on("btn-modal-cancel", "click", () => { void closeModal(); });
  document.getElementById("modal-backdrop")?.addEventListener("click", (e) => {
    if (e.target === e.currentTarget) void closeModal();
  });
  on("btn-test-proxy", "click", async () => {
    const proxy = normalizeProxyInput(val("m-acc-proxy"));
    const msg = document.getElementById("proxy-test-msg");
    if (msg) msg.textContent = L("Probando…", "Testing…", "测试中…");
    const r = await runAction(() => api.testProxy(proxy));
    if (msg && r) msg.textContent = `${r.ok ? "✓" : "✗"} ${r.message}${r.exitIp ? ` · IP ${r.exitIp}${r.exitCountry ? ` (${r.exitCountry})` : ""}` : ""} · ${r.latencyMs} ms`;
  });
  on("btn-acc-save", "click", async () => {
    if (!modal || modal.kind !== "account") return;
    const payload = {
      siteId: val("m-acc-site") || null,
      alias: val("m-acc-alias").trim(),
      email: val("m-acc-email").trim() || null,
      note: val("m-acc-note").trim(),
      tags: val("m-acc-tags").split(",").map((t) => t.trim()).filter(Boolean),
      proxyUrl: normalizeProxyInput(val("m-acc-proxy")) || null,
      timezone: val("m-acc-tz").trim() || null,
      cookieText: val("m-acc-cookies").trim() || undefined,
    };
    const editingId = modal.editingId;
    const r = await runAction(() => editingId
      ? api.updateAccount({ accountId: editingId, ...payload })
      : api.createAccount({ ...payload, email: payload.email ?? undefined, proxyUrl: payload.proxyUrl ?? undefined, timezone: payload.timezone ?? undefined }));
    if (r) { await closeModal(); showToast(L("Cuenta guardada", "Account saved", "账号已保存")); }
  });
  on("btn-site-save", "click", async () => {
    if (!modal || modal.kind !== "site") return;
    const payload = {
      name: val("m-site-name").trim(),
      homeUrl: val("m-site-url").trim(),
      allowedHosts: val("m-site-hosts").split(/\n+/).map((h) => h.trim()).filter(Boolean),
      color: val("m-site-color") || "#6366f1",
      userAgent: val("m-site-ua").trim() || null,
    };
    if (!payload.name || !payload.homeUrl) { showToast(L("Nombre y URL son obligatorios", "Name and URL are required", "名称和 URL 必填"), true); return; }
    const editingId = modal.editingId;
    const r = await runAction(() => editingId ? api.updateSite({ id: editingId, ...payload }) : api.createSite(payload));
    if (r) { await closeModal(); showToast(L("Sitio guardado", "Site saved", "站点已保存")); }
  });
  on("btn-site-delete", "click", () => {
    if (!modal || modal.kind !== "site" || !modal.editingId) return;
    void openModal({ kind: "confirm", title: L("Eliminar sitio", "Delete site", "删除站点"), message: L("¿Eliminar este sitio? Solo se puede si no tiene cuentas.", "Delete this site? Only possible with no accounts.", "删除站点？"), confirmLabel: L("Eliminar", "Delete", "删除"), action: "delete_site", targetId: modal.editingId });
  });
  on("btn-pin-save", "click", () => {
    const p1 = val("m-pin1").trim(), p2 = val("m-pin2").trim();
    if (!/^\d{4,8}$/.test(p1) || p1 !== p2) {
      if (modal?.kind === "pin_setup") { modal = { ...modal, pin1: p1, pin2: p2, error: L("El PIN debe tener 4–8 dígitos y coincidir.", "PIN must be 4–8 digits and match.", "PIN 需为 4–8 位数字且一致。") }; lastHtml = ""; render(); }
      return;
    }
    privacyPin = p1;
    try { localStorage.setItem("site_privacy_pin", p1); } catch { /* ignore */ }
    void closeModal();
    showToast(L("PIN guardado", "PIN saved", "PIN 已保存"));
  });
  on("btn-dl-clear", "click", () => { void runAction(() => api.clearFinishedDownloads()); });
  document.querySelectorAll<HTMLElement>("[data-dl-cancel]").forEach((el) => {
    el.addEventListener("click", () => { void runAction(() => api.cancelDownload(el.dataset.dlCancel || "")); });
  });
  document.querySelectorAll<HTMLElement>("[data-dl-reveal]").forEach((el) => {
    el.addEventListener("click", () => { void api.revealDownload(el.dataset.dlReveal); });
  });
  on("btn-check-update-modal", "click", () => { void runAction(() => api.checkForUpdates(false)); });
  on("btn-install-update-modal", "click", () => { void runAction(() => api.installUpdate()); });
}

async function init(): Promise<void> {
  api.onSnapshot((snap) => { snapshot = snap; render(); });
  snapshot = await api.getSnapshot().catch(() => null);
  render();
  void api.setNativeLanguage(resolveLang(languagePref)).catch(() => undefined);
  if (snapshot?.settings.autoCheckUpdates) void api.checkForUpdates(true).catch(() => undefined);
  window.addEventListener("resize", () => { void reportLayout(); });
  window.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && /^[1-9]$/.test(e.key) && snapshot) {
      const acc = snapshot.accounts[Number(e.key) - 1];
      if (acc) { e.preventDefault(); void runAction(() => api.selectAccount(acc.id)); }
    }
    if (e.key === "Escape" && modal) void closeModal();
  });
  document.querySelector("[data-window-drag]")?.addEventListener("mousedown", () => undefined);
}

void init();
