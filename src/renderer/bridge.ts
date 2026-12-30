import type {
  AppSection,
  AppSettings,
  ManagerSnapshot,
  ProxyTestResult,
  ResolvedLang,
  SyncImportSummary,
  GitHubSyncConfig,
  GitHubSyncResult,
  WebDavConfig,
  WebDavPushResult,
  WebDavTestResult,
} from "../shared/types";

export interface SiteDesktopApi {
  getSnapshot: () => Promise<ManagerSnapshot>;
  onSnapshot: (cb: (snap: ManagerSnapshot) => void) => () => void;
  setSection: (section: AppSection) => Promise<ManagerSnapshot>;
  setModalOpen: (open: boolean) => Promise<void>;
  setSidebarCollapsed: (collapsed: boolean) => Promise<void>;
  reportStageLayout: (layout: {
    sidebarWidth: number | null;
    stageTop: number | null;
    topBarHeight: number | null;
    viewportWidth: number;
    viewportHeight: number;
  }) => Promise<void>;
  startWindowDrag: () => Promise<void>;
  toggleWindowZoom: () => Promise<void>;
  setMiniMode: (enabled: boolean) => Promise<{ mini: boolean }>;
  setSplitView: (
    secondaryAccountId: string | null,
    ratio?: number
  ) => Promise<{ split: boolean; secondaryAccountId: string | null; ratio: number }>;
  setActiveSiteZoom: (deltaOrZero: number) => Promise<{ zoomPercent: number }>;
  freeBackgroundMemory: () => Promise<{ freed: number; warmCount: number }>;
  sendTestNotification: () => Promise<{ ok: boolean; error?: string }>;
  setNativeLanguage: (lang: ResolvedLang) => Promise<{ ok: boolean; changed?: boolean }>;

  createSite: (payload: {
    name: string;
    homeUrl: string;
    allowedHosts?: string[];
    color?: string;
    userAgent?: string | null;
  }) => Promise<ManagerSnapshot>;
  updateSite: (payload: {
    id: string;
    name: string;
    homeUrl: string;
    allowedHosts?: string[];
    color?: string;
    userAgent?: string | null;
  }) => Promise<ManagerSnapshot>;
  deleteSite: (siteId: string) => Promise<ManagerSnapshot>;
  createAccount: (payload: {
    siteId?: string | null;
    alias?: string;
    email?: string;
    note?: string;
    proxyUrl?: string;
    timezone?: string;
    cookieText?: string;
    tags?: string[];
    pinned?: boolean;
  }) => Promise<ManagerSnapshot>;
  selectAccount: (accountId: string) => Promise<ManagerSnapshot>;
  updateAccount: (payload: {
    accountId: string;
    siteId?: string | null;
    alias?: string;
    email?: string | null;
    note?: string;
    proxyUrl?: string | null;
    timezone?: string | null;
    cookieText?: string;
    tags?: string[];
    pinned?: boolean;
  }) => Promise<ManagerSnapshot>;
  togglePinAccount: (accountId: string) => Promise<ManagerSnapshot>;
  deleteAccount: (accountId: string) => Promise<ManagerSnapshot>;
  reorderAccounts: (orderedIds: string[]) => Promise<ManagerSnapshot>;
  clearAccountSession: (accountId: string) => Promise<ManagerSnapshot>;
  copyAccountCookies: (
    accountId: string,
    format: "netscape" | "json" | "header"
  ) => Promise<{ count: number; text: string }>;
  testProxy: (proxyUrl: string) => Promise<ProxyTestResult>;
  reloadActiveSite: () => Promise<void>;
  navigateActiveSite: (action: "back" | "forward" | "home") => Promise<void>;
  copyActiveSiteUrl: (writeClipboard?: boolean) => Promise<{ url: string }>;
  openAccountUrl: (accountId: string, url: string) => Promise<ManagerSnapshot>;
  openExternalUrl: (url: string) => Promise<void>;
  revealDownload: (path?: string) => Promise<boolean>;
  openDownload: (path: string) => Promise<boolean>;
  cancelDownload: (id: string) => Promise<ManagerSnapshot>;
  clearFinishedDownloads: () => Promise<ManagerSnapshot>;
  warmupAccounts: (accountIds?: string[]) => Promise<{
    ok: boolean;
    warmedCount: number;
    accounts: Array<{ id: string; alias: string; ready: boolean }>;
    skippedSameProxy: string[];
  }>;
  updateSettings: (patch: Partial<AppSettings>) => Promise<ManagerSnapshot>;
  pickDownloadDir?: () => Promise<string | null>;
  openDataDir?: () => Promise<boolean>;
  exportEncryptedBackup: (
    passphrase: string
  ) => Promise<{ savedPath: string | null; accountCount: number; cookieAccountCount: number }>;
  importEncryptedBackup: (
    passphrase: string
  ) => Promise<{ snapshot: ManagerSnapshot; summary: SyncImportSummary | null }>;
  importLegacyChromeExport: () => Promise<{ snapshot: ManagerSnapshot; imported: number }>;
  testWebDav: (cfg: WebDavConfig) => Promise<WebDavTestResult>;
  pushWebDav: (cfg: WebDavConfig, passphrase: string) => Promise<WebDavPushResult>;
  pullWebDav: (
    cfg: WebDavConfig,
    passphrase: string
  ) => Promise<{ snapshot: ManagerSnapshot; summary: SyncImportSummary }>;
  githubConnect: () => Promise<boolean>;
  testGitHub: (cfg: GitHubSyncConfig) => Promise<{ login: string }>;
  pushGitHub: (cfg: GitHubSyncConfig, passphrase: string) => Promise<GitHubSyncResult>;
  pullGitHub: (cfg: GitHubSyncConfig, passphrase: string) => Promise<{ snapshot: ManagerSnapshot; summary: SyncImportSummary }>;
  checkForUpdates: (silent?: boolean) => Promise<ManagerSnapshot>;
  installUpdate: () => Promise<ManagerSnapshot>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: {
      invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
    };
    __siteOnSnapshot?: (snap: ManagerSnapshot) => void;
  }
}

