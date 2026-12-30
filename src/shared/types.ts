export type AuthState = "unknown" | "authenticated" | "logged_out";
export type ThemeMode = "system" | "light" | "dark";
export type LanguageMode = "auto" | "es-ES" | "en-US" | "zh-CN" | "zh-TW" | "ko-KR" | "ru-RU" | "vi-VN" | "id-ID";

/** Resolved UI locale after applying language preference and system default. */
export type ResolvedLang = "es-ES" | "en-US" | "zh-CN" | "zh-TW" | "ko-KR" | "ru-RU" | "vi-VN" | "id-ID";
export type AppSection = "accounts" | "sync" | "settings";

export interface SiteRecord {
  id: string;
  name: string;
  homeUrl: string;
  allowedHosts: string[];
  color: string;
  userAgent: string | null;
  createdAtMs: number;
}

export interface AccountRecord {
  siteId?: string | null;
  id: string;
  alias: string;
  email: string | null;
  displayName: string | null;
  note: string;
  createdAtMs: number;
  autoAlias: boolean;
  proxyUrl: string | null;
  timezone: string | null;
  avatarUrl: string | null;
  authState: AuthState;
  cookieExpiresAtMs: number | null;
  cookieSessionOnly: boolean;
  lastSyncedAtMs: number | null;
  pinned?: boolean;
  tags?: string[];
  emailLocked?: boolean;
}

export interface AccountPageError {
  accountId: string;
  message: string;
}

export interface DownloadItemRecord {
  id: string;
  filename: string;
  path: string;
  receivedBytes: number;
  totalBytes: number;
  status: "downloading" | "done" | "error" | "canceled";
  error?: string | null;
  updatedAtMs: number;
}

export interface WebDavConfig {
  url: string;
  username: string;
  password: string;
  filename: string;
}

export type ProxyConflictAlertMode = "soft" | "strict" | "off";
export type WindowsGpuMode = "auto" | "software" | "hardware";

export interface AppSettings {
  theme: ThemeMode;
  language?: LanguageMode;
  windowsGpuMode?: WindowsGpuMode;
  minimizeToTray: boolean;
  globalShortcut: string;
  isolateSameProxyKeepAlive: boolean;
  sameProxyWarmLimit?: number;
  proxyConflictAlertMode?: ProxyConflictAlertMode;
  pauseBackgroundConnections?: boolean;
  desktopNotifications?: boolean;
  silentSyncIntervalMins: number;
  downloadDir?: string;
  webdav: WebDavConfig;
  github?: GitHubSyncConfig;
  autoCheckUpdates?: boolean;
  autoWarmupOnStart?: boolean;
  nativeLanguage?: string;
}

export type UpdateStatusKind =
  | "idle"
  | "checking"
  | "available"
  | "up_to_date"
  | "downloading"
  | "installing"
  | "error";

export interface UpdateState {
  status: UpdateStatusKind;
  currentVersion: string;
  latestVersion: string | null;
  hasUpdate: boolean;
  releaseTitle: string | null;
  releaseNotes: string | null;
  releaseUrl: string | null;
  downloadUrl: string | null;
  assetName: string | null;
  assetSize: number | null;
  assetSha256?: string | null;
  publishedAt: string | null;
  checkedAtMs: number | null;
  progress: number;
  message: string | null;
}

export interface ProxyTestResult {
  ok: boolean;
  latencyMs: number;
  statusCode: number | null;
  targetHost: string;
  usedProxy: boolean;
  message: string;
  exitIp?: string | null;
  exitCountry?: string | null;
  exitIpError?: string | null;
}

export interface CookieSpec {
  name: string;
  value: string;
  domain: string;
  path: string;
  secure: boolean;
  httpOnly: boolean;
  sameSite?: "lax" | "strict" | "none" | "unspecified";
  expirationDate?: number;
  hostOnly?: boolean;
  session?: boolean;
}

export interface CookieExpirySummary {
  expiresAtMs: number | null;
  sessionOnly: boolean;
}

export interface SyncImportSummary {
  addedAccounts: number;
  updatedAccounts: number;
  importedCookieAccounts: number;
}

export interface WebDavTestResult {
  ok: boolean;
  remoteUrl: string;
  fileExists: boolean;
  message: string;
}

export interface WebDavPushResult {
  remoteUrl: string;
  accountCount: number;
  cookieAccountCount: number;
  sizeBytes: number;
}

export interface StoreFile {
  version: number;
  sites: SiteRecord[];
  accounts: AccountRecord[];
  lastActiveAccountId: string | null;
  settings: AppSettings;
}

export interface ManagerSnapshot {
  platform: string;
  appVersion: string;
  activeSection: AppSection;
  sites: SiteRecord[];
  accounts: AccountRecord[];
  activeAccountId: string | null;
  warmAccountIds: string[];
  accountErrors: AccountPageError[];
  syncingAccountIds?: string[];
  settings: AppSettings;
  globalShortcutActive: boolean;
  globalShortcutError: string | null;
  notice: string | null;
  userDataDir: string;
  updateState?: UpdateState;
  downloads?: DownloadItemRecord[];
}

export interface GitHubSyncConfig {
  token: string;
  appId?: number;
  appSlug?: string;
  appName?: string;
  login?: string;
  repo: string;
  filename: string;
}
export interface GitHubSyncResult {
  repo: string;
  commitMessage: string;
  accountCount: number;
  createdRepo: boolean;
}
