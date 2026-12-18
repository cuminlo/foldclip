package com.foldclip.app.overlay

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import com.foldclip.app.R
import uniffi.foldclip_ffi.ClipKind
import kotlin.math.roundToInt

/** Text colors for the overlay card, chosen from the card's actual background. */
internal object OverlayPanelColors {
    fun text(context: Context): Int =
        if (isDarkBackground(context)) 0xFFEDE7DD.toInt() else 0xFF1F1B16.toInt()

    fun secondaryText(context: Context): Int {
        val base = text(context)
        return Color.argb(0x99, Color.red(base), Color.green(base), Color.blue(base))
    }

    fun accent(context: Context): Int =
        if (isDarkBackground(context)) 0xFF7FD1C7.toInt() else 0xFF0F5E59.toInt()

    private fun isDarkBackground(context: Context): Boolean {
        val background = context.getColor(R.color.window_background)
        val luminance = 0.299 * Color.red(background) +
            0.587 * Color.green(background) +
            0.114 * Color.blue(background)
        return luminance / 255.0 < 0.5
    }
}

/** Builds section headers and rows for the overlay mini panel. */
internal class OverlayPanelRenderer(
    private val context: Context,
    private val onRowTapped: (OverlayPanelRow) -> Unit,
    private val bindThumbnail: (ImageView, String) -> Unit,
) {
    fun sectionHeader(section: OverlayPanelSection): TextView = TextView(context).apply {
        text = context.getString(sectionLabelRes(section))
        textSize = 12f
        setTextColor(OverlayPanelColors.accent(context))
        setTypeface(typeface, Typeface.BOLD)
        setPadding(dp(4), dp(2), dp(4), dp(2))
    }

    fun buildRow(row: OverlayPanelRow): View {
        val rowView = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(48)
            setPadding(dp(8), dp(8), dp(8), dp(8))
            isClickable = true
            isFocusable = true
            val attr = TypedValue()
            if (context.theme.resolveAttribute(android.R.attr.selectableItemBackground, attr, true)) {
                setBackgroundResource(attr.resourceId)
            }
            setOnClickListener { onRowTapped(row) }
        }
        when (row) {
            is OverlayPanelRow.Clip -> {
                val clip = row.clip
                if (clip.kind == ClipKind.IMAGE && !clip.thumbnailPath.isNullOrBlank()) {
                    val thumbPath = clip.thumbnailPath
                    if (thumbPath != null) {
                        val imageView = ImageView(context).apply {
                            scaleType = ImageView.ScaleType.CENTER_CROP
                            tag = thumbPath
                            background = GradientDrawable().apply {
                                cornerRadius = dp(8).toFloat()
                                setColor(0xFFE6DFD6.toInt())
                            }
                            clipToOutline = true
                        }
                        rowView.addView(
                            imageView,
                            LinearLayout.LayoutParams(dp(44), dp(44)).apply { rightMargin = dp(12) },
                        )
                        bindThumbnail(imageView, thumbPath)
                    }
                }
                val preview = clip.previewText.trim().ifEmpty {
                    context.getString(
                        if (clip.kind == ClipKind.IMAGE) R.string.history_image_clip else R.string.history_text_clip,
                    )
                }
                rowView.addView(
                    rowText(preview, bold = false),
                    LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
                )
            }

            is OverlayPanelRow.Snippet -> {
                val title = row.snippet.title.trim().ifEmpty {
                    context.getString(R.string.overlay_panel_snippet_fallback)
                }
                rowView.addView(
                    rowText(title, bold = true),
                    LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
                )
            }
        }
        return rowView
    }

    private fun rowText(text: String, bold: Boolean): TextView = TextView(context).apply {
        this.text = text
        textSize = 14f
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
        setTextColor(OverlayPanelColors.text(context))
        if (bold) setTypeface(typeface, Typeface.BOLD)
    }

    private fun dp(value: Int): Int = (value * context.resources.displayMetrics.density).roundToInt()

    internal companion object {
        fun sectionLabelRes(section: OverlayPanelSection): Int = when (section) {
            OverlayPanelSection.Pinned -> R.string.overlay_panel_section_pinned
            OverlayPanelSection.Recent -> R.string.overlay_panel_section_recent
            OverlayPanelSection.Snippets -> R.string.overlay_panel_section_snippets
            OverlayPanelSection.SearchClips -> R.string.overlay_panel_section_search_clips
            OverlayPanelSection.SearchSnippets -> R.string.overlay_panel_section_search_snippets
        }
    }
}