const listeners = new Set<(snap: ManagerSnapshot) => void>();
window.__siteOnSnapshot = (snap: ManagerSnapshot) => {
  for (const cb of listeners) cb(snap);
};

async function invoke<T>(method: string, ...args: unknown[]): Promise<T> {
  const tauriInvoke = window.__TAURI_INTERNALS__?.invoke;
  if (tauriInvoke) {
    return await tauriInvoke<T>("dispatch", { method, args });
  }
  throw new Error("SiteSwitcher native bridge unavailable");
}

export function createNativeSiteApi(): SiteDesktopApi {
  return {
    getSnapshot: () => invoke("getSnapshot"),
    onSnapshot: (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    setSection: (section) => invoke("setSection", section),
    setModalOpen: (open) => invoke("setModalOpen", open),
    setSidebarCollapsed: (collapsed) => invoke("setSidebarCollapsed", collapsed),
    reportStageLayout: (layout) => invoke("reportStageLayout", layout),
    startWindowDrag: () => invoke("startWindowDrag"),
    toggleWindowZoom: () => invoke("toggleWindowZoom"),
    setMiniMode: (enabled) => invoke("setMiniMode", Boolean(enabled)),
    setSplitView: (secondaryAccountId, ratio) =>
      invoke("setSplitView", secondaryAccountId ?? "", typeof ratio === "number" ? ratio : -1),
    setActiveSiteZoom: (deltaOrZero) => invoke("setActiveSiteZoom", Number(deltaOrZero)),
    freeBackgroundMemory: () => invoke("freeBackgroundMemory"),
    sendTestNotification: () => invoke("sendTestNotification"),
    setNativeLanguage: (lang) => invoke("setNativeLanguage", lang),
    createSite: (payload) => invoke("createSite", payload),
    updateSite: (payload) => invoke("updateSite", payload),
    deleteSite: (siteId) => invoke("deleteSite", siteId),
    createAccount: (payload) => invoke("createAccount", payload),
    selectAccount: (accountId) => invoke("selectAccount", accountId),
    updateAccount: (payload) => invoke("updateAccount", payload),
    togglePinAccount: (accountId) => invoke("togglePinAccount", accountId),
    deleteAccount: (accountId) => invoke("deleteAccount", accountId),
    reorderAccounts: (orderedIds) => invoke("reorderAccounts", orderedIds),
    clearAccountSession: (accountId) => invoke("clearAccountSession", accountId),
    copyAccountCookies: (accountId, format) => invoke("copyAccountCookies", accountId, format),
    testProxy: (proxyUrl) => invoke("testProxy", proxyUrl),
    reloadActiveSite: () => invoke("reloadActiveSite"),
    navigateActiveSite: (action) => invoke("navigateActiveSite", action),
    copyActiveSiteUrl: (writeClipboard) =>
      writeClipboard === undefined
        ? invoke("copyActiveSiteUrl")
        : invoke("copyActiveSiteUrl", writeClipboard),
    openAccountUrl: (accountId, url) => invoke("openAccountUrl", accountId, url),
    openExternalUrl: (url) => invoke("openExternalUrl", url),
    revealDownload: (path) => invoke("revealDownload", path ?? ""),
    openDownload: (path) => invoke("openDownload", path),
    cancelDownload: (id) => invoke("cancelDownload", id),
    clearFinishedDownloads: () => invoke("clearFinishedDownloads"),
    warmupAccounts: (accountIds) => invoke("warmupAccounts", accountIds ?? []),
    updateSettings: (patch) => invoke("updateSettings", patch),
    pickDownloadDir: () => invoke("pickDownloadDir"),
    openDataDir: () => invoke("openDataDir"),
    exportEncryptedBackup: (passphrase) => invoke("exportEncryptedBackup", passphrase),
    importEncryptedBackup: (passphrase) => invoke("importEncryptedBackup", passphrase),
    importLegacyChromeExport: () => invoke("importLegacyChromeExport"),
    testWebDav: (cfg) => invoke("testWebDav", cfg),
    pushWebDav: (cfg, passphrase) => invoke("pushWebDav", cfg, passphrase),
    pullWebDav: (cfg, passphrase) => invoke("pullWebDav", cfg, passphrase),
    githubConnect: () => invoke("githubConnect"),
    testGitHub: (cfg) => invoke("testGitHub", cfg),
    pushGitHub: (cfg, passphrase) => invoke("pushGitHub", cfg, passphrase),
    pullGitHub: (cfg, passphrase) => invoke("pullGitHub", cfg, passphrase),
    checkForUpdates: (silent) => invoke("checkForUpdates", Boolean(silent)),
    installUpdate: () => invoke("installUpdate"),
  };
  githubConnect: () => Promise<boolean>;
  testGitHub: (cfg: GitHubSyncConfig) => Promise<{ login: string }>;
  pushGitHub: (cfg: GitHubSyncConfig, passphrase: string) => Promise<GitHubSyncResult>;
  pullGitHub: (cfg: GitHubSyncConfig, passphrase: string) => Promise<{ snapshot: ManagerSnapshot; summary: unknown }>;
}
