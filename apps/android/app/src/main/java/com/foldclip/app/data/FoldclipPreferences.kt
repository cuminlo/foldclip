package com.foldclip.app.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import com.foldclip.app.core.ShizukuClipboardBlacklist
import androidx.datastore.preferences.preferencesDataStore
import java.io.IOException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map

// DataStore always writes under context.filesDir/datastore in app-private storage, never into the
// user-selected Sync Folder.
private val Context.foldclipDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "foldclip_preferences",
)

class FoldclipPreferences internal constructor(
    private val dataStore: DataStore<Preferences>,
) {
    constructor(context: Context) : this(context.foldclipDataStore)

    val syncFolderPath: Flow<String?> = dataStore.data
        .catch { error ->
            if (error is IOException) emit(emptyPreferences()) else throw error
        }
        .map { preferences -> preferences[SYNC_FOLDER_KEY]?.takeIf { it.isNotBlank() } }

    suspend fun setSyncFolderPath(path: String) {
        dataStore.edit { preferences ->
            preferences[SYNC_FOLDER_KEY] = path
        }
    }

    /** Optional Shizuku background listener, default off; stored only in app-local DataStore. */
    val shizukuEnabled: Flow<Boolean> = dataStore.data
        .catch { error ->
            if (error is IOException) emit(emptyPreferences()) else throw error
        }
        .map { preferences -> preferences[SHIZUKU_ENABLED_KEY] ?: false }

    /** Local package blacklist; never written to the Sync Folder. */
    val shizukuBlacklist: Flow<Set<String>> = dataStore.data
        .catch { error ->
            if (error is IOException) emit(emptyPreferences()) else throw error
        }
        .map { preferences -> ShizukuClipboardBlacklist.parse(preferences[SHIZUKU_BLACKLIST_KEY]) }

    suspend fun setShizukuEnabled(enabled: Boolean) {
        dataStore.edit { preferences ->
            preferences[SHIZUKU_ENABLED_KEY] = enabled
        }
    }

    suspend fun setShizukuBlacklist(packages: Collection<String>) {
        dataStore.edit { preferences ->
            preferences[SHIZUKU_BLACKLIST_KEY] = ShizukuClipboardBlacklist.serialize(packages)
        }
    }

    /** Optional notification-bar preference; defaults to off and never leaves app-private storage. */
    val notificationBarEnabled: Flow<Boolean> = dataStore.data
        .catch { error ->
            if (error is IOException) emit(emptyPreferences()) else throw error
        }
        .map { preferences -> preferences[NOTIFICATION_BAR_ENABLED_KEY] ?: false }

    suspend fun setNotificationBarEnabled(enabled: Boolean) {
        dataStore.edit { preferences ->
            preferences[NOTIFICATION_BAR_ENABLED_KEY] = enabled
        }
    }

    companion object {
        val SYNC_FOLDER_KEY = stringPreferencesKey("sync_folder_path")
        val SHIZUKU_ENABLED_KEY = booleanPreferencesKey("shizuku_clipboard_listener_enabled")
        val SHIZUKU_BLACKLIST_KEY = stringPreferencesKey("shizuku_clipboard_blacklist")
        // Key name kept from the overlay-bubble era so existing users keep their opt-in.
        val NOTIFICATION_BAR_ENABLED_KEY = booleanPreferencesKey("overlay_bubble_enabled")
    }
}
