package org.siteswitcher.android.data

import org.siteswitcher.android.ui.UiLocale
import org.siteswitcher.android.ui.ZhTw

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNames

val SiteJson = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    prettyPrint = false
    coerceInputValues = true
}


@Serializable
data class SiteRecord(
    val id: String,
    val name: String = "",
    val homeUrl: String = "",
    val allowedHosts: List<String> = emptyList(),
    val color: String = "#3b82f6",
    val userAgent: String? = null,
    val createdAtMs: Long = System.currentTimeMillis(),
)

val DEFAULT_SITES = listOf(
    SiteRecord("preset-github", "GitHub", "https://github.com/", listOf("*.github.com", "*.githubusercontent.com"), "#e8eaed"),
    SiteRecord("preset-chatgpt", "ChatGPT", "https://chatgpt.com/", listOf("*.openai.com", "auth.openai.com"), "#10a37f"),
    SiteRecord("preset-claude", "Claude", "https://claude.ai/", listOf("*.claude.ai", "*.anthropic.com"), "#d97757"),
    SiteRecord("preset-gemini", "Gemini", "https://gemini.google.com/", listOf("*.google.com"), "#4285f4"),
    SiteRecord("preset-x", "X", "https://x.com/", listOf("*.x.com", "*.twitter.com"), "#e8eaed"),
    SiteRecord("preset-reddit", "Reddit", "https://www.reddit.com/", listOf("*.reddit.com"), "#ff4500"),
    SiteRecord("preset-gmail", "Gmail", "https://mail.google.com/", listOf("*.google.com"), "#ea4335"),
    SiteRecord("preset-whatsapp", "WhatsApp Web", "https://web.whatsapp.com/", listOf("*.whatsapp.com", "*.whatsapp.net"), "#25d366"),
)

@Serializable
data class AccountRecord(
    val siteId: String? = null,
    val id: String,
    val alias: String,
    val email: String? = null,
    val note: String = "",
    val tags: List<String> = emptyList(),
    val pinned: Boolean = false,
    val timezone: String? = null,
    val proxyUrl: String? = null,
    val avatarColor: String = "#0064E0",
    val createdAtMs: Long = System.currentTimeMillis(),
    val authState: String = "unknown", // "authenticated" | "ok" | "logged_out" | "unknown"
    val cookieExpiryMs: Long? = null,
) {
    /** Stable, filesystem-safe AndroidX WebView ProfileStore key */
    fun profileName(): String {
        val clean = id.replace(Regex("[^a-zA-Z0-9_-]"), "_")
        return "site_acc_$clean"
    }
}

@OptIn(ExperimentalSerializationApi::class)
@Serializable
data class CookieSpec(
    val name: String,
    val value: String,
    val domain: String = ".example.com",
    val path: String = "/",
    val secure: Boolean = true,
    val httpOnly: Boolean = false,
    val sameSite: String? = null,
    val expirationDate: Double? = null,
    val hostOnly: Boolean? = null,
    val session: Boolean? = null,
)

@Serializable
data class BackupSummary(
    val accountCount: Int = 0,
    val cookieAccountCount: Int = 0,
)

@Serializable
data class BackupEnvelope(
    val format: String = BackupCrypto.BACKUP_FORMAT,
    val version: Int = 1,
    val kdf: String = "pbkdf2-sha256",
    val iterations: Int = BackupCrypto.PBKDF2_ITERATIONS,
    val cipher: String = "AES-256-GCM",
    val salt: String,
    val iv: String,
    val tag: String,
    val ciphertext: String,
    val exportedAtMs: Long = System.currentTimeMillis(),
    val summary: BackupSummary = BackupSummary(),
)

/**
 * Mirrors desktop BackupPayload (camelCase). Desktop-only collections
 * (groupChats / externalAgents / skills / plugins) are preserved as raw JSON
 * elements when present or ignored safely on Android.
 */
@Serializable
data class BackupPayload(
    val version: Int = 1,
    val exportedAtMs: Long = System.currentTimeMillis(),
    val sites: List<SiteRecord> = emptyList(),
    val accounts: List<BackupAccountDto> = emptyList(),
    val accountCookies: Map<String, List<CookieSpec>> = emptyMap(),
)

@Serializable
data class BackupAccountDto(
    val siteId: String? = null,
    val id: String,
    val alias: String,
    val email: String? = null,
    val note: String = "",
    val tags: List<String> = emptyList(),
    val pinned: Boolean = false,
    val timezone: String? = null,
    val proxyUrl: String? = null,
    val createdAtMs: Long = System.currentTimeMillis(),
    val authState: String = "unknown",
    val siteUrl: String? = null,
)

@Serializable
data class WebDavConfig(
    val url: String = "",
    val username: String = "",
    val password: String = "",
    val filename: String = "site-switcher-sync.sitebackup",
)

@Serializable
data class AppSettings(
    val maxWarmWebViews: Int = 4,
    val desktopUserAgent: Boolean = false,
    val showBottomAccountBar: Boolean = false,
    val darkMode: String = "system", // "system" | "light" | "dark"
    val language: String = "system", // "system" | "es-ES" | "en-US" | "zh-CN" | "zh-TW" | "ko-KR" | "ru-RU" | "id-ID"
    val notificationsEnabled: Boolean = true,
    val autoCheckUpdates: Boolean = true,
    val webDav: WebDavConfig = WebDavConfig(),
)


@Serializable
data class PersistedAppState(
    val activeAccountId: String? = null,
    val sites: List<SiteRecord> = DEFAULT_SITES,
    val accounts: List<AccountRecord> = emptyList(),
    val settings: AppSettings = AppSettings(),
)

data class ReleaseUpdateInfo(
    val tagName: String,
    val version: String,
    val releaseNotesZh: String,
    val releaseNotesEn: String,
    val htmlUrl: String,
    val apkDownloadUrl: String?,
    val apkSha256: String?,
    val apkSha256Url: String?,
    val apkSizeBytes: Long = 0L,
    val hasUpdate: Boolean,
    val releaseNotesId: String = "",
) {
    fun notesFor(isEn: Boolean): String =
        if (isEn) releaseNotesEn.ifBlank { releaseNotesZh } else releaseNotesZh.ifBlank { releaseNotesEn }

    /** Chinese notes for Chinese UIs (converted for zh-TW), Indonesian notes when present for id-ID, English otherwise. */
    fun notesFor(locale: UiLocale): String = when (locale) {
        UiLocale.CHINESE -> notesFor(isEn = false)
        UiLocale.TRADITIONAL_CHINESE -> ZhTw.convert(notesFor(isEn = false))
        UiLocale.INDONESIAN -> releaseNotesId.ifBlank { notesFor(isEn = true) }
        else -> notesFor(isEn = true)
    }
}

@Serializable
internal data class GitHubReleaseDto(
    @SerialName("tag_name") val tagName: String = "",
    val body: String = "",
    @SerialName("html_url") val htmlUrl: String = "",
    val assets: List<GitHubAssetDto> = emptyList(),
)

@Serializable
internal data class GitHubAssetDto(
    val name: String = "",
    val size: Long = 0L,
    val digest: String? = null,
    @SerialName("browser_download_url") val browserDownloadUrl: String = "",
)
