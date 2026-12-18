package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Test

class ImageFilesTest {
    @Test
    fun `maps stored extensions to MIME types`() {
        assertEquals("image/webp", ImageFiles.mimeFor("2026/01/02/232044501_e4b108da.webp"))
        assertEquals("image/png", ImageFiles.mimeFor("images/shot.PNG"))
        assertEquals("image/jpeg", ImageFiles.mimeFor("a/b/c.jpeg"))
        assertEquals("image/gif", ImageFiles.mimeFor("a.gif"))
    }

    @Test
    fun `unknown extensions fall back to a generic image type`() {
        assertEquals("image/*", ImageFiles.mimeFor("images/noext"))
        assertEquals("image/*", ImageFiles.mimeFor("images/clip.bmp"))
    }

    @Test
    fun `file name is the last path segment`() {
        assertEquals("c.png", ImageFiles.fileName("a/b/c.png"))
    }
}
