@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.data

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.edit
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FoldclipPreferencesTest {
    @get:Rule
    val temporaryFolder = TemporaryFolder()

    @Test
    fun persistsAndReadsSyncFolderPath() = runTest {
        val file = File(temporaryFolder.root, "prefs-${System.nanoTime()}.preferences_pb")
        val dataStore = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { file },
        )
        val preferences = FoldclipPreferences(dataStore)

        assertNull(preferences.syncFolderPath.first())

        preferences.setSyncFolderPath("/storage/emulated/0/Documents/foldclip")

        assertEquals(
            "/storage/emulated/0/Documents/foldclip",
            preferences.syncFolderPath.first(),
        )
        assert(file.exists())
    }

    @Test
    fun ignoresBlankPersistedPath() = runTest {
        val file = File(temporaryFolder.root, "prefs-${System.nanoTime()}.preferences_pb")
        val dataStore = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { file },
        )
        val preferences = FoldclipPreferences(dataStore)

        dataStore.edit { it[FoldclipPreferences.SYNC_FOLDER_KEY] = "   " }

        assertNull(preferences.syncFolderPath.first())
    }
}
