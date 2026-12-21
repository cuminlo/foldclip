package com.foldclip.app.ui.icons

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/**
 * The few Material symbols the client needs beyond `material-icons-core`, built from their
 * 24dp path data. Hand-defined on purpose: release builds do not shrink resources, so pulling
 * in `material-icons-extended` would ship every icon in the set.
 */
object FoldclipIcons {
    val Folder: ImageVector by lazy {
        materialIcon("Foldclip.Folder", "M10 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z")
    }
    val Shield: ImageVector by lazy {
        materialIcon("Foldclip.Shield", "M12 1L3 5v6c0 5.55 3.84 10.74 9 12 5.16-1.26 9-6.45 9-12V5l-9-4z")
    }
    val ContentPaste: ImageVector by lazy {
        materialIcon(
            "Foldclip.ContentPaste",
            "M19 2h-4.18C14.4.84 13.3 0 12 0c-1.3 0-2.4.84-2.82 2H5c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm-7 0c.55 0 1 .45 1 1s-.45 1-1 1-1-.45-1-1 .45-1 1-1zm7 18H5V4h2v3h10V4h2v16z",
        )
    }
    val Bookmark: ImageVector by lazy {
        materialIcon("Foldclip.Bookmark", "M17 3H7c-1.1 0-1.99.9-1.99 2L5 21l7-3 7 3V5c0-1.1-.9-2-2-2z")
    }
    val Dashboard: ImageVector by lazy {
        materialIcon("Foldclip.Dashboard", "M3 13h8V3H3v10zm0 8h8v-6H3v6zm10 0h8V11h-8v10zm0-18v6h8V3h-8z")
    }
    val Error: ImageVector by lazy {
        materialIcon("Foldclip.Error", "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm1 15h-2v-2h2v2zm0-4h-2V7h2v6z")
    }
    val Visibility: ImageVector by lazy {
        materialIcon(
            "Foldclip.Visibility",
            "M12 4.5C7 4.5 2.73 8.61 1 12c1.73 3.39 6 7.5 11 7.5s9.27-4.11 11-7.5c-1.73-3.39-6-7.5-11-7.5zM12 17c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z",
        )
    }
    val Description: ImageVector by lazy {
        materialIcon(
            "Foldclip.Description",
            "M14 2H6c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6zm2 16H8v-2h8v2zm0-4H8v-2h8v2zm-3-5V3.5L18.5 9H13z",
        )
    }
    val Image: ImageVector by lazy {
        materialIcon(
            "Foldclip.Image",
            "M21 19V5c0-1.1-.9-2-2-2H5c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2zM8.5 13.5l2.5 3.01L14.5 12l4.5 6H5l3.5-4.5z",
        )
    }
    val PushPin: ImageVector by lazy {
        materialIcon(
            "Foldclip.PushPin",
            "M16 9V4h1c.55 0 1-.45 1-1s-.45-1-1-1H7c-.55 0-1 .45-1 1s.45 1 1 1h1v5c0 1.66-1.34 3-3 3v2h5.97v7l1 1 1-1v-7H19v-2c-1.66 0-3-1.34-3-3z",
        )
    }
    val ExpandMore: ImageVector by lazy {
        materialIcon("Foldclip.ExpandMore", "M16.59 8.59L12 13.17 7.41 8.59 6 10l6 6 6-6z")
    }
    val ExpandLess: ImageVector by lazy {
        materialIcon("Foldclip.ExpandLess", "M12 8l-6 6 1.41 1.41L12 10.83l4.59 4.58L18 14z")
    }
    val ChevronRight: ImageVector by lazy {
        materialIcon("Foldclip.ChevronRight", "M10 6L8.59 7.41 13.17 12l-4.58 4.59L10 18l6-6z")
    }

    private fun materialIcon(name: String, pathData: String): ImageVector =
        ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        )
            .addPath(pathData = addPathNodes(pathData), fill = SolidColor(Color.Black))
            .build()
}
