package org.siteswitcher.android.webview

import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.siteswitcher.android.data.SiteJson
import java.lang.ref.WeakReference

/**
 * Puente JS solo para descargas (blob/data/https) en las páginas del sitio.
 * Sin scraping de cuota, estado ni auto-aprobación.
 */
class SiteJsBridge(
    webView: WebView,
    private val onDownloadChunk: (transferId: String, base64Chunk: String) -> Unit = { _, _ -> },
    private val onDownloadEnd: (transferId: String, fileName: String?, mimeType: String?) -> Unit = { _, _, _ -> },
    private val onDownloadError: (transferId: String, message: String?) -> Unit = { _, _ -> },
    private val onDownloadRequest: (url: String, fileName: String?, mimeType: String?) -> Unit = { _, _, _ -> },
) {
    companion object {
        const val WEB_MESSAGE_OBJ = "SiteAndroidBridge"
        const val LEGACY_JS_OBJ = "SiteAndroid"
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val webViewRef = WeakReference(webView)

    fun attachTo(wv: WebView) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(wv, WEB_MESSAGE_OBJ, setOf("*")) { _, message, sourceOrigin, isMainFrame, _ ->
                if (!isMainFrame) return@addWebMessageListener
                if (sourceOrigin.scheme != "https" && sourceOrigin.scheme != "http") return@addWebMessageListener
                val raw = message.data ?: return@addWebMessageListener
                if (raw.length > 700_000) return@addWebMessageListener
                handleMessageJson(raw)
            }
        } else {
            wv.addJavascriptInterface(this, LEGACY_JS_OBJ)
        }
    }

    private fun handleMessageJson(raw: String) {
        try {
            val obj = SiteJson.parseToJsonElement(raw).jsonObject
            when (obj["type"]?.jsonPrimitive?.content) {
                "download_chunk" -> {
                    val transferId = obj["transferId"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
                    val chunk = obj["chunk"]?.jsonPrimitive?.contentOrNull.orEmpty()
                    if (transferId.isNotEmpty() && chunk.isNotEmpty()) onDownloadChunk(transferId, chunk)
                }
                "download_end" -> {
                    val transferId = obj["transferId"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
                    if (transferId.isNotEmpty()) {
                        onDownloadEnd(transferId, obj["fileName"]?.jsonPrimitive?.contentOrNull, obj["mimeType"]?.jsonPrimitive?.contentOrNull)
                    }
                }
                "download_error" -> {
                    val transferId = obj["transferId"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
                    if (transferId.isNotEmpty()) onDownloadError(transferId, obj["message"]?.jsonPrimitive?.contentOrNull)
                }
                "download_request" -> {
                    val url = obj["url"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
                    val fileName = obj["fileName"]?.jsonPrimitive?.contentOrNull?.trim()?.take(160)
                    val mimeType = obj["mimeType"]?.jsonPrimitive?.contentOrNull?.trim()?.take(120)
                    if (url.startsWith("blob:") || url.startsWith("data:") || url.startsWith("https://")) {
                        mainHandler.post { onDownloadRequest(url, fileName, mimeType) }
                    }
                }
            }
        } catch (_: Exception) {
            return
        }
    }

    private fun runIfHttps(block: () -> Unit) {
        mainHandler.post {
            val wv = webViewRef.get() ?: return@post
            val uri = try { Uri.parse(wv.url ?: "") } catch (_: Exception) { return@post }
            if (uri.scheme == "https" || uri.scheme == "http") block()
        }
    }

    @JavascriptInterface
    fun reportDownloadChunk(transferId: String, base64Chunk: String) {
        if (transferId.isBlank() || base64Chunk.isBlank() || base64Chunk.length > 680_000) return
        runIfHttps { onDownloadChunk(transferId, base64Chunk) }
    }

    @JavascriptInterface
    fun reportDownloadEnd(transferId: String, fileName: String?, mimeType: String?) {
        if (transferId.isBlank()) return
        runIfHttps { onDownloadEnd(transferId, fileName, mimeType) }
    }

    @JavascriptInterface
    fun reportDownloadError(transferId: String, message: String?) {
        if (transferId.isBlank()) return
        runIfHttps { onDownloadError(transferId, message) }
    }

    @JavascriptInterface
    fun reportDownloadRequest(url: String, fileName: String?, mimeType: String?) {
        val cleanUrl = url.trim()
        if (!cleanUrl.startsWith("blob:") && !cleanUrl.startsWith("data:") && !cleanUrl.startsWith("https://")) return
        runIfHttps { onDownloadRequest(cleanUrl, fileName?.trim()?.take(160), mimeType?.trim()?.take(120)) }
    }
}
