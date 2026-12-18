package com.foldclip.app.overlay

enum class BubbleEdge { Left, Right }

/** Geometry and idle-fade rules for the floating bubble; pure so placement can be unit tested. */
object OverlayBubbleBehavior {
    const val IDLE_DELAY_MS = 3_000L
    const val ACTIVE_ALPHA = 1f
    const val IDLE_ALPHA = 0.55f

    data class Position(val x: Int, val y: Int)

    fun edgeFor(centerX: Float, screenWidthPx: Int): BubbleEdge =
        if (centerX < screenWidthPx / 2f) BubbleEdge.Left else BubbleEdge.Right

    fun restingX(edge: BubbleEdge, bubbleSizePx: Int, screenWidthPx: Int, marginPx: Int): Int {
        val maxX = (screenWidthPx - bubbleSizePx - marginPx).coerceAtLeast(marginPx)
        return when (edge) {
            BubbleEdge.Left -> marginPx.coerceAtMost(maxX)
            BubbleEdge.Right -> maxX
        }
    }

    fun clamp(
        x: Int,
        y: Int,
        bubbleSizePx: Int,
        screenWidthPx: Int,
        screenHeightPx: Int,
        marginPx: Int,
    ): Position {
        val maxX = (screenWidthPx - bubbleSizePx).coerceAtLeast(0)
        val maxY = (screenHeightPx - bubbleSizePx - marginPx).coerceAtLeast(marginPx)
        return Position(
            x = x.coerceIn(0, maxX),
            y = y.coerceIn(marginPx, maxY),
        )
    }

    fun targetAlpha(idle: Boolean): Float = if (idle) IDLE_ALPHA else ACTIVE_ALPHA

    fun isIdle(elapsedSinceLastInteractionMs: Long, delayMs: Long = IDLE_DELAY_MS): Boolean =
        elapsedSinceLastInteractionMs >= delayMs
}
