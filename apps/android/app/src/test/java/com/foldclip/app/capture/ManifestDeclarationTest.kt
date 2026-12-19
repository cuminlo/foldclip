package com.foldclip.app.capture

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element

class ManifestDeclarationTest {
    private val androidNamespace = "http://schemas.android.com/apk/res/android"

    private val manifest: Element by lazy {
        var directory: File? = File(System.getProperty("user.dir")).absoluteFile
        while (directory != null && !File(directory, "src/main/AndroidManifest.xml").isFile) {
            directory = directory.parentFile
        }
        val file = File(requireNotNull(directory) { "AndroidManifest.xml not found from user.dir" }, "src/main/AndroidManifest.xml")
        val document = DocumentBuilderFactory.newInstance()
            .apply { isNamespaceAware = true }
            .newDocumentBuilder()
            .parse(file)
        document.documentElement
    }

    @Test
    fun `Shizuku user service is not declared as an Android service`() {
        // Shizuku instantiates this class itself in its privileged process (constructor takes
        // Context; it extends IShizukuClipboardService.Stub, not android.app.Service). Declaring
        // it as a <service> makes lintVitalRelease fail with Instantiatable errors.
        assertNull(manifest.service(".shizuku.ShizukuClipboardUserService"))
    }

    @Test
    fun `Shizuku provider and package queries remain declared`() {
        val providers = manifest.getElementsByTagName("provider")
        val provider = (0 until providers.length).asSequence()
            .map { providers.item(it) as Element }
            .firstOrNull { it.getAttributeNS(androidNamespace, "name") == "rikka.shizuku.ShizukuProvider" }
        assertNotNull(provider)
        assertEquals("true", provider!!.getAttributeNS(androidNamespace, "exported"))
        assertEquals("android.permission.INTERACT_ACROSS_USERS_FULL", provider.getAttributeNS(androidNamespace, "permission"))

        val queries = manifest.getElementsByTagName("queries")
        val queried = (0 until queries.length).asSequence()
            .map { queries.item(it) as Element }
            .flatMap { query ->
                val packages = query.getElementsByTagName("package")
                (0 until packages.length).asSequence().map { packages.item(it) as Element }
            }
            .map { element -> element.getAttributeNS(androidNamespace, "name") }
            .toList()
        assertTrue("moe.shizuku.privileged.api" in queried)
    }

    private fun Element.service(name: String): Element? {
        val services = getElementsByTagName("service")
        return (0 until services.length).asSequence()
            .map { services.item(it) as Element }
            .firstOrNull { it.getAttributeNS(androidNamespace, "name") == name }
    }
}
