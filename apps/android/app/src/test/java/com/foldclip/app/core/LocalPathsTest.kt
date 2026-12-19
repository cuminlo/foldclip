package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalPathsTest {
    @Test
    fun defaultSyncFolderUsesDocumentsFoldclip() {
        assertEquals(
            "/storage/emulated/0/Documents/foldclip",
            LocalPaths.defaultSyncFolder("/storage/emulated/0/Documents"),
        )
    }

    @Test
    fun localCacheDirAlwaysLivesUnderAppCacheDir() {
        val cache = LocalPaths.localCacheDir("/data/user/0/com.foldclip.app/cache")

        assertEquals("/data/user/0/com.foldclip.app/cache/foldclip", cache)
        assertTrue(LocalPaths.isPathInsideOrSame(cache, "/data/user/0/com.foldclip.app/cache"))
        assertFalse(LocalPaths.isPathInsideOrSame(cache, "/storage/emulated/0/Documents/foldclip"))
    }

    @Test
    fun normalizeCollapsesWhitespaceDuplicateAndTrailingSlashes() {
        assertEquals(
            "/storage/emulated/0/Documents/foldclip",
            LocalPaths.normalizeLocalPath("  //storage/emulated/0//Documents/foldclip/  "),
        )
        assertEquals("/", LocalPaths.normalizeLocalPath("///"))
        assertEquals("", LocalPaths.normalizeLocalPath("   "))
    }

    @Test
    fun validateAcceptsCustomAbsoluteLocalPath() {
        val validation = LocalPaths.validateSyncFolder(
            " /storage/emulated/0/Download/MyClips/ ",
            "/data/user/0/com.foldclip.app/cache/foldclip",
        )

        assertTrue(validation.isValid)
        assertEquals("/storage/emulated/0/Download/MyClips", validation.path)
        assertNull(validation.error)
    }

    @Test
    fun validateRejectsBlankRelativeRootAndTraversalPaths() {
        val cache = "/data/user/0/com.foldclip.app/cache/foldclip"

        assertFalse(LocalPaths.validateSyncFolder("   ", cache).isValid)
        assertFalse(LocalPaths.validateSyncFolder("Documents/foldclip", cache).isValid)
        assertFalse(LocalPaths.validateSyncFolder("/", cache).isValid)
        assertFalse(LocalPaths.validateSyncFolder("/storage/emulated/0/../foldclip", cache).isValid)
        assertFalse(LocalPaths.validateSyncFolder("/storage/emulated/0/./foldclip", cache).isValid)
        assertFalse(LocalPaths.validateSyncFolder("/storage/emulated/0/\u0000foldclip", cache).isValid)
    }

    @Test
    fun validateRejectsCacheInsideSyncFolder() {
        val validation = LocalPaths.validateSyncFolder(
            "/data/user/0/com.foldclip.app",
            "/data/user/0/com.foldclip.app/cache/foldclip",
        )

        assertFalse(validation.isValid)
        assertNull(validation.path)
        assertTrue(validation.error!!.contains("Local Cache"))
    }

    @Test
    fun validateRejectsSyncFolderInsideLocalCache() {
        val validation = LocalPaths.validateSyncFolder(
            "/data/user/0/com.foldclip.app/cache/foldclip/workspace",
            "/data/user/0/com.foldclip.app/cache/foldclip",
        )

        assertFalse(validation.isValid)
        assertTrue(validation.error!!.contains("Local Cache"))
    }

    @Test
    fun pathBoundaryDoesNotTreatNamePrefixAsChild() {
        assertFalse(
            LocalPaths.isPathInsideOrSame(
                "/storage/emulated/0/Documents/foldclip2",
                "/storage/emulated/0/Documents/foldclip",
            ),
        )
        assertTrue(
            LocalPaths.isPathInsideOrSame(
                "/storage/emulated/0/Documents/foldclip/history",
                "/storage/emulated/0/Documents/foldclip",
            ),
        )
    }
}
