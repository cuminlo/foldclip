@file:OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)

package com.foldclip.app.data

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.edit
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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

    @Test
    fun `shizuku listener defaults off and persists enabled state locally`() = runTest {
        val file = File(temporaryFolder.root, "prefs-${System.nanoTime()}.preferences_pb")
        val dataStore = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { file },
        )
        val preferences = FoldclipPreferences(dataStore)

        assertFalse(preferences.shizukuEnabled.first())

        preferences.setShizukuEnabled(true)
        assertTrue(preferences.shizukuEnabled.first())

        preferences.setShizukuEnabled(false)
        assertFalse(preferences.shizukuEnabled.first())
    }

    @Test
    fun `shizuku blacklist normalizes stored package names`() = runTest {
        val file = File(temporaryFolder.root, "prefs-${System.nanoTime()}.preferences_pb")
        val dataStore = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { file },
        )
        val preferences = FoldclipPreferences(dataStore)

        assertEquals(emptySet<String>(), preferences.shizukuBlacklist.first())

        preferences.setShizukuBlacklist(
            listOf("COM.Example.App", "com.example.app", "com.other.tool", "not a package"),
        )

        assertEquals(
            setOf("com.example.app", "com.other.tool"),
            preferences.shizukuBlacklist.first(),
        )
        assertEquals(
            "com.example.app\ncom.other.tool",
            dataStore.data.first()[FoldclipPreferences.SHIZUKU_BLACKLIST_KEY],
        )
    }

    @Test
    fun `shizuku blacklist ignores corrupt persisted text`() = runTest {
        val file = File(temporaryFolder.root, "prefs-${System.nanoTime()}.preferences_pb")
        val dataStore = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { file },
        )
        val preferences = FoldclipPreferences(dataStore)

        dataStore.edit { it[FoldclipPreferences.SHIZUKU_BLACKLIST_KEY] = "\n bad \r\ncom.good.app\n" }

        assertEquals(setOf("com.good.app"), preferences.shizukuBlacklist.first())
    }
}
