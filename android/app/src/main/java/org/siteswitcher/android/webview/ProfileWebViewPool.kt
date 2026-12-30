package org.siteswitcher.android.webview

import android.annotation.SuppressLint
import android.app.Dialog
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.webkit.Profile
import androidx.webkit.ProfileStore
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonPrimitive
import org.siteswitcher.android.data.AccountRecord
import org.siteswitcher.android.data.SiteRecord
import org.siteswitcher.android.data.AppSettings
import org.siteswitcher.android.data.CookieParser
import org.siteswitcher.android.data.CookieSpec
import org.siteswitcher.android.data.SiteJson
import org.siteswitcher.android.net.AccountProxyManager
import org.siteswitcher.android.ui.AppLang
import org.siteswitcher.android.ui.UiLocale

/**
 * Manages isolated multi-account WebViews backed by AndroidX WebKit `ProfileStore`,
 * with an LRU hot-swap pool so switching between active accounts is instantaneous.
 */
class ProfileWebViewPool(
    private val context: Context,
    private val getLatestAccount: (String) -> AccountRecord? = { null },
    private val getSite: (String?) -> SiteRecord? = { null },
    private val onFileChooserRequest: (
        callback: ValueCallback<Array<Uri>>,
        params: WebChromeClient.FileChooserParams,
    ) -> Unit,
    private val onAudioPermissionRequest: (request: PermissionRequest) -> Unit = { it.deny() },
    private val onAudioPermissionCanceled: (request: PermissionRequest) -> Unit = {},
    private val onPageProgress: (accountId: String, progress: Int) -> Unit,
    private val onDownloadProgress: (DownloadProgressState?) -> Unit = {},
    private val onToast: (String) -> Unit,
) {
    companion object {
        const val SITE_HOME_URL = "about:blank"
        private const val DESKTOP_CHROME_UA =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36"
    }

    val isMultiProfileSupported: Boolean =
        WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    private val proxyManager = AccountProxyManager()
    private val downloadHelper = MediaDownloadHelper(context, proxyManager, onDownloadProgress)

    private fun uiLocale(): UiLocale = AppLang.resolve(currentSettings.language)

    val systemWebViewVersion: String
        get() = WebViewCompat.getCurrentWebViewPackage(context)?.versionName
            ?: AppLang.tr(uiLocale(), "未知", "Unknown", "알 수 없음", "Неизвестно")

    // Fallback cookie vault when system WebView < 119 lacks native MULTI_PROFILE
    private val fallbackCookiesByAccount = HashMap<String, List<CookieSpec>>()
    private val activePopupDialogs = LinkedHashSet<Dialog>()
    private val recentDownloadUrls = HashMap<String, Long>()
    private var switchGeneration = 0L
    private val mainHandler = Handler(Looper.getMainLooper())
    private var injectGeneration = 0L

    private val hostContainer = FrameLayout(context).apply {
        layoutParams = FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.MATCH_PARENT,
        )
    }

    // LinkedHashMap in access-order gives clean LRU eviction
    private val warmViews = LinkedHashMap<String, WebView>(8, 0.75f, true)
    private var activeAccountId: String? = null
    private var currentSettings: AppSettings = AppSettings()
    private val bridgeScript: String by lazy {
        context.assets.open("site_bridge.js").bufferedReader().use { it.readText() }
    }

    fun containerView(): FrameLayout = hostContainer

    fun homeUrlFor(account: AccountRecord): String {
        val home = getSite(account.siteId)?.homeUrl?.trim().orEmpty()
        return if (home.startsWith("https://") || home.startsWith("http://")) home else SITE_HOME_URL
    }

    private fun hostMatchesPattern(host: String, pattern: String): Boolean {
        val h = host.lowercase()
        val p = pattern.trim().lowercase()
        if (p == "*") return true
        if (p.startsWith("*.")) {
            val suffix = p.removePrefix("*.")
            return h == suffix || h.endsWith(".$suffix")
        }
        return h == p
    }

    /** True si el host pertenece al sitio de la cuenta (home o allowedHosts). */
    fun isSiteHost(account: AccountRecord?, host: String): Boolean {
        val site = getSite(account?.siteId) ?: return false
        if (site.allowedHosts.isEmpty()) return true
        val homeHost = try { Uri.parse(site.homeUrl).host?.lowercase() } catch (_: Exception) { null }
        if (homeHost != null && (hostMatchesPattern(host, homeHost) || hostMatchesPattern(host, "*.$homeHost"))) return true
        return site.allowedHosts.any { hostMatchesPattern(host, it) }
    }

    fun updateSettings(settings: AppSettings) {
        val uaChanged = currentSettings.desktopUserAgent != settings.desktopUserAgent
        val darkChanged = currentSettings.darkMode != settings.darkMode
        currentSettings = settings
        val dark = isDarkModeEnabled()
        hostContainer.setBackgroundColor(if (dark) Color.parseColor("#141518") else Color.parseColor("#FAF8F4"))
        for ((_, wv) in warmViews) {
            if (darkChanged) {
                applyDarkMode(wv, dark)
            }
            if (uaChanged) {
                applyUserAgent(wv, settings.desktopUserAgent)
                wv.reload()
            }
        }
        evictExcessWarmViews()
    }

    private fun isDarkModeEnabled(): Boolean = when (currentSettings.darkMode) {
        "dark" -> true
        "light" -> false
        else -> (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    }

    @Suppress("DEPRECATION")
    private fun applyDarkMode(wv: WebView, dark: Boolean) {
        wv.setBackgroundColor(if (dark) Color.parseColor("#141518") else Color.parseColor("#FAF8F4"))
        runCatching {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
                WebSettingsCompat.setAlgorithmicDarkeningAllowed(wv.settings, dark)
            } else if (WebViewFeature.isFeatureSupported(WebViewFeature.FORCE_DARK)) {
                WebSettingsCompat.setForceDark(
                    wv.settings,
                    if (dark) WebSettingsCompat.FORCE_DARK_ON else WebSettingsCompat.FORCE_DARK_OFF,
                )
            }
        }
        wv.evaluateJavascript(
            "window.__siteDarkModeEnabled = $dark; if (typeof window.__siteApplyDarkTheme === 'function') { window.__siteApplyDarkTheme($dark); }",
            null,
        )
    }

    fun showAccount(account: AccountRecord, reloadIfExisting: Boolean = false) {
        val prevId = activeAccountId
        if (prevId != account.id) {
            ++injectGeneration
        }
        if (!isMultiProfileSupported && prevId != account.id) {
            // Snapshot previous account's cookies (if any) and swap global CookieManager asynchronously
            // INSIDE removeAllCookies callback (also handles prevId == null on fresh import/delete).
            if (prevId != null) {
                val prevStub = AccountRecord(id = prevId, alias = "")
                fallbackCookiesByAccount[prevId] = exportCookiesFromProfile(prevStub)
                destroyWebView(prevId)
            }
            destroyWebView(account.id)
            activeAccountId = account.id
            val gen = ++switchGeneration
            val cm = CookieManager.getInstance()
            WebStorage.getInstance().deleteAllData()
            cm.removeAllCookies {
                if (gen != switchGeneration || activeAccountId != account.id) return@removeAllCookies
                val saved = fallbackCookiesByAccount[account.id].orEmpty()
                for (c in saved) {
                    val (url, header) = CookieParser.toSetCookiePair(c) ?: continue
                    cm.setCookie(url, header)
                }
                cm.flush()
                proxyManager.applyProxy(account.proxyUrl, uiLocale()) { ok, warning ->
                    if (!warning.isNullOrBlank()) onToast(warning)
                    if (!ok && !account.proxyUrl.isNullOrBlank()) return@applyProxy
                    if (gen != switchGeneration || activeAccountId != account.id) return@applyProxy
                    mountAndShowAccountView(account, reloadIfExisting)
                }
            }
            return
        }

        activeAccountId = account.id
        val gen = ++switchGeneration
        proxyManager.applyProxy(account.proxyUrl, uiLocale()) { ok, warning ->
            if (!warning.isNullOrBlank()) onToast(warning)
            if (!ok && !account.proxyUrl.isNullOrBlank()) return@applyProxy
            if (gen != switchGeneration || activeAccountId != account.id) return@applyProxy
            mountAndShowAccountView(account, reloadIfExisting)
        }
    }

    private fun mountAndShowAccountView(account: AccountRecord, reloadIfExisting: Boolean = false) {
        val existed = warmViews.containsKey(account.id)
        val target = warmViews[account.id] ?: createWebViewForAccount(account).also { wv ->
            warmViews[account.id] = wv
            hostContainer.addView(
                wv,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            wv.loadUrl(homeUrlFor(account))
        }
        if (existed && reloadIfExisting) {
            target.reload()
        }

        for ((id, wv) in warmViews) {
            if (id == account.id) {
                wv.visibility = View.VISIBLE
                wv.onResume()
            } else {
                wv.visibility = View.GONE
                wv.onPause()
            }
        }
        evictExcessWarmViews()
    }



   

   


    fun reloadActive() {
        activeWebView()?.reload()
    }

    fun goHomeActive() {
        activeWebView()?.loadUrl(homeUrlFor(getLatestAccount(activeAccountId ?: "") ?: return))
    }

    fun canActiveGoBack(): Boolean = activeWebView()?.canGoBack() == true

    fun goBackActive(): Boolean {
        val wv = activeWebView() ?: return false
        if (wv.canGoBack()) {
            wv.goBack()
            return true
        }
        return false
    }

    fun activeWebView(): WebView? = activeAccountId?.let { warmViews[it] }

    fun importCookiesToProfile(account: AccountRecord, cookies: List<CookieSpec>): Int {
        if (!isMultiProfileSupported) {
            fallbackCookiesByAccount[account.id] = cookies
            if (activeAccountId != account.id) {
                return cookies.count { CookieParser.toSetCookiePair(it) != null }
            }
        }
        val cm = cookieManagerFor(account)
        cm.setAcceptCookie(true)
        var written = 0
        for (c in cookies) {
            val (url, header) = CookieParser.toSetCookiePair(c) ?: continue
            cm.setCookie(url, header)
            written += 1
        }
        cm.flush()
        warmViews[account.id]?.reload()
        return written
    }

    fun exportCookiesFromProfile(account: AccountRecord): List<CookieSpec> {
        if (!isMultiProfileSupported && activeAccountId != account.id) {
            return fallbackCookiesByAccount[account.id].orEmpty()
        }
        val cm = cookieManagerFor(account)
        val dedup = LinkedHashMap<String, CookieSpec>()
        val seenMetaNames = HashSet<String>()
        for (url in CookieParser.EXPORT_URLS) {
            val host = Uri.parse(url).host ?: continue
            val domain = if (host.startsWith("www.")) ".${host.removePrefix("www.")}" else ".$host"
            val header = cm.getCookie(url) ?: continue
            for (spec in CookieParser.fromCookieHeaderForDomain(header, domain)) {
                if (domain == ".meta.com") {
                    seenMetaNames.add(spec.name)
                } else if (domain == ".auth.meta.com" && seenMetaNames.contains(spec.name)) {
                    continue
                }
                dedup["${spec.domain}|${spec.name}"] = spec
            }
        }
        return dedup.values.toList()
    }

    fun clearAccountSession(account: AccountRecord) {
        if (!isMultiProfileSupported) {
            fallbackCookiesByAccount.remove(account.id)
            destroyWebView(account.id)
            if (activeAccountId == account.id) {
                val cm = CookieManager.getInstance()
                WebStorage.getInstance().deleteAllData()
                cm.removeAllCookies {
                    cm.flush()
                    if (activeAccountId == account.id) {
                        mountAndShowAccountView(account)
                    }
                }
            }
            return
        }
        val profile = ProfileStore.getInstance().getOrCreateProfile(account.profileName())
        profile.webStorage.deleteAllData()
        val cm = profile.cookieManager
        cm.removeAllCookies {
            cm.flush()
            destroyWebView(account.id)
            if (activeAccountId == account.id) {
                mountAndShowAccountView(account)
            }
        }
    }

    fun deleteAccountProfile(account: AccountRecord) {
        destroyWebView(account.id)
        val wasActive = activeAccountId == account.id
        if (wasActive) activeAccountId = null
        fallbackCookiesByAccount.remove(account.id)
        if (isMultiProfileSupported) {
            try {
                ProfileStore.getInstance().deleteProfile(account.profileName())
            } catch (_: Exception) {
                // Profile may not exist yet on disk
            }
        } else if (wasActive) {
            val cm = CookieManager.getInstance()
            WebStorage.getInstance().deleteAllData()
            cm.removeAllCookies(null)
            cm.flush()
        }
    }

    fun destroyAll() {
        injectGeneration += 1
        mainHandler.removeCallbacksAndMessages(null)
        downloadHelper.cancelAll()
        proxyManager.shutdown()
        for (dlg in activePopupDialogs.toList()) {
            try {
                dlg.dismiss()
            } catch (_: Exception) {
            }
        }
        activePopupDialogs.clear()
        val ids = warmViews.keys.toList()
        for (id in ids) destroyWebView(id)
        activeAccountId = null
    }

    private fun cookieManagerFor(account: AccountRecord): CookieManager {
        if (isMultiProfileSupported) {
            val profile: Profile = ProfileStore.getInstance().getOrCreateProfile(account.profileName())
            return profile.cookieManager
        }
        return CookieManager.getInstance()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun createWebViewForAccount(account: AccountRecord): WebView {
        val wv = WebView(context)
        if (isMultiProfileSupported) {
            ProfileStore.getInstance().getOrCreateProfile(account.profileName())
            WebViewCompat.setProfile(wv, account.profileName())
        }

        configureWebViewSettings(wv, currentSettings.desktopUserAgent)

        val cm = cookieManagerFor(account)
        cm.setAcceptCookie(true)
        cm.setAcceptThirdPartyCookies(wv, true)

        SiteJsBridge(
            webView = wv,
            onDownloadChunk = { transferId, chunk ->
                downloadHelper.appendBlobChunk(transferId, chunk)
            },
            onDownloadEnd = { transferId, fileName, mimeType ->
                downloadHelper.finishBlobTransfer(transferId, fileName, mimeType, uiLocale(), onToast)
            },
            onDownloadError = { transferId, msg ->
                downloadHelper.failBlobTransfer(transferId, msg, uiLocale(), onToast)
            },
            onDownloadRequest = { url, fileName, mimeType ->
                val cd = fileName?.takeIf { it.isNotBlank() }?.let {
                    val safe = MediaDownloadHelper.sanitizeFileName(it)
                    "attachment; filename=\"$safe\""
                }
                enqueueDownload(wv, account, url, wv.settings.userAgentString, cd, mimeType)
            },
        ).attachTo(wv)

        wv.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                val req = request ?: return false
                // Never block subframe (iframe) navigations such as embedded Site Spaces or sandboxed previews
                if (!req.isForMainFrame) {
                    return false
                }
                val uri = req.url ?: return false
                val scheme = uri.scheme?.lowercase() ?: ""
                if (scheme == "http" || scheme == "https" || scheme == "about") {
                    return false
                }
                // Route blob:/data: link navigations directly into MediaDownloadHelper instead of swallowing them
                if (scheme == "blob" || scheme == "data") {
                    val target = view ?: wv
                    enqueueDownload(target, account, uri.toString(), target.settings.userAgentString, null, null)
                    return true
                }
                // Only allow explicit user-gesture mailto: links; block arbitrary intent:// / tel: / custom schemes
                if (req.hasGesture() && scheme == "mailto") {
                    return try {
                        context.startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                        true
                    } catch (_: Exception) {
                        true
                    }
                }
                return true
            }

            override fun onPageFinished(view: WebView?, url: String?) {
                super.onPageFinished(view, url)
                val target = view ?: return
                if (url != null && url.startsWith("https://")) {
                    val host = Uri.parse(url).host?.lowercase() ?: ""
                    if (host.isNotEmpty()) {
                        val fresh = getLatestAccount(account.id) ?: account
                        injectTimezoneAndBridge(target, fresh)
                    }
                }
            }
        }

        wv.webChromeClient = object : WebChromeClient() {
            override fun onProgressChanged(view: WebView?, newProgress: Int) {
                onPageProgress(account.id, newProgress)
            }

            override fun onShowFileChooser(
                webView: WebView?,
                filePathCallback: ValueCallback<Array<Uri>>,
                fileChooserParams: FileChooserParams,
            ): Boolean {
                onFileChooserRequest(filePathCallback, fileChooserParams)
                return true
            }

            override fun onPermissionRequest(request: PermissionRequest?) {
                val req = request ?: return
                val origin = req.origin
                val host = origin?.host?.lowercase() ?: ""
                val isSiteOrigin = origin?.scheme == "https" && isSiteHost(account, host)
                val wantsAudio = req.resources?.contains(PermissionRequest.RESOURCE_AUDIO_CAPTURE) == true
                if (!isSiteOrigin || !wantsAudio) {
                    runCatching { req.deny() }
                    return
                }
                mainHandler.post { onAudioPermissionRequest(req) }
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest?) {
                val req = request ?: return
                mainHandler.post { onAudioPermissionCanceled(req) }
            }

            override fun onCreateWindow(
                view: WebView?,
                isDialog: Boolean,
                isUserGesture: Boolean,
                resultMsg: Message?,
            ): Boolean {
                val transport = resultMsg?.obj as? WebView.WebViewTransport ?: return false
                val popup = createOAuthPopupWebView(account, view ?: wv)
                transport.webView = popup
                resultMsg.sendToTarget()
                return true
            }
        }

        wv.setDownloadListener { url, userAgent, contentDisposition, mimetype, _ ->
            enqueueDownload(wv, account, url, userAgent, contentDisposition, mimetype)
        }

        return wv
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun createOAuthPopupWebView(account: AccountRecord, hostWebView: WebView): WebView {
        val dialog = Dialog(context, android.R.style.Theme_DeviceDefault_Light_NoActionBar_Fullscreen)
        val popup = WebView(context)
        if (isMultiProfileSupported) {
            ProfileStore.getInstance().getOrCreateProfile(account.profileName())
            WebViewCompat.setProfile(popup, account.profileName())
        }
        configureWebViewSettings(popup, currentSettings.desktopUserAgent)
        val cm = cookieManagerFor(account)
        cm.setAcceptCookie(true)
        cm.setAcceptThirdPartyCookies(popup, true)

        popup.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                val req = request ?: return false
                if (!req.isForMainFrame) return false
                val uri = req.url ?: return false
                val host = uri.host?.lowercase() ?: ""
                val path = uri.path?.lowercase() ?: ""
                val isSiteSpaceOrApp = uri.scheme == "https" &&
                    isSiteHost(account, host) &&
                    !path.startsWith("/login") &&
                    !path.startsWith("/auth") &&
                    !path.startsWith("/oauth") &&
                    !path.startsWith("/api/auth") &&
                    !path.contains("/callback")
                if (isSiteSpaceOrApp) {
                    hostWebView.loadUrl(uri.toString())
                    runCatching { dialog.dismiss() }
                    return true
                }
                return false
            }
        }
        popup.webChromeClient = object : WebChromeClient() {
            override fun onCloseWindow(window: WebView?) {
                dialog.dismiss()
                popup.destroy()
            }
        }
        popup.setDownloadListener { url, userAgent, contentDisposition, mimetype, _ ->
            enqueueDownload(hostWebView, account, url, userAgent, contentDisposition, mimetype)
            runCatching { dialog.dismiss() }
        }
        dialog.setContentView(popup)
        activePopupDialogs.add(dialog)
        dialog.setOnDismissListener {
            activePopupDialogs.remove(dialog)
            try {
                popup.stopLoading()
                popup.destroy()
            } catch (_: Exception) {
            }
        }
        dialog.show()
        return popup
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebViewSettings(wv: WebView, desktopUa: Boolean) {
        wv.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            databaseEnabled = true
            setSupportMultipleWindows(true)
            javaScriptCanOpenWindowsAutomatically = true
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            mediaPlaybackRequiresUserGesture = false
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = false
            displayZoomControls = false
        }
        applyUserAgent(wv, desktopUa)
        applyDarkMode(wv, isDarkModeEnabled())
    }

    private fun applyUserAgent(wv: WebView, desktopUa: Boolean) {
        if (desktopUa) {
            wv.settings.userAgentString = DESKTOP_CHROME_UA
        } else {
            val defaultUa = WebSettings.getDefaultUserAgent(context)
            // Remove `; wv` token so Meta / Google OAuth does not reject Android WebView sign-in
            wv.settings.userAgentString = defaultUa.replace("; wv)", ")").replace("Version/4.0 ", "")
        }
    }

    private fun injectTimezoneAndBridge(wv: WebView, account: AccountRecord) {
        applyDarkMode(wv, isDarkModeEnabled())
        val tz = account.timezone?.trim().orEmpty()
        if (tz.isNotEmpty() && tz.matches(Regex("^[A-Za-z0-9_+\\-/]{1,64}$"))) {
            val tzJs = """
                (function(){
                  try {
                    const orig = Intl.DateTimeFormat.prototype.resolvedOptions;
                    Intl.DateTimeFormat.prototype.resolvedOptions = function() {
                      const r = orig.apply(this, arguments);
                      r.timeZone = "$tz";
                      return r;
                    };
                  } catch(_) {}
                })();
            """.trimIndent()
            wv.evaluateJavascript(tzJs, null)
        }
        wv.evaluateJavascript(bridgeScript, null)
    }


    private fun enqueueDownload(
        wv: WebView,
        account: AccountRecord,
        url: String,
        userAgent: String,
        contentDisposition: String?,
        mimetype: String?,
    ) {
        val now = System.currentTimeMillis()
        recentDownloadUrls.entries.removeAll { now - it.value > 5_000L }
        val prevAt = recentDownloadUrls[url]
        if (prevAt != null && now - prevAt < 2_500L) {
            return
        }
        recentDownloadUrls[url] = now

        val fresh = getLatestAccount(account.id) ?: account
        val locale = uiLocale()
        when {
            url.startsWith("https://") -> {
                val cm = cookieManagerFor(fresh)
                downloadHelper.downloadHttpsUrl(
                    url = url,
                    proxyUrl = fresh.proxyUrl,
                    cookieProvider = { targetUrl -> cm.getCookie(targetUrl) },
                    userAgent = userAgent,
                    contentDisposition = contentDisposition,
                    declaredMime = mimetype,
                    locale = locale,
                    onToast = onToast,
                )
            }
            url.startsWith("blob:") || url.startsWith("data:") -> {
                val pageUri = runCatching { Uri.parse(wv.url ?: "") }.getOrNull()
                val pageHost = pageUri?.host?.lowercase() ?: ""
                if (pageUri?.scheme != "https" || !isSiteHost(fresh, pageHost)) {
                    onToast(
                        AppLang.tr(
                            locale,
                            "仅支持在站点页面内保存媒体文件",
                            "Blob downloads are only supported on site pages",
                            "사이트 페이지에서만 미디어 저장이 지원됩니다",
                            "Сохранение blob-файлов поддерживается только на страницах сайта",
                        )
                    )
                    return
                }
                val suggestedName = MediaDownloadHelper.parseFilenameFromContentDisposition(contentDisposition)
                val transferId = downloadHelper.registerBlobTransfer(suggestedName, mimetype, locale, onToast)
                val argsJson = listOf(
                    JsonPrimitive(transferId).toString(),
                    JsonPrimitive(url).toString(),
                    JsonPrimitive(suggestedName ?: "").toString(),
                    JsonPrimitive(mimetype ?: "").toString(),
                ).joinToString(", ")
                val js = """
                    (function(){
                      if (typeof window.__siteExportBlobDownload === "function") {
                        window.__siteExportBlobDownload($argsJson);
                      } else if (window.SiteAndroidBridge && typeof window.SiteAndroidBridge.postMessage === "function") {
                        window.SiteAndroidBridge.postMessage(JSON.stringify({ type: "download_error", transferId: ${JsonPrimitive(transferId)}, message: "Page bridge not ready, please retry" }));
                      } else if (window.SiteAndroid && typeof window.SiteAndroid.reportDownloadError === "function") {
                        window.SiteAndroid.reportDownloadError(${JsonPrimitive(transferId)}, "Page bridge not ready, please retry");
                      }
                    })();
                """.trimIndent()
                wv.evaluateJavascript(js, null)
            }
            else -> {
                onToast(
                    AppLang.tr(
                        locale,
                        "不支持下载该链接类型",
                        "Unsupported download link scheme",
                        "지원되지 않는 다운로드 링크 형식입니다",
                        "Неподдерживаемый тип ссылки для скачивания",
                    )
                )
            }
        }
    }

    private fun evictExcessWarmViews() {
        val limit = currentSettings.maxWarmWebViews.coerceIn(1, 8)
        while (warmViews.size > limit) {
            val victimId = warmViews.keys.firstOrNull { it != activeAccountId } ?: break
            destroyWebView(victimId)
        }
    }

    private fun destroyWebView(accountId: String) {
        val wv = warmViews.remove(accountId) ?: return
        try {
            wv.onPause()
            wv.stopLoading()
            hostContainer.removeView(wv)
            if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
                WebViewCompat.removeWebMessageListener(wv, SiteJsBridge.WEB_MESSAGE_OBJ)
            } else {
                wv.removeJavascriptInterface(SiteJsBridge.LEGACY_JS_OBJ)
            }
            wv.destroy()
        } catch (_: Exception) {
        }
    }
}
