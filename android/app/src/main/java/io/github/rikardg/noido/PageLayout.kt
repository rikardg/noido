package io.github.rikardg.noido

import kotlin.math.abs

/** Where something is: on the screen in pixels, or on a page in points. */
data class Area(val left: Float, val top: Float, val width: Float, val height: Float)

/** A page and a height on it, in points. */
data class Place(val page: Int, val y: Float)

/**
 * The zoom that the reader chose with the screen upright, and with it on its
 * side, for one page and for two: the same one would show something else.
 * It is 0 for the least.
 */
data class Zooms(val upright: Float = 1f, val onItsSide: Float = 1f, val twoPages: Float = 1f) {
    fun on(itsSide: Boolean, paired: Boolean = false) = when {
        paired -> twoPages
        itsSide -> onItsSide
        else -> upright
    }

    fun with(zoom: Float, itsSide: Boolean, paired: Boolean = false) = when {
        paired -> copy(twoPages = zoom)
        itsSide -> copy(onItsSide = zoom)
        else -> copy(upright = zoom)
    }
}

/** Which part of which pages is on the screen, in pixels. */
interface PageLayout {
    /** 1 when a page is as large as it is shown at first. */
    val zoom: Float

    /**
     * The zoom that the reader chose. It is 0 for the least, as that differs
     * between pages and screens.
     */
    val kept: Float

    /** The least [zoom]: half on an upright screen, and on its side what shows a whole page. */
    val least: Float

    /** How far the pages are scrolled, and how far they can be. */
    val x: Float
    val y: Float
    val maxX: Float
    val maxY: Float

    /** The pages that are at least partly on the screen. */
    val visible: IntRange

    /** Pixels per point on a page. */
    fun scale(page: Int): Float

    /** What [scale] is without zoom. */
    fun fit(page: Int): Float

    /** Where a page is on the screen. */
    fun area(page: Int): Area

    /**
     * Keeps the place at the top of the screen. The pages are fitted between
     * the two sides, which are [side] wide: the camera may be there. [zoom]
     * is what to keep from now on.
     */
    fun resize(width: Int, height: Int, side: Int = 0, zoom: Float = kept)

    /** Scrolls to a point in pixels, or as near as there is one. */
    fun scrollTo(toX: Float, toY: Float)

    fun scrollBy(byX: Float, byY: Float)

    /** Zooms, and keeps what is at the focus on the screen where it is. */
    fun zoomBy(factor: Float, focusX: Float, focusY: Float)

    /** What is at the top of the screen. */
    fun place(): Place

    /** How far the reader has come: 0 at the start, 1 with the end on the screen. */
    fun progress(): Float

    /** Moves a place to the top of the screen, also before that has a size. */
    fun goTo(place: Place)

    companion object {
        const val MOST_ZOOM = 8f

        /** The [least] on an upright screen. */
        const val UPRIGHT_LEAST = 0.5f

        /** A [zoom] to keep. The file it is from may be damaged. */
        fun kept(zoom: Float) = if (zoom.isNaN()) 1f else zoom.coerceIn(0f, MOST_ZOOM)

        /** What a rounding error can be. */
        private const val NOTHING = 1e-5f

        /**
         * The zoom to keep after a change from [kept] by [factor], where
         * [least] is the least.
         */
        fun zoomed(kept: Float, least: Float, factor: Float): Float {
            val zoom = maxOf(kept, least) * factor
            return when {
                // Nothing to zoom out to here, but there may be elsewhere.
                zoom <= least && least == 1f -> minOf(kept, 1f)
                zoom <= least * (1 + NOTHING) && least < 1f -> 0f
                abs(zoom - 1) < NOTHING -> 1f
                else -> minOf(zoom, MOST_ZOOM)
            }
        }
    }
}
