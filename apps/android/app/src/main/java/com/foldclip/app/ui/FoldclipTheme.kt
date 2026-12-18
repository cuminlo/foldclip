package com.foldclip.app.ui

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val LightColors = lightColorScheme(
    primary = Color(0xFF0F5E59),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFCDEDE7),
    onPrimaryContainer = Color(0xFF052E2B),
    secondary = Color(0xFF9A4E2F),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFF6DCCF),
    onSecondaryContainer = Color(0xFF3A170A),
    background = Color(0xFFF5F1EA),
    onBackground = Color(0xFF1E2422),
    surface = Color(0xFFFCFAF6),
    onSurface = Color(0xFF1E2422),
    surfaceVariant = Color(0xFFEAE4D9),
    onSurfaceVariant = Color(0xFF4F5A56),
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
    background = Color(0xFF0F1413),
    onBackground = Color(0xFFE2E8E5),
    surface = Color(0xFF151C1A),
    onSurface = Color(0xFFE2E8E5),
    surfaceVariant = Color(0xFF26302D),
    onSurfaceVariant = Color(0xFFBCC7C2),
    outline = Color(0xFF87938E),
    outlineVariant = Color(0xFF3B4743),
    error = Color(0xFFF2B8B5),
    onError = Color(0xFF601410),
    errorContainer = Color(0xFF8C1D18),
    onErrorContainer = Color(0xFFF9DEDC),
)

private val FoldclipTypography = Typography(
    displaySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 30.sp,
        lineHeight = 38.sp,
        letterSpacing = (-0.4).sp,
    ),
    headlineSmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 23.sp,
        lineHeight = 30.sp,
        letterSpacing = (-0.2).sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 23.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 21.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
)

private val FoldclipShapes = Shapes(
    extraSmall = androidx.compose.foundation.shape.RoundedCornerShape(8.dp),
    small = androidx.compose.foundation.shape.RoundedCornerShape(12.dp),
    medium = androidx.compose.foundation.shape.RoundedCornerShape(18.dp),
    large = androidx.compose.foundation.shape.RoundedCornerShape(24.dp),
    extraLarge = androidx.compose.foundation.shape.RoundedCornerShape(30.dp),
)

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
    MaterialTheme(
        colorScheme = colorScheme,
        typography = FoldclipTypography,
        shapes = FoldclipShapes,
        content = content,
    )
}
