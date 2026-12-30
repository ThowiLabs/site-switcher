package org.siteswitcher.android

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import androidx.core.content.ContextCompat
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.siteswitcher.android.data.AccountRecord
import org.siteswitcher.android.data.AccountStore
import org.siteswitcher.android.data.AppSettings
import org.siteswitcher.android.data.BackupAccountDto
import org.siteswitcher.android.data.BackupCrypto
import org.siteswitcher.android.data.BackupPayload
import org.siteswitcher.android.data.CookieParser
import org.siteswitcher.android.data.CookieSpec
import org.siteswitcher.android.data.SiteNotificationHelper
import org.siteswitcher.android.data.PersistedAppState
import org.siteswitcher.android.data.SiteRecord
import org.siteswitcher.android.data.ReleaseUpdateInfo
import org.siteswitcher.android.data.UpdateInstaller
import org.siteswitcher.android.data.WebDavConfig
import org.siteswitcher.android.data.WebDavSync
import org.siteswitcher.android.net.AccountProxyManager
import org.siteswitcher.android.ui.AccountEditorSheet
import org.siteswitcher.android.ui.SiteEditorSheet
import org.siteswitcher.android.ui.AppLang
import org.siteswitcher.android.ui.UiLocale
import org.siteswitcher.android.ui.MainScreen
import org.siteswitcher.android.ui.PassphraseDialog
import org.siteswitcher.android.ui.SettingsScreen
import org.siteswitcher.android.ui.UpdateAvailableDialog
import org.siteswitcher.android.ui.theme.SiteAtelierTheme
import org.siteswitcher.android.webview.DownloadProgressState
import org.siteswitcher.android.webview.ProfileWebViewPool
import java.io.File
import java.util.UUID

class MainActivity : ComponentActivity() {
    companion object {
        private val AVATAR_PALETTE = listOf(
            "#0064E0", "#0E9F6E", "#7C3AED", "#D97706", "#DC2626", "#0891B2", "#4F46E5",
        )
    }

    private lateinit var store: AccountStore
    private lateinit var webViewPool: ProfileWebViewPool

    private var appState by mutableStateOf(PersistedAppState())
    private var pageProgress by mutableIntStateOf(0)
    private var toastMessage by mutableStateOf<String?>(null)
    private var busyStatus by mutableStateOf<String?>(null)
    private var updateInfo by mutableStateOf<ReleaseUpdateInfo?>(null)
    private var showUpdateDialog by mutableStateOf(false)
    private var updateDownloadProgress by mutableStateOf<Float?>(null)
    private var fileDownloadProgress by mutableStateOf<DownloadProgressState?>(null)
    private var pendingInstallApk: File? = null
    private var promptedUnknownSourcesForPending = false
    private var hasNotificationPerm by mutableStateOf(true)

    private var isAppForeground = false

    private var showAccountEditor by mutableStateOf(false)
    private var showSiteEditor by mutableStateOf(false)
    private var editingSite by mutableStateOf<SiteRecord?>(null)
    private var editingAccount by mutableStateOf<AccountRecord?>(null)
    private var pendingDeleteAccount by mutableStateOf<AccountRecord?>(null)
    private var showSettings by mutableStateOf(false)
    private var pendingImportUri by mutableStateOf<Uri?>(null)
    private var pendingExportUri by mutableStateOf<Uri?>(null)

    private var pendingFileCallback: ValueCallback<Array<Uri>>? = null
    private var pendingAudioPermissionRequest: PermissionRequest? = null

