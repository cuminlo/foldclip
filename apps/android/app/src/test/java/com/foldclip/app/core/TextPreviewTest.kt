package com.foldclip.app.core

import org.junit.Assert.assertEquals
import org.junit.Test

class TextPreviewTest {
    @Test
    fun `short ascii text is returned unchanged`() {
        val result = TextPreview.truncate("hello", 100)
        assertEquals(PreviewText("hello", truncated = false), result)
    }

    @Test
    fun `ascii text is cut exactly at the byte limit`() {
        assertEquals(PreviewText("abcde", truncated = true), TextPreview.truncate("abcdefg", 5))
    }

    @Test
    fun `multibyte character straddling the limit is dropped whole`() {
        assertEquals(PreviewText("ééé", truncated = true), TextPreview.truncate("ééééé", 7))
    }

    @Test
    fun `text exactly at the limit is not truncated`() {
        assertEquals(PreviewText("éééé", truncated = false), TextPreview.truncate("éééé", 8))
    }

    @Test
    fun `surrogate pairs are never split`() {
        assertEquals(PreviewText("😀", truncated = true), TextPreview.truncate("😀😀😀", 5))
    }

    @Test
    fun `empty text stays empty`() {
        assertEquals(PreviewText("", truncated = false), TextPreview.truncate("", 0))
    }
}
