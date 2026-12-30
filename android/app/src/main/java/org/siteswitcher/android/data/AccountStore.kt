package org.siteswitcher.android.data

import android.content.Context
import java.io.File

/**
 * Atomic local JSON persistence inside app-private filesDir (`allowBackup=false`).
 */
class AccountStore(context: Context) {
    private val stateFile = File(context.filesDir, "site_switcher_android_v1.json")
    private val tmpFile = File(context.filesDir, "site_switcher_android_v1.json.tmp")

    @Synchronized
    fun load(): PersistedAppState {
        if (!stateFile.exists()) return PersistedAppState()
        return try {
            val raw = stateFile.readText(Charsets.UTF_8)
            SiteJson.decodeFromString(PersistedAppState.serializer(), raw)
        } catch (_: Exception) {
            PersistedAppState()
        }
    }

    @Synchronized
    fun save(state: PersistedAppState) {
        val json = SiteJson.encodeToString(PersistedAppState.serializer(), state)
        tmpFile.writeText(json, Charsets.UTF_8)
        if (!tmpFile.renameTo(stateFile)) {
            stateFile.writeText(json, Charsets.UTF_8)
            tmpFile.delete()
        }
    }
}
