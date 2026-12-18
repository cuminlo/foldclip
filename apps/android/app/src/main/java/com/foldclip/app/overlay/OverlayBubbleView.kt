package com.foldclip.app.overlay

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.view.View
import androidx.core.content.ContextCompat
import com.foldclip.app.R

/** Circular bubble face; touch gestures and window placement are owned by the service. */
class OverlayBubbleView(context: Context) : View(context) {
    private val density = resources.displayMetrics.density
    private val backgroundPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ic_launcher_background)
    }
    private val glyphPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.STROKE
        strokeWidth = 2.2f * density
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val glyphRect = RectF()

    init {
        contentDescription = context.getString(R.string.overlay_bubble_description)
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
        isClickable = true
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val cx = width / 2f
        val cy = height / 2f
        val radius = minOf(width, height) / 2f - 2f * density
        canvas.drawCircle(cx, cy, radius, backgroundPaint)

        // Small clip glyph: a rounded outline with a shorter inner fold line.
        val halfW = 7f * density
        val halfH = 8f * density
        glyphRect.set(cx - halfW, cy - halfH, cx + halfW, cy + halfH)
        canvas.drawRoundRect(glyphRect, 3f * density, 3f * density, glyphPaint)
        canvas.drawLine(cx - 3f * density, cy - 1f * density, cx + 3f * density, cy - 1f * density, glyphPaint)
    }

    override fun performClick(): Boolean {
        super.performClick()
        return true
    }
}
