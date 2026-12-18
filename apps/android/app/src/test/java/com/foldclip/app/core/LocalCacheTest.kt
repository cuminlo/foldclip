package com.foldclip.app.core

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalCacheTest {
    @Test
    fun `rebuild empties the cache directory and leaves siblings alone`() {
        val root = Files.createTempDirectory("foldclip-cache").toFile()
        val cache = File(root, "foldclip").apply { mkdirs() }
        File(cache, "index.db").writeText("stale")
        File(cache, "thumbnails").apply { mkdirs() }.resolve("a.webp").writeText("stale")
        File(root, "share").apply { mkdirs() }.resolve("keep.png").writeText("keep")

        LocalCache.rebuild(cache)

        assertTrue(cache.isDirectory)
        assertEquals(0, cache.listFiles()!!.size)
        assertTrue(File(root, "share/keep.png").exists())
    }

    @Test
    fun `rebuild creates a missing directory`() {
        val dir = File(Files.createTempDirectory("foldclip-cache").toFile(), "foldclip")
        LocalCache.rebuild(dir)
        assertTrue(dir.isDirectory)
    }
}