    private val audioPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        val req = pendingAudioPermissionRequest
        pendingAudioPermissionRequest = null
        if (req == null) return@registerForActivityResult
        if (granted) {
            runCatching { req.grant(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE)) }
        } else {
            runCatching { req.deny() }
            showMessage(
                AppLang.tr(
                    uiLocale(),
                    "未授予麦克风权限，可在系统设置 → 应用权限中开启麦克风",
                    "Microphone permission denied. Enable it in System Settings → App Permissions.",
                    "마이크 권한이 거부되었습니다. 시스템 설정 → 앱 권한에서 허용해 주세요.",
                    "Доступ к микрофону запрещён. Включите его в «Настройки → Разрешения приложений».",
                )
            )
        }
    }

    private val webFileChooserLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { res ->
        val cb = pendingFileCallback
        pendingFileCallback = null
        if (cb == null) return@registerForActivityResult
        val uris = WebChromeClient.FileChooserParams.parseResult(res.resultCode, res.data)
            ?: if (res.resultCode == RESULT_OK) {
                val clip = res.data?.clipData
                if (clip != null && clip.itemCount > 0) {
                    (0 until clip.itemCount).mapNotNull { i -> clip.getItemAt(i).uri }.toTypedArray().takeIf { it.isNotEmpty() }
                } else {
                    res.data?.data?.let { arrayOf(it) }
                }
            } else {
                null
            }
        cb.onReceiveValue(uris)
    }

    private val importBackupLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) pendingImportUri = uri
    }

    private val exportBackupLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/octet-stream")
    ) { uri ->
        if (uri != null) pendingExportUri = uri
    }

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        hasNotificationPerm = granted
        val locale = uiLocale()
        if (granted) {
            updateSettings(appState.settings.copy(notificationsEnabled = true))
            showMessage(AppLang.tr(locale, "已开启后台通知提醒", "Background alerts enabled", "백그라운드 알림을 켰습니다", "Фоновые уведомления включены"))
        } else {
            updateSettings(appState.settings.copy(notificationsEnabled = false))
            showMessage(AppLang.tr(locale, "未授予通知权限，可在系统设置中开启", "Notification permission denied", "알림 권한이 거부되었습니다. 시스템 설정에서 켤 수 있습니다.", "Разрешение на уведомления отклонено. Его можно включить в системных настройках."))
        }
    }

    private val unknownSourcesLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) {
        val apk = pendingInstallApk
        pendingInstallApk = null
        if (apk != null && apk.exists()) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || packageManager.canRequestPackageInstalls()) {
                try {
                    UpdateInstaller.launchApkInstaller(this, apk)
                    showUpdateDialog = false
                } catch (e: Exception) {
                    showMessage(e.message ?: AppLang.tr(uiLocale(), "拉起安装器失败", "Failed to launch installer", "설치 프로그램을 열지 못했습니다", "Не удалось запустить установщик"))
                }
            } else {
                showMessage(AppLang.tr(uiLocale(), "未开启安装未知应用权限，可在设置中重试更新", "Install unknown apps permission not granted", "알 수 없는 앱 설치 권한이 허용되지 않았습니다. 설정에서 업데이트를 다시 시도하세요.", "Разрешение на установку неизвестных приложений не выдано. Повторите обновление в настройках."))
            }
        }
    }

    private fun uiLocale(): UiLocale = AppLang.resolve(appState.settings.language)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        store = AccountStore(applicationContext)
        appState = store.load()
        hasNotificationPerm = SiteNotificationHelper.hasNotificationPermission(this)
        SiteNotificationHelper.ensureChannel(applicationContext, uiLocale())

        webViewPool = ProfileWebViewPool(
            context = this,
            getLatestAccount = { id -> appState.accounts.firstOrNull { it.id == id } },
            getSite = { siteId -> appState.sites.firstOrNull { it.id == siteId } ?: appState.sites.firstOrNull() },
            onFileChooserRequest = { callback, params ->
                pendingFileCallback?.onReceiveValue(null)
                pendingFileCallback = callback
                try {
                    webFileChooserLauncher.launch(params.createIntent())
                } catch (_: Exception) {
                    pendingFileCallback = null
                    callback.onReceiveValue(null)
                    showMessage(AppLang.tr(uiLocale(), "无法打开系统文件选择器", "Unable to open file picker", "파일 선택기를 열 수 없습니다", "Не удалось открыть выбор файлов"))
                }
            },
            onAudioPermissionRequest = { req ->
                val hasPerm = ContextCompat.checkSelfPermission(
                    this,
                    Manifest.permission.RECORD_AUDIO,
                ) == PackageManager.PERMISSION_GRANTED
                if (hasPerm) {
                    runCatching { req.grant(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE)) }
                } else {
                    pendingAudioPermissionRequest?.let { runCatching { it.deny() } }
                    pendingAudioPermissionRequest = req
                    try {
                        audioPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                    } catch (_: Exception) {
                        pendingAudioPermissionRequest = null
                        runCatching { req.deny() }
                    }
                }
            },
            onAudioPermissionCanceled = { req ->
                if (pendingAudioPermissionRequest === req) {
                    pendingAudioPermissionRequest = null
                }
            },
            onPageProgress = { accId, progress ->
                if (accId == appState.activeAccountId) {
                    pageProgress = progress
                }
            },
            onDownloadProgress = { state ->
                fileDownloadProgress = state
            },
            onToast = { showMessage(it) },
        )
        webViewPool.updateSettings(appState.settings)

        val notifiedId = intent?.getStringExtra(SiteNotificationHelper.EXTRA_ACCOUNT_ID)
        val initialAccount = notifiedId?.let { id -> appState.accounts.firstOrNull { it.id == id } }
            ?: appState.accounts.firstOrNull { it.id == appState.activeAccountId }
            ?: appState.accounts.firstOrNull()
        if (initialAccount != null) {
            selectAccount(initialAccount)
        }

        // Silent background update check on launch (when enabled)
        if (appState.settings.autoCheckUpdates) {
            runCheckUpdate(silent = true)
        }

        onBackPressedDispatcher.addCallback(
            this,
            object : OnBackPressedCallback(true) {
                override fun handleOnBackPressed() {
                    if (showSettings) {
                        showSettings = false
                        return
                    }
                    if (webViewPool.goBackActive()) return
                    isEnabled = false
                    onBackPressedDispatcher.onBackPressed()
                }
            },
        )

        setContent {
            val locale = AppLang.resolve(appState.settings.language)
            SiteAtelierTheme(darkModePref = appState.settings.darkMode) {
                val drawerState = rememberDrawerState(DrawerValue.Closed)
                val snackbarHostState = remember { SnackbarHostState() }
                val scope = rememberCoroutineScope()

                LaunchedEffect(toastMessage) {
                    val msg = toastMessage ?: return@LaunchedEffect
                    toastMessage = null
                    snackbarHostState.showSnackbar(msg)
                }

                if (showSettings) {
                    SettingsScreen(
                        snackbarHostState = snackbarHostState,
                        settings = appState.settings,
                        locale = locale,
                        notificationsActive = appState.settings.notificationsEnabled && hasNotificationPerm,
                        multiProfileSupported = webViewPool.isMultiProfileSupported,
                        systemWebViewVersion = webViewPool.systemWebViewVersion,
                        busyText = busyStatus,
                        updateInfo = updateInfo,
                        updateDownloadProgress = updateDownloadProgress,
                        onBack = { showSettings = false },
                        onUpdateSettings = { next -> updateSettings(next) },
                        onToggleNotifications = { enabled -> handleToggleNotifications(enabled) },
                        onTestWebDav = { dav -> runTestWebDav(dav) },
                        onPullWebDav = { dav, pass -> runPullWebDav(dav, pass) },
                        onPushWebDav = { dav, pass -> runPushWebDav(dav, pass) },
                        onPickImportBackup = { importBackupLauncher.launch(arrayOf("*/*")) },
                        onPickExportBackup = {
                            exportBackupLauncher.launch("site-switcher-android-${System.currentTimeMillis() / 1000}.sitebackup")
                        },
                        onCheckUpdate = { runCheckUpdate(silent = false) },
                        onInstallUpdate = { info -> runInstallUpdate(info) },
                        onOpenUrl = { url -> openExternalTrustedUrl(url) },
                        sites = appState.sites,
                        onAddSite = { editingSite = null; showSiteEditor = true },
                        onEditSite = { site -> editingSite = site; showSiteEditor = true },
                    )
                } else {
                    MainScreen(
                        drawerState = drawerState,
                        snackbarHostState = snackbarHostState,
                        accounts = appState.accounts,
                        sites = appState.sites,
                        activeAccountId = appState.activeAccountId,
                        pageProgress = pageProgress,
                        multiProfileSupported = webViewPool.isMultiProfileSupported,
                        systemWebViewVersion = webViewPool.systemWebViewVersion,
                        locale = locale,
                        showBottomAccountBar = appState.settings.showBottomAccountBar,
                        downloadProgress = fileDownloadProgress,
                        updateInfo = updateInfo,
                        webViewContainer = webViewPool.containerView(),
                        onOpenDrawer = { scope.launch { drawerState.open() } },
                        onSelectAccount = { acc ->
                            selectAccount(acc)
                            scope.launch { drawerState.close() }
                        },
                        onAddAccount = {
                            editingAccount = null
                            showAccountEditor = true
                            scope.launch { drawerState.close() }
                        },
                        onAddSite = {
                            editingSite = null
                            showSiteEditor = true
                            scope.launch { drawerState.close() }
                        },
                        onEditSite = { site ->
                            editingSite = site
                            showSiteEditor = true
                            scope.launch { drawerState.close() }
                        },
                        onEditAccount = { acc ->
                            editingAccount = acc
                            showAccountEditor = true
                            scope.launch { drawerState.close() }
                        },
                        onTogglePin = { acc ->
                            mutateAccount(acc.id) { it.copy(pinned = !it.pinned) }
                        },
                        onDeleteAccount = { acc ->
                            pendingDeleteAccount = acc
                        },
                        onOpenUpdateDialog = {
                            scope.launch { drawerState.close() }
                            showUpdateDialog = true
                        },
                        onReload = { webViewPool.reloadActive() },
                        onGoHome = { webViewPool.goHomeActive() },
                        onOpenSettings = {
                            showSettings = true
                            scope.launch { drawerState.close() }
                        },
                        onQuickImportBackup = {
                            scope.launch { drawerState.close() }
                            importBackupLauncher.launch(arrayOf("*/*"))
                        },
                    )
                }

                if (showAccountEditor) {
                    AccountEditorSheet(
                        editing = editingAccount,
                        sites = appState.sites,
                        defaultAlias = AppLang.tr(
                            locale,
                            "Site 账号 ${appState.accounts.size + 1}",
                            "Site Account ${appState.accounts.size + 1}",
                            "Site 계정 ${appState.accounts.size + 1}",
                            "Аккаунт Site ${appState.accounts.size + 1}",
                        ),
                        locale = locale,
                        onDismiss = { showAccountEditor = false },
                        onSave = { siteId, alias, note, tz, proxyText, cookieText ->
                            if (saveAccount(editingAccount, siteId, alias, note, tz, proxyText, cookieText)) {
                                showAccountEditor = false
                            }
                        },
                    )
                }

                if (showSiteEditor) {
                    SiteEditorSheet(
                        editing = editingSite,
                        locale = locale,
                        onDismiss = { showSiteEditor = false },
                        onSave = { name, homeUrl, allowedHosts, color, userAgent ->
                            val uri = android.net.Uri.parse(homeUrl)
                            if (name.isBlank() || (uri.scheme != "https" && uri.scheme != "http") || uri.host.isNullOrEmpty()) {
                                showMessage("Nombre y URL http(s) válida son obligatorios")
                            } else {
                                val existing = editingSite
                                val nextSites = if (existing == null) {
                                    appState.sites + SiteRecord(
                                        id = UUID.randomUUID().toString(),
                                        name = name, homeUrl = homeUrl,
                                        allowedHosts = allowedHosts, color = color, userAgent = userAgent,
                                    )
                                } else {
                                    appState.sites.map {
                                        if (it.id == existing.id) it.copy(
                                            name = name, homeUrl = homeUrl,
                                            allowedHosts = allowedHosts, color = color, userAgent = userAgent,
                                        ) else it
                                    }
                                }
                                persist(appState.copy(sites = nextSites))
                                showSiteEditor = false
                            }
                        },
                        onDelete = editingSite?.let { site ->
                            {
                                if (appState.accounts.any { it.siteId == site.id }) {
                                    showMessage("El sitio tiene cuentas: muévelas o elimínalas primero")
                                } else {
                                    persist(appState.copy(sites = appState.sites.filterNot { it.id == site.id }))
                                    showSiteEditor = false
                                }
                            }
                        },
                    )
                }


                val pendingUpdate = updateInfo
                if (showUpdateDialog && pendingUpdate != null && pendingUpdate.hasUpdate) {
                    UpdateAvailableDialog(
                        info = pendingUpdate,
                        downloadProgress = updateDownloadProgress,
                        locale = locale,
                        onDismiss = { showUpdateDialog = false },
                        onInstallNow = { runInstallUpdate(pendingUpdate) },
                        onOpenInBrowser = {
                            showUpdateDialog = false
                            openExternalTrustedUrl(pendingUpdate.htmlUrl)
                        },
                    )
                }

                val toDelete = pendingDeleteAccount
                if (toDelete != null) {
                    AlertDialog(
                        onDismissRequest = { pendingDeleteAccount = null },
                        title = { Text(AppLang.tr(locale, "删除账号容器", "Delete Account Container", "계정 컨테이너 삭제", "Удалить контейнер аккаунта")) },
                        text = {
                            Text(
                                AppLang.tr(
                                    locale,
                                    "确认删除「${toDelete.alias}」及其独立 WebView 登录数据？此操作不可撤销。",
                                    "Delete \"${toDelete.alias}\" and its isolated WebView session? This cannot be undone.",
                                    "「${toDelete.alias}」 계정과 독립 WebView 로그인 정보를 삭제할까요? 이 작업은 되돌릴 수 없습니다.",
                                    "Удалить «${toDelete.alias}» и его изолированную сессию WebView? Это действие необратимо.",
                                )
                            )
                        },
                        confirmButton = {
                            TextButton(onClick = {
                                pendingDeleteAccount = null
                                deleteAccount(toDelete)
                            }) { Text(AppLang.tr(locale, "确认删除", "Delete", "삭제", "Удалить")) }
                        },
                        dismissButton = {
                            TextButton(onClick = { pendingDeleteAccount = null }) {
                                Text(AppLang.tr(locale, "取消", "Cancel", "취소", "Отмена"))
                            }
                        },
                    )
                }

                val impUri = pendingImportUri
                if (impUri != null) {
                    PassphraseDialog(
                        title = AppLang.tr(locale, "解密并导入 .sitebackup", "Import .sitebackup", ".sitebackup 가져오기", "Импорт .sitebackup"),
                        subtitle = AppLang.tr(
                            locale,
                            "输入导出备份时设置的口令，所有账号、登录态和快捷指令将自动导入。",
                            "Enter the backup passphrase to restore accounts, sessions, and quick prompts.",
                            "백업을 내보낼 때 설정한 암호를 입력하면 계정, 로그인 상태 및 바로가기 프롬프트가 복원됩니다.",
                            "Введите пароль от резервной копии, чтобы восстановить аккаунты, сессии и быстрые промпты.",
                        ),
                        confirmLabel = AppLang.tr(locale, "解密导入", "Import", "가져오기", "Импорт"),
                        locale = locale,
                        onDismiss = { pendingImportUri = null },
                        onConfirm = { pass ->
                            pendingImportUri = null
                            importBackupFromUri(impUri, pass)
                        },
                    )
                }

                val expUri = pendingExportUri
                if (expUri != null) {
                    PassphraseDialog(
                        title = AppLang.tr(locale, "加密导出 .sitebackup", "Export .sitebackup", ".sitebackup 내보내기", "Экспорт .sitebackup"),
                        subtitle = AppLang.tr(
                            locale,
                            "使用 AES-256-GCM 加密打包全部账号与 Cookie，可直接导入 macOS / Windows 桌面端。",
                            "Encrypts all accounts and cookies with AES-256-GCM for macOS / Windows sync.",
                            "모든 계정과 쿠키를 AES-256-GCM으로 암호화하여 macOS/Windows와 동기화합니다.",
                            "Шифрует все аккаунты и Cookie по AES-256-GCM для синхронизации с macOS / Windows.",
                        ),
                        confirmLabel = AppLang.tr(locale, "加密导出", "Export", "내보내기", "Экспорт"),
                        locale = locale,
                        onDismiss = { pendingExportUri = null },
                        onConfirm = { pass ->
                            pendingExportUri = null
                            exportBackupToUri(expUri, pass)
                        },
                    )
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        isAppForeground = true
    }

    override fun onResume() {
        super.onResume()
        hasNotificationPerm = SiteNotificationHelper.hasNotificationPermission(this)
        val apk = pendingInstallApk
        if (apk != null && apk.exists() && isAppForeground) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || packageManager.canRequestPackageInstalls()) {
                pendingInstallApk = null
                promptedUnknownSourcesForPending = false
                try {
                    UpdateInstaller.launchApkInstaller(this, apk)
                    showUpdateDialog = false
                } catch (e: Exception) {
                    showMessage(e.message ?: AppLang.tr(uiLocale(), "拉起安装器失败", "Failed to launch installer", "설치 프로그램을 열지 못했습니다", "Не удалось запустить установщик"))
                }
            } else if (!promptedUnknownSourcesForPending) {
                promptedUnknownSourcesForPending = true
                showMessage(
                    AppLang.tr(
                        uiLocale(),
                        "请先允许安装未知来源应用，授权后将自动安装更新",
                        "Allow installing unknown apps to finish the update",
                        "알 수 없는 앱 설치를 허용하면 업데이트가 계속됩니다",
                        "Разрешите установку неизвестных приложений, чтобы завершить обновление",
                    )
                )
                try {
                    unknownSourcesLauncher.launch(UpdateInstaller.createUnknownSourcesIntent(this))
                } catch (_: Exception) {
                    pendingInstallApk = null
                    promptedUnknownSourcesForPending = false
                }
            }
        }
    }

    override fun onStop() {
        isAppForeground = false
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val targetId = intent.getStringExtra(SiteNotificationHelper.EXTRA_ACCOUNT_ID) ?: return
        val acc = appState.accounts.firstOrNull { it.id == targetId } ?: return
        showSettings = false
        selectAccount(acc)
    }

    override fun onDestroy() {
        pendingAudioPermissionRequest?.let { runCatching { it.deny() } }
        pendingAudioPermissionRequest = null
        webViewPool.destroyAll()
        super.onDestroy()
    }


    private fun handleToggleNotifications(enabled: Boolean) {
        if (!enabled) {
            updateSettings(appState.settings.copy(notificationsEnabled = false))
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            !SiteNotificationHelper.hasNotificationPermission(this)
        ) {
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            SiteNotificationHelper.ensureChannel(applicationContext, uiLocale())
            updateSettings(appState.settings.copy(notificationsEnabled = true))
        }
    }




    private fun persist(next: PersistedAppState) {
        appState = next
        store.save(next)
    }

    private fun showMessage(msg: String) {
        toastMessage = msg
    }

    private fun updateSettings(next: AppSettings) {
        val previousLocale = uiLocale()
        persist(appState.copy(settings = next))
        webViewPool.updateSettings(next)
        if (previousLocale != uiLocale()) {
            SiteNotificationHelper.ensureChannel(applicationContext, uiLocale())
        }
    }

    private fun selectAccount(account: AccountRecord, reloadIfExisting: Boolean = false) {
        if (appState.activeAccountId != account.id) {
            persist(appState.copy(activeAccountId = account.id))
        }
        webViewPool.showAccount(account, reloadIfExisting = reloadIfExisting)
    }

    private fun mutateAccount(accountId: String, transform: (AccountRecord) -> AccountRecord) {
        val updated = appState.accounts.map { if (it.id == accountId) transform(it) else it }
        persist(appState.copy(accounts = updated))
    }

    private fun saveAccount(
        existing: AccountRecord?,
        siteId: String?,
        alias: String,
        note: String,
        timezone: String?,
        proxyText: String?,
        cookieText: String,
    ): Boolean {
        val normalizedProxy = try {
            AccountProxyManager.normalizeProxyInput(proxyText, uiLocale())
        } catch (e: Exception) {
            showMessage(e.message ?: AppLang.tr(uiLocale(), "代理地址格式无效", "Invalid proxy URL", "프록시 URL 형식이 올바르지 않습니다", "Некорректный URL прокси"))
            return false
        }
        val parsedCookies = if (cookieText.isNotBlank()) {
            try {
                CookieParser.parseCookieInput(cookieText, uiLocale())
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(uiLocale(), "Cookie 格式无效", "Invalid cookie format", "쿠키 형식이 올바르지 않습니다", "Неверный формат Cookie"))
                return false
            }
        } else {
            emptyList()
        }
        val emailHint = CookieParser.extractEmailHint(parsedCookies)
        val expiryMs = CookieParser.summarizeExpiryMs(parsedCookies)
        val proxyChanged = existing != null && (existing.proxyUrl ?: "") != (normalizedProxy ?: "")

        val target: AccountRecord
        if (existing == null) {
            val id = UUID.randomUUID().toString()
            val color = AVATAR_PALETTE[appState.accounts.size % AVATAR_PALETTE.size]
            target = AccountRecord(
                siteId = siteId ?: appState.sites.firstOrNull()?.id,
                id = id,
                alias = alias,
                email = emailHint,
                note = note,
                timezone = timezone,
                proxyUrl = normalizedProxy,
                avatarColor = color,
                cookieExpiryMs = expiryMs,
            )
            persist(
                appState.copy(
                    accounts = appState.accounts + target,
                    activeAccountId = target.id,
                )
            )
        } else {
            target = existing.copy(
                siteId = siteId ?: existing.siteId,
                alias = alias,
                note = note,
                timezone = timezone,
                proxyUrl = normalizedProxy,
                email = emailHint ?: existing.email,
                cookieExpiryMs = expiryMs ?: existing.cookieExpiryMs,
            )
            mutateAccount(existing.id) { target }
        }

        if (parsedCookies.isNotEmpty()) {
            val count = webViewPool.importCookiesToProfile(target, parsedCookies)
            showMessage(
                AppLang.tr(
                    uiLocale(),
                    "已写入 $count 条 Cookie 至「${target.alias}」",
                    "Imported $count cookies into \"${target.alias}\"",
                    "「${target.alias}」 계정에 쿠키 ${count}개를 가져왔습니다",
                    "Импортировано Cookie ($count) в «${target.alias}»",
                )
            )
        }
        selectAccount(target, reloadIfExisting = proxyChanged)
        return true
    }

    private fun deleteAccount(account: AccountRecord) {
        webViewPool.deleteAccountProfile(account)
        val remaining = appState.accounts.filterNot { it.id == account.id }
        val nextActive = if (appState.activeAccountId == account.id) {
            remaining.firstOrNull()?.id
        } else {
            appState.activeAccountId
        }
        persist(appState.copy(accounts = remaining, activeAccountId = nextActive))
        remaining.firstOrNull { it.id == nextActive }?.let { webViewPool.showAccount(it) }
        showMessage(
            AppLang.tr(
                uiLocale(),
                "已删除账号「${account.alias}」及其独立容器",
                "Deleted \"${account.alias}\" and its container",
                "「${account.alias}」 계정과 독립 컨테이너를 삭제했습니다",
                "Аккаунт «${account.alias}» и его контейнер удалены",
            )
        )
    }

    private fun buildBackupPayload(): BackupPayload {
        val cookiesMap = LinkedHashMap<String, List<CookieSpec>>()
        for (acc in appState.accounts) {
            val list = webViewPool.exportCookiesFromProfile(acc)
            if (list.isNotEmpty()) cookiesMap[acc.id] = list
        }
        return BackupPayload(
            version = 1,
            exportedAtMs = System.currentTimeMillis(),
            sites = appState.sites,
            accounts = appState.accounts.map {
                BackupAccountDto(
                    siteId = it.siteId,
                    siteUrl = appState.sites.firstOrNull { site -> site.id == it.siteId }?.homeUrl,
                    id = it.id,
                    alias = it.alias,
                    email = it.email,
                    note = it.note,
                    tags = it.tags,
                    pinned = it.pinned,
                    timezone = it.timezone,
                    proxyUrl = it.proxyUrl,
                    createdAtMs = it.createdAtMs,
                    authState = if (it.authState == "ok") "authenticated" else it.authState,
                )
            },
            accountCookies = cookiesMap,
        )
    }

    private fun mergeImportedPayload(payload: BackupPayload): String {
        val byId = appState.accounts.associateBy { it.id }.toMutableMap()
        var added = 0
        var updated = 0
        var cookieAccounts = 0

        for (dto in payload.accounts) {
            val normAuth = when (dto.authState) {
                "ok", "authenticated" -> "authenticated"
                "logged_out" -> "logged_out"
                else -> "unknown"
            }
            val existing = byId[dto.id]
            val merged = if (existing == null) {
                added += 1
                AccountRecord(
                    siteId = dto.siteId,
                    id = dto.id,
                    alias = dto.alias,
                    email = dto.email,
                    note = dto.note,
                    tags = dto.tags,
                    pinned = dto.pinned,
                    timezone = dto.timezone,
                    proxyUrl = dto.proxyUrl,
                    avatarColor = AVATAR_PALETTE[(byId.size) % AVATAR_PALETTE.size],
                    createdAtMs = dto.createdAtMs,
                    authState = normAuth,
                )
            } else {
                updated += 1
                existing.copy(
                    siteId = dto.siteId ?: existing.siteId,
                    alias = dto.alias,
                    email = dto.email ?: existing.email,
                    note = dto.note.ifBlank { existing.note },
                    tags = dto.tags.ifEmpty { existing.tags },
                    pinned = dto.pinned,
                    timezone = dto.timezone ?: existing.timezone,
                    proxyUrl = dto.proxyUrl ?: existing.proxyUrl,
                    authState = if (normAuth != "unknown") normAuth else existing.authState,
                )
            }
            byId[merged.id] = merged

            val cookies = payload.accountCookies[dto.id].orEmpty()
            if (cookies.isNotEmpty()) {
                val n = webViewPool.importCookiesToProfile(merged, cookies)
                if (n > 0) cookieAccounts += 1
            }
        }

        val finalList = byId.values.toList()
        val nextActiveId = appState.activeAccountId?.takeIf { id -> finalList.any { it.id == id } }
            ?: finalList.firstOrNull()?.id
        persist(
            appState.copy(
                sites = (appState.sites + payload.sites.filter { ps -> appState.sites.none { it.id == ps.id } }),
                accounts = finalList,
                activeAccountId = nextActiveId,
            )
        )
        finalList.firstOrNull { it.id == nextActiveId }?.let { webViewPool.showAccount(it) }
        return AppLang.tr(
            uiLocale(),
            "导入完成：新增 $added、更新 $updated 个账号，恢复 $cookieAccounts 个登录态",
            "Imported: +$added new, $updated updated, $cookieAccounts sessions restored",
            "가져오기 완료: 계정 ${added}개 추가, ${updated}개 갱신, 로그인 상태 ${cookieAccounts}개 복원",
            "Импорт завершён: +$added новых, $updated обновлено, $cookieAccounts сессий восстановлено",
        )
    }

    private fun importBackupFromUri(uri: Uri, passphrase: String) {
        lifecycleScope.launch {
            val locale = uiLocale()
            busyStatus = AppLang.tr(locale, "正在解密备份…", "Decrypting backup…", "백업 복호화 중…", "Расшифровка резервной копии…")
            try {
                val raw = withContext(Dispatchers.IO) {
                    contentResolver.openInputStream(uri)?.use { WebDavSync.readBoundedBytes(it, locale = locale) }
                        ?: throw IllegalStateException(AppLang.tr(locale, "无法读取所选文件", "Cannot read selected file", "선택한 파일을 읽을 수 없습니다", "Не удалось прочитать выбранный файл"))
                }
                val payload = withContext(Dispatchers.Default) {
                    BackupCrypto.decryptEnvelopeBytes(raw, passphrase, locale)
                }
                showMessage(mergeImportedPayload(payload))
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(locale, "导入失败", "Import failed", "가져오기 실패", "Ошибка импорта"))
            } finally {
                busyStatus = null
            }
        }
    }

    private fun exportBackupToUri(uri: Uri, passphrase: String) {
        lifecycleScope.launch {
            val locale = uiLocale()
            busyStatus = AppLang.tr(locale, "正在加密导出…", "Encrypting backup…", "백업 암호화 중…", "Шифрование резервной копии…")
            try {
                val payload = buildBackupPayload()
                val json = withContext(Dispatchers.Default) {
                    BackupCrypto.encryptToJson(payload, passphrase, locale)
                }
                withContext(Dispatchers.IO) {
                    contentResolver.openOutputStream(uri)?.use { out ->
                        out.write(json.toByteArray(Charsets.UTF_8))
                    } ?: throw IllegalStateException(AppLang.tr(locale, "无法写入目标文件", "Cannot write target file", "대상 파일에 쓸 수 없습니다", "Не удалось записать целевой файл"))
                }
                showMessage(
                    AppLang.tr(
                        locale,
                        "已加密导出 ${payload.accounts.size} 个账号",
                        "Exported ${payload.accounts.size} encrypted accounts",
                        "계정 ${payload.accounts.size}개를 암호화하여 내보냈습니다",
                        "Зашифровано и экспортировано аккаунтов: ${payload.accounts.size}",
                    )
                )
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(locale, "导出失败", "Export failed", "내보내기 실패", "Ошибка экспорта"))
            } finally {
                busyStatus = null
            }
        }
    }

    private fun runTestWebDav(cfg: WebDavConfig) {
        lifecycleScope.launch {
            busyStatus = AppLang.tr(uiLocale(), "正在测试 WebDAV 连接…", "Testing WebDAV connection…", "WebDAV 연결 테스트 중…", "Проверка соединения с WebDAV…")
            try {
                showMessage(WebDavSync.testConnection(cfg, uiLocale()))
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(uiLocale(), "连接失败", "Connection failed", "연결 실패", "Ошибка подключения"))
            } finally {
                busyStatus = null
            }
        }
    }

    private fun runPullWebDav(cfg: WebDavConfig, passphrase: String) {
        lifecycleScope.launch {
            val locale = uiLocale()
            busyStatus = AppLang.tr(locale, "正在从 WebDAV 拉取并解密…", "Pulling & decrypting from WebDAV…", "WebDAV에서 다운로드 및 복호화 중…", "Загрузка и расшифровка из WebDAV…")
            try {
                val bytes = WebDavSync.pullBackupBytes(cfg, locale)
                val payload = withContext(Dispatchers.Default) {
                    BackupCrypto.decryptEnvelopeBytes(bytes, passphrase, locale)
                }
                showMessage(mergeImportedPayload(payload))
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(locale, "拉取失败", "Pull failed", "다운로드 실패", "Ошибка загрузки"))
            } finally {
                busyStatus = null
            }
        }
    }

    private fun runPushWebDav(cfg: WebDavConfig, passphrase: String) {
        lifecycleScope.launch {
            val locale = uiLocale()
            busyStatus = AppLang.tr(locale, "正在加密上传到 WebDAV…", "Encrypting & pushing to WebDAV…", "WebDAV에 암호화하여 업로드 중…", "Шифрование и отправка в WebDAV…")
            try {
                val payload = buildBackupPayload()
                val json = withContext(Dispatchers.Default) {
                    BackupCrypto.encryptToJson(payload, passphrase, locale)
                }
                showMessage(WebDavSync.pushBackup(cfg, json, locale))
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(locale, "上传失败", "Push failed", "업로드 실패", "Ошибка отправки"))
            } finally {
                busyStatus = null
            }
        }
    }

    private fun runCheckUpdate(silent: Boolean) {
        lifecycleScope.launch {
            if (!silent) {
                busyStatus = AppLang.tr(uiLocale(), "正在检查 GitHub 最新版本…", "Checking GitHub releases…", "GitHub 릴리스 확인 중…", "Проверка релизов на GitHub…")
            }
            try {
                val info = WebDavSync.fetchLatestRelease(BuildConfig.VERSION_NAME, uiLocale())
                updateInfo = info
                if (info.hasUpdate) {
                    showUpdateDialog = true
                } else if (!silent) {
                    showMessage(
                        AppLang.tr(
                            uiLocale(),
                            "当前已是最新版本（v${BuildConfig.VERSION_NAME}）",
                            "Already up to date (v${BuildConfig.VERSION_NAME})",
                            "최신 버전입니다(v${BuildConfig.VERSION_NAME})",
                            "Установлена последняя версия (v${BuildConfig.VERSION_NAME})",
                        )
                    )
                }
            } catch (e: Exception) {
                if (!silent) {
                    showMessage(e.message ?: AppLang.tr(uiLocale(), "检查更新失败", "Update check failed", "업데이트 확인 실패", "Ошибка проверки обновлений"))
                }
            } finally {
                if (!silent) busyStatus = null
            }
        }
    }

    private fun runInstallUpdate(info: ReleaseUpdateInfo) {
        if (updateDownloadProgress != null) return
        lifecycleScope.launch {
            updateDownloadProgress = 0.02f
            try {
                val apkFile = UpdateInstaller.downloadAndVerifyApk(
                    context = applicationContext,
                    info = info,
                    locale = uiLocale(),
                    onProgress = { pct ->
                        lifecycleScope.launch(Dispatchers.Main) {
                            updateDownloadProgress = pct
                        }
                    },
                )
                if (!isAppForeground) {
                    promptedUnknownSourcesForPending = false
                    pendingInstallApk = apkFile
                    showMessage(
                        AppLang.tr(
                            uiLocale(),
                            "新版 APK 已校验就绪，回到应用将自动安装",
                            "Verified APK ready — return to app to install",
                            "검증된 APK가 준비되었습니다. 앱으로 돌아오면 설치됩니다.",
                            "Проверенный APK готов — вернитесь в приложение для установки",
                        )
                    )
                } else {
                    val outcome = UpdateInstaller.launchApkInstaller(this@MainActivity, apkFile)
                    if (outcome == UpdateInstaller.InstallOutcome.PERMISSION_REQUIRED) {
                        promptedUnknownSourcesForPending = true
                        pendingInstallApk = apkFile
                        showMessage(
                            AppLang.tr(
                                uiLocale(),
                                "请开启「允许来自此来源的应用」，返回后将自动继续安装",
                                "Enable 'Install unknown apps' — returning will resume installation",
                                "「이 출처의 앱 허용」을 켜세요. 돌아오면 설치가 계속됩니다.",
                                "Включите «Установка из неизвестных источников» — после возврата установка продолжится",
                            )
                        )
                        unknownSourcesLauncher.launch(UpdateInstaller.createUnknownSourcesIntent(this@MainActivity))
                    } else {
                        showUpdateDialog = false
                    }
                }
            } catch (e: Exception) {
                showMessage(e.message ?: AppLang.tr(uiLocale(), "应用内更新失败", "In-app update failed", "앱 내 업데이트 실패", "Ошибка обновления в приложении"))
            } finally {
                updateDownloadProgress = null
            }
        }
    }

    private fun openExternalTrustedUrl(url: String) {
        if (!WebDavSync.isTrustedUrl(url)) {
            showMessage(AppLang.tr(uiLocale(), "已拦截不受信任的更新链接", "Blocked untrusted update URL", "신뢰할 수 없는 업데이트 URL을 차단했습니다", "Заблокирован недоверенный URL обновления"))
            return
        }
        try {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        } catch (_: Exception) {
            showMessage(AppLang.tr(uiLocale(), "未找到可用浏览器打开链接", "No browser app found to open link", "링크를 열 브라우저를 찾을 수 없습니다", "Не найден браузер для открытия ссылки"))
        }
    }
}
