package io.github.rikardg.noido

import kotlin.math.abs

/**
 * A pinch that is held for a while when it comes to zoom 1, so that the
 * reader feels where that is and can stop there.
 */
class Pinch {
    /** What to zoom by, and whether the pinch was [caught] just now. */
    data class By(val factor: Float, val caught: Boolean = false)

    /** How far beyond 1 the fingers are while they are held, or null. */
    private var beyond: Float? = null
    private var fromAbove = false

    /** Whether the zoom was well away from 1 since the reader felt it. */
    private var away = true

    fun start() {
        beyond = null
        away = true
    }

    /** What the fingers do to [zoom] when they move by [factor]. */
    fun by(zoom: Float, factor: Float): By {
        val before = beyond
        val to = (before ?: zoom) * factor
        if (before == null) {
            val crosses = if (zoom > 1) to <= 1 else zoom < 1 && to >= 1
            if (!crosses) {
                if (abs(to - 1) > AWAY) away = true
                return By(factor)
            }
            fromAbove = zoom > 1
        }
        // Above 1 on the way out, whichever way that is.
        val far = if (fromAbove) 1 / to else to
        val on = when {
            far < 1 -> to
            far <= HOLD -> null
            else -> if (fromAbove) to * HOLD else to / HOLD
        }
        beyond = if (on == null) to else null
        val caught = before == null && away
        if (caught) away = false
        return By((on ?: 1f) / zoom, caught)
    }

    companion object {
        /** How much further the fingers have to go to get past 1. */
        const val HOLD = 1.15f

        /** Fingers that rest are never quite still. */
        private const val AWAY = 0.05f
    }
}
