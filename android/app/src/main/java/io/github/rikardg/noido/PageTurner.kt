package io.github.rikardg.noido

import kotlin.math.abs
import kotlin.math.ceil

/**
 * One page at a time, and its neighbour while the page is turned.
 *
 * On a screen that is held upright the whole page is there. On its side
 * the page would be small, so it fills the width and is scrolled, until
 * the reader zooms out.
 */
class PageTurner(private val pages: List<PageSize>) : PageLayout {
    private var page = 0
    private var width = 0
    private var height = 0
    private var side = 0

    /** The width that a page is fitted to. */
    private val between get() = width - 2 * side

    /** From the top left of the page. */
    private var left = 0f
    private var top = 0f

    /** The page that is on its way out, and how far it is scrolled. */
    private class Leaving(val page: Int, val left: Float, val top: Float)

    private var leaving: Leaving? = null

    /** The place that was asked for, until the reader moves the pages. */
    private var asked: Place? = Place(0, 0f)

    /**
     * How far the page is from its place, towards the start of the line. The
     * next page is on the screen above 0, and the previous one below.
     */
    var shift = 0f
        private set(to) {
            field = to
            if (to == 0f) leaving = null
        }

    /** What [shift] was when the finger came down. */
    private var grabbed = 0f

    override var kept = 1f
        private set
    override val zoom get() = maxOf(kept, least)
    override val least get() = least(page)
    override val x get() = left
    override val y get() = top
    override val maxX get() = maxOf(0f, pages[page].width * scale(page) - between)
    override val maxY get() = maxOf(0f, pages[page].height * scale(page) - height)

    override val visible: IntRange
        get() = when {
            shift > 0 -> page..page + 1
            shift < 0 -> page - 1..page
            else -> page..page
        }

    override fun scale(page: Int): Float = fit(page) * maxOf(kept, least(page))

    override fun fit(page: Int): Float {
        val wide = between / pages[page].width
        return if (width > height) wide else minOf(wide, height / pages[page].height)
    }

    /** On a screen on its side, the zoom that shows all of a page. */
    private fun least(page: Int) = when {
        width == 0 -> 1f
        width <= height -> PageLayout.UPRIGHT_LEAST
        else -> minOf(1f, height / pages[page].height / fit(page))
    }

    override fun area(page: Int): Area {
        val scale = scale(page)
        val (wide, high) = pages[page].width * scale to pages[page].height * scale
        val gone = leaving?.takeIf { it.page == page }
        val fromLeft = if (page == this.page) left else gone?.left ?: 0f
        val fromTop = if (page == this.page) top else gone?.top ?: 0f
        return Area(
            left = side + maxOf(0f, (between - wide) / 2) - fromLeft + (page - this.page) * width - shift,
            top = maxOf(0f, (height - high) / 2) - fromTop,
            width = wide,
            height = high,
        )
    }

    override fun resize(width: Int, height: Int, side: Int, zoom: Float) {
        if (width <= 2 * side || height <= 0) return
        val place = place()
        // The middle if it wasn't zoomed in, as the reader may want no margins.
        val across = if (maxX > 0) left / maxX else 0.5f
        kept = PageLayout.kept(zoom)
        this.width = width
        this.height = height
        this.side = side
        shift = 0f
        goTo(place)
        left = across * maxX
    }

    override fun scrollTo(toX: Float, toY: Float) {
        if (width == 0) return
        asked = null
        move(toX, toY)
    }

    override fun scrollBy(byX: Float, byY: Float) = scrollTo(left + byX, top + byY)

    private fun move(toX: Float, toY: Float) {
        left = toX.coerceIn(0f, maxX)
        top = toY.coerceIn(0f, maxY)
    }

    override fun zoomBy(factor: Float, focusX: Float, focusY: Float) {
        if (width == 0 || !factor.isFinite()) return
        settle()
        val before = area(page)
        val old = zoom
        kept = PageLayout.zoomed(kept, least, factor)
        val by = zoom / old
        scrollTo((focusX - before.left) * by - focusX + side, (focusY - before.top) * by - focusY)
    }

    /** Pulls the page aside, as far as there is another. Not one that is zoomed in. */
    fun shiftBy(by: Float) {
        if (width == 0 || zoom > 1f) return
        val least = if (page > 0) -width.toFloat() else 0f
        val most = if (page < pages.lastIndex) width.toFloat() else 0f
        shift = (shift + by).coerceIn(least, most)
    }

    /** A finger takes hold of the page, which may still be on its way. */
    fun grab() {
        grabbed = shift
    }

    /** Puts the page in its place. */
    fun settle() {
        shift = 0f
    }

    /**
     * How far down the page is after a step on, or back if [by] is below 0.
     * Null if there is no more of it. The steps to its end are all as long,
     * so that the last one isn't just a few pixels.
     */
    fun step(by: Int): Float? {
        val rest = (if (by > 0) maxY else 0f) - top
        if (abs(rest) <= 1f) return null
        // A rounding error must not add a step.
        return top + rest / ceil((abs(rest) - 1f) / (height * (1 - KEPT)))
    }

    /**
     * Goes [by] pages on, to the top of the page or [atEnd]. What was on the
     * screen stays where it is; taking [shift] to 0 brings in the new page.
     */
    fun turn(by: Int, atEnd: Boolean = false) {
        val to = (page + by).coerceIn(pages.indices)
        val turned = to - page
        if (turned == 0) return
        val back = leaving?.takeIf { it.page == to }
        leaving = Leaving(page, left, top)
        val across = if (maxX > 0) left / maxX else 0f
        page = to
        asked = null
        // The reader may have moved the margin off the screen.
        left = back?.left ?: (across * maxX)
        top = back?.top ?: if (atEnd) maxY else 0f
        shift = when {
            zoom > 1f -> 0f
            else -> (shift - turned * width).coerceIn(-width.toFloat(), width.toFloat())
        }
    }

    /**
     * The finger lets go of a page that was pulled aside, with [speed]
     * towards the next page. Above [fast] the speed decides where it goes,
     * unless the finger turned round.
     */
    fun letGo(speed: Float, fast: Float) {
        val pulled = shift - grabbed
        when {
            abs(speed) > fast -> if (speed * pulled > 0) turn(if (speed > 0) 1 else -1)
            abs(shift) > width / 2f -> turn(if (shift > 0) 1 else -1)
        }
    }

    override fun place(): Place = asked ?: Place(page, if (width == 0) 0f else top / scale(page))

    override fun progress(): Float =
        if (pages.size == 1) 1f else page.toFloat() / pages.lastIndex

    override fun goTo(place: Place) {
        page = place.page.coerceIn(pages.indices)
        asked = place.copy(page = page)
        shift = 0f
        if (width > 0) move(0f, place.y * scale(page))
    }

    private companion object {
        /** The least part of the screen that is still there after a step: a line or two. */
        const val KEPT = 0.1f
    }
}
