package com.foldclip.app.ui

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp

/**
 * Brand palette: only the fallback below Android 12, where Material You dynamic colour is
 * unavailable. Every role is filled in so no screen silently lands on a Material baseline tone.
 */
private val LightColors = lightColorScheme(
    primary = Color(0xFF0F5E59),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFCDEDE7),
    onPrimaryContainer = Color(0xFF052E2B),
    secondary = Color(0xFF9A4E2F),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFF6DCCF),
    onSecondaryContainer = Color(0xFF3A170A),
    tertiary = Color(0xFF7A5A00),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFFFDF9E),
    onTertiaryContainer = Color(0xFF261A00),
    background = Color(0xFFF5F1EA),
    onBackground = Color(0xFF1E2422),
    surface = Color(0xFFFCFAF6),
    onSurface = Color(0xFF1E2422),
    surfaceVariant = Color(0xFFEAE4D9),
    onSurfaceVariant = Color(0xFF4F5A56),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF7F3EC),
    surfaceContainer = Color(0xFFF1EDE5),
    surfaceContainerHigh = Color(0xFFEBE7DF),
    surfaceContainerHighest = Color(0xFFE5E1D8),
    outline = Color(0xFF7C8782),
    outlineVariant = Color(0xFFD5CEC2),
    error = Color(0xFFB3261E),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFF9DEDC),
    onErrorContainer = Color(0xFF410E0B),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFF8FD4CA),
    onPrimary = Color(0xFF003733),
    primaryContainer = Color(0xFF0B4A45),
    onPrimaryContainer = Color(0xFFCDEDE7),
    secondary = Color(0xFFF0B597),
    onSecondary = Color(0xFF56200B),
    secondaryContainer = Color(0xFF73351B),
    onSecondaryContainer = Color(0xFFF6DCCF),
    tertiary = Color(0xFFF4BE48),
    onTertiary = Color(0xFF402D00),
    tertiaryContainer = Color(0xFF5C4200),
    onTertiaryContainer = Color(0xFFFFDF9E),
    background = Color(0xFF0F1413),
    onBackground = Color(0xFFE2E8E5),
    surface = Color(0xFF151C1A),
    onSurface = Color(0xFFE2E8E5),
    surfaceVariant = Color(0xFF26302D),
    onSurfaceVariant = Color(0xFFBCC7C2),
    surfaceContainerLowest = Color(0xFF0A100F),
    surfaceContainerLow = Color(0xFF121816),
    surfaceContainer = Color(0xFF1A201E),
    surfaceContainerHigh = Color(0xFF242B29),
    surfaceContainerHighest = Color(0xFF2F3634),
    outline = Color(0xFF87938E),
    outlineVariant = Color(0xFF3B4743),
    error = Color(0xFFF2B8B5),
    onError = Color(0xFF601410),
    errorContainer = Color(0xFF8C1D18),
    onErrorContainer = Color(0xFFF9DEDC),
)

/** Screens pick a shape from this scale only; no literal corner radii in features. */
private val FoldclipShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(32.dp),
)

/** Product spec §5: digits in metadata render as tabular numerals so rows do not jitter. */
fun TextStyle.tabular(): TextStyle = copy(fontFeatureSettings = "tnum")

@Composable
fun FoldclipTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    // Material You (Android 12+); the brand palette is the fallback below API 31.
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    val colorScheme = when {
        dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
            val context = LocalContext.current
            if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        }

        darkTheme -> DarkColors
        else -> LightColors
    }
    // The Material 3 type scale is used as-is; screens never override text sizes.
    MaterialTheme(
        colorScheme = colorScheme,
        shapes = FoldclipShapes,
        content = content,
    )
}
