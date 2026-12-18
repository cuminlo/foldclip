package com.foldclip.app.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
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

    companion object {
        val SYNC_FOLDER_KEY = stringPreferencesKey("sync_folder_path")
    }
}
