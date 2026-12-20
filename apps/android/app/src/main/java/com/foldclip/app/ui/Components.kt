package com.foldclip.app.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemColors
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.foldclip.app.R
import com.foldclip.app.ui.icons.FoldclipIcons

/** Spacing scale for the whole Android client: rows, sections and screens only use these steps. */
object FoldclipSpacing {
    val xs: Dp = 4.dp
    val sm: Dp = 8.dp
    val md: Dp = 16.dp
    val lg: Dp = 24.dp
}

/** Recurring control sizes; feature screens reference these instead of literal dp. */
object FoldclipSizes {
    val ctaHeight: Dp = 56.dp
    /** Leading thumbnail / text-clip well in history rows; matches the 56dp list-item avatar slot. */
    val thumbnailWell: Dp = 56.dp
    val leadingIconWell: Dp = 40.dp
    val emptyIconWell: Dp = 96.dp
    val inlineProgress: Dp = 18.dp
    /** Width of a row's trailing slot, so a chevron and a spinner never shift the layout. */
    val iconSlot: Dp = 24.dp
    /** IconButton footprint; custom section-header trailings sit in the same box as the ⓘ. */
    val iconButtonSize: Dp = 48.dp
    val previewSpinner: Dp = 32.dp
    /** Clip preview dialog: opens at [previewMinHeight] so decoding an image does not resize it. */
    val previewMinHeight: Dp = 160.dp
    val previewMaxHeight: Dp = 420.dp
}

@Composable
fun BrandHeader(subtitle: String, modifier: Modifier = Modifier) {
    Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Image(
            painter = painterResource(R.drawable.ic_foldclip_mark),
            contentDescription = null,
            modifier = Modifier.size(FoldclipSizes.leadingIconWell + FoldclipSpacing.sm),
        )
        Spacer(modifier = Modifier.width(FoldclipSpacing.md))
        Column(modifier = Modifier.weight(1f)) {
            Text(text = stringResource(R.string.app_name), style = MaterialTheme.typography.headlineSmall)
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * Section overline: `labelLarge` in the primary colour. Settings keep at most one ⓘ per section
 * (three-layer text rule), so the info slot lives here rather than beside individual rows.
 */
@Composable
fun SectionHeader(
    title: String,
    modifier: Modifier = Modifier,
    onInfo: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = FoldclipSpacing.md, end = FoldclipSpacing.sm, top = FoldclipSpacing.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.weight(1f),
        )
        onInfo?.let { InfoButton(onClick = it) }
        trailing?.let { content ->
            Box(modifier = Modifier.size(FoldclipSizes.iconButtonSize), contentAlignment = Alignment.Center) { content() }
        }
    }
}

