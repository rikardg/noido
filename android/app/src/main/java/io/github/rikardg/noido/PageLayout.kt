package io.github.rikardg.noido

/** Where something is: on the screen in pixels, or on a page in points. */
data class Area(val left: Float, val top: Float, val width: Float, val height: Float)

/** A page and a height on it, in points. */
data class Place(val page: Int, val y: Float)

/** Which part of which pages is on the screen, in pixels. */
interface PageLayout {
    val zoom: Float

    /** How far the pages are scrolled, and how far they can be. */
    val x: Float
    val y: Float
    val maxX: Float
    val maxY: Float

    /** The pages that are at least partly on the screen. */
    val visible: IntRange

    /** Pixels per point on a page. */
    fun scale(page: Int): Float

    /** Where a page is on the screen. */
    fun area(page: Int): Area

    /**
     * Keeps the place at the top of the screen. The pages are fitted between
     * the two sides, which are [side] wide: the camera may be there.
     */
    fun resize(width: Int, height: Int, side: Int = 0)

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
    }
}