@Composable
fun InfoButton(onClick: () -> Unit, modifier: Modifier = Modifier) {
    IconButton(onClick = onClick, modifier = modifier) {
        Icon(
            imageVector = Icons.Outlined.Info,
            contentDescription = stringResource(R.string.action_info),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Leading glyph for a dropdown menu item; follows the item's content colour unless overridden. */
@Composable
fun MenuIcon(icon: ImageVector, tint: Color = LocalContentColor.current) {
    Icon(imageVector = icon, contentDescription = null, tint = tint, modifier = Modifier.size(20.dp))
}

/** Rows sit on the screen or sheet surface; never draw their own container. */
@Composable
internal fun rowColors(): ListItemColors =
    ListItemDefaults.colors(containerColor = Color.Transparent)

/** Toggle row: one headline, one optional supporting line, Switch on the trailing edge. */
@Composable
fun SwitchRow(
    headline: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    supporting: String? = null,
    icon: ImageVector? = null,
    enabled: Boolean = true,
) {
    ListItem(
        modifier = modifier,
        colors = rowColors(),
        headlineContent = { Text(text = headline) },
        supportingContent = { SupportingText(supporting) },
        leadingContent = icon?.let { { LeadingIcon(it) } },
        trailingContent = {
            Switch(checked = checked, onCheckedChange = onCheckedChange, enabled = enabled)
        },
    )
}

/**
 * Tappable row with a trailing chevron; the optional supporting text stays on one line.
 * Rows that execute immediately (重连) pass `trailing = {}` so no navigation affordance is shown.
 */
@Composable
fun ActionRow(
    headline: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    supporting: String? = null,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    destructive: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    val headlineColor = if (destructive) MaterialTheme.colorScheme.error else LocalContentColor.current
    ListItem(
        modifier = modifier
            .alpha(if (enabled) 1f else 0.38f)
            .clickable(enabled = enabled, onClick = onClick),
        colors = rowColors(),
        headlineContent = { Text(text = headline, color = headlineColor) },
        supportingContent = { SupportingText(supporting) },
        leadingContent = icon?.let { { LeadingIcon(it) } },
        trailingContent = {
            Box(modifier = Modifier.size(FoldclipSizes.iconSlot), contentAlignment = Alignment.Center) {
                trailing?.invoke() ?: Icon(
                    imageVector = FoldclipIcons.ChevronRight,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
    )
}

/** Value row: headline plus a value (paths in monospace, two lines at most) and an optional action. */
@Composable
fun ValueRow(
    headline: String,
    value: String,
    modifier: Modifier = Modifier,
    monospace: Boolean = true,
    isError: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    ListItem(
        modifier = modifier,
        colors = rowColors(),
        headlineContent = { Text(text = headline) },
        supportingContent = {
            Text(
                text = value,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = if (monospace) FontFamily.Monospace else FontFamily.Default,
                color = if (isError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        },
        trailingContent = trailing,
    )
}

/** Leading icon in a tonal well plus one or two lines; used for feature bullets and callouts. */
@Composable
fun IconRow(
    icon: ImageVector,
    headline: String,
    modifier: Modifier = Modifier,
    supporting: String? = null,
) {
    ListItem(
        modifier = modifier,
        colors = rowColors(),
        leadingContent = {
            Box(
                modifier = Modifier
                    .size(FoldclipSizes.leadingIconWell)
                    .clip(MaterialTheme.shapes.small)
                    .background(MaterialTheme.colorScheme.secondaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        },
        headlineContent = { Text(text = headline, style = MaterialTheme.typography.bodyLarge) },
        supportingContent = { SupportingText(supporting) },
    )
}

@Composable
private fun LeadingIcon(icon: ImageVector) {
    Icon(imageVector = icon, contentDescription = null)
}

/** One line of secondary text under a row headline; the only supporting-text style in the client. */
@Composable
private fun SupportingText(text: String?) {
    if (text == null) return
    Text(
        text = text,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

/** Shared empty state: tonal icon well, title, one optional supporting line and an optional action. */
@Composable
fun EmptyState(
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    supporting: String? = null,
    iconTint: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = FoldclipSpacing.lg, vertical = FoldclipSpacing.lg * 2),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(FoldclipSizes.emptyIconWell)
                .clip(CircleShape)
                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = iconTint,
                modifier = Modifier.size(FoldclipSizes.leadingIconWell),
            )
        }
        Spacer(modifier = Modifier.height(FoldclipSpacing.md))
        Text(text = title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        if (supporting != null) {
            Spacer(modifier = Modifier.height(FoldclipSpacing.xs))
            Text(
                text = supporting,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
        if (actionLabel != null && onAction != null) {
            Spacer(modifier = Modifier.height(FoldclipSpacing.md))
            Button(onClick = onAction, shape = MaterialTheme.shapes.large) { Text(text = actionLabel) }
        }
    }
}

/** Failed load or search: title, the reason on one line, and a single retry action. */
@Composable
fun ErrorState(message: String, onRetry: () -> Unit, modifier: Modifier = Modifier) {
    EmptyState(
        icon = FoldclipIcons.Error,
        title = stringResource(R.string.load_failed_title),
        modifier = modifier,
        supporting = message,
        iconTint = MaterialTheme.colorScheme.error,
        actionLabel = stringResource(R.string.action_retry),
        onAction = onRetry,
    )
}

@Composable
fun LoadingState(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = FoldclipSpacing.lg * 2),
        contentAlignment = Alignment.Center,
    ) {
        CircularProgressIndicator()
    }
}

/** The ⓘ sheet: title plus one explanatory paragraph; the only place long-form copy lives. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ExplainerSheet(title: String, body: String, onDismiss: () -> Unit) {
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = FoldclipSpacing.lg, end = FoldclipSpacing.lg, bottom = FoldclipSpacing.lg),
        ) {
            Text(text = title, style = MaterialTheme.typography.titleLarge)
            Spacer(modifier = Modifier.height(FoldclipSpacing.md))
            Text(text = body, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** The one search field every list screen uses. */
@Composable
fun FoldclipSearchField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier.fillMaxWidth(),
        singleLine = true,
        placeholder = { Text(text = placeholder) },
        leadingIcon = { Icon(imageVector = Icons.Filled.Search, contentDescription = null) },
        trailingIcon = if (value.isNotEmpty()) {
            {
                IconButton(onClick = { onValueChange("") }) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = stringResource(R.string.action_clear_search),
                    )
                }
            }
        } else {
            null
        },
        shape = MaterialTheme.shapes.large,
    )
}

/** Blocking scrim for operations the user cannot dismiss (switching the Sync Folder). */
@Composable
fun ModalProgressScrim(text: String) {
    Dialog(
        onDismissRequest = {},
        properties = DialogProperties(dismissOnBackPress = false, dismissOnClickOutside = false),
    ) {
        Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Row(
                modifier = Modifier.padding(FoldclipSpacing.lg),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(FoldclipSizes.inlineProgress),
                    strokeWidth = 2.dp,
                )
                Spacer(modifier = Modifier.width(FoldclipSpacing.md))
                Text(text = text, style = MaterialTheme.typography.titleMedium)
            }
        }
    }
}
