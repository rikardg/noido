package io.github.rikardg.noido

import kotlin.math.abs
import kotlin.math.ceil

/**
 * A turn where the pages [above] fade in over those [below], or out again.
 * It is over when [progress] is 1, and undone when it is 0.
 */
class Fade(val below: IntRange, val above: IntRange, val progress: Float)

/**
 * One page at a time, or a pair, and its neighbour while the page is turned.
 *
 * On a screen that is held upright the whole page is there. On its side
 * the page would be small, so it fills the width and is scrolled, until
 * the reader zooms out. A pair is always whole at first.
 */
class PageTurner(
    private val pages: List<PageSize>,
    private val groups: Groups = Groups.single(pages.size),
) : PageLayout {
    /** Which of the [groups] is on the screen. */
    var group = 0
        private set
    private var width = 0
    private var height = 0
    private var side = 0

    /** The width that a page is fitted to. */
    private val between get() = width - 2 * side

    /** From the top left of the page or pair. */
    private var left = 0f
    private var top = 0f

    /** The group that is on its way out, and how far it is scrolled. */
    private class Leaving(val group: Int, val left: Float, val top: Float)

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

    /**
     * Whether a finger began the turn that is under way. One that goes on
     * past the place of the page is a new turn.
     */
    private var swiped = false

    /** What [shift] was when the finger came down. */
    private var grabbed = 0f

    override var kept = 1f
        private set
    override val zoom get() = maxOf(kept, least)
    override val least get() = least(group)
    override val x get() = left
    override val y get() = top
    override val maxX get() = room(wide(group) - between)
    override val maxY get() = room(high(group) - height)

    override val visible: IntRange
        get() = when {
            shift > 0 -> groups[group].first..groups[group + 1].last
            shift < 0 -> groups[group - 1].first..groups[group].last
            else -> groups[group]
        }

    /**
     * The turn that is under way after a tap. Null after a swipe, when the
     * pages slide, as [area] says.
     */
    val fade: Fade?
        get() {
            if (shift == 0f || swiped) return null
            val progress = shift / width + if (shift > 0) 0 else 1
            return Fade(groups[below], groups[below + 1], progress)
        }

    /**
     * The part of the width that the pages slide in. What is beside it stays
     * still. Null if they don't slide.
     */
    val frame: ClosedFloatingPointRange<Float>?
        get() = if (shift == 0f || !swiped) null else frame(below)

    /** The first of the two groups that are on the screen during a turn. */
    private val below get() = if (shift < 0) group - 1 else group

    /** From the left edge to the right edge of what a group and the next one cover. */
    private fun frame(below: Int): ClosedFloatingPointRange<Float> {
        val places = (groups[below].first..groups[below + 1].last).map(::placed)
        return places.minOf { it.left }..places.maxOf { it.left + it.width }
    }

    /** How far [shift] goes from a group to the next one. */
    private fun apart(below: Int) =
        if (swiped) frame(below).run { endInclusive - start } else width.toFloat()

    override fun scale(page: Int): Float = groups.of(page).let { fit(page, it) * maxOf(kept, least(it)) }

    override fun fit(page: Int): Float = fit(page, groups.of(page))

    private fun fit(page: Int, group: Int): Float {
        val size = pages[page]
        // The pages of a pair are equally tall.
        val wide = between / (across(group) * size.height)
        return if (width > height && !groups.paired) wide else minOf(wide, height / size.height)
    }

    /** How wide a group is when it is 1 tall, with the half that is empty. */
    private fun across(group: Int): Float {
        val wide = groups[group].fold(0f) { sum, page -> sum + shape(page) }
        return if (groups.half(group) == Half.None) wide else 2 * wide
    }

    /** How wide a page is when it is 1 tall. */
    private fun shape(page: Int) = pages[page].width / pages[page].height

    private fun high(group: Int) = groups[group].first.let { pages[it].height * scale(it) }

    private fun wide(group: Int) = across(group) * high(group)

    /** The zoom that shows all of a group, on a screen on its side. */
    private fun least(group: Int) = when {
        width == 0 || groups.paired -> 1f
        width <= height -> PageLayout.UPRIGHT_LEAST
        else -> groups[group].first.let { minOf(1f, height / pages[it].height / fit(it)) }
    }

    override fun area(page: Int): Area {
        val away = groups.of(page) - group
        val apart = if (shift == 0f || away == 0) width.toFloat() else apart(below)
        return placed(page).let { it.copy(left = it.left + away * apart - shift) }
    }

    /** Where a page is drawn, which is in its place while it fades. */
    fun drawn(page: Int) = if (fade == null) area(page) else placed(page)

    /** Where a page is on the screen when it isn't being turned. */
    fun placed(page: Int): Area {
        val all = placeOf(groups.of(page))
        return all.copy(left = all.left + startOf(page), width = shape(page) * all.height)
    }

    /** Where a group is on the screen when it isn't being turned. */
    private fun placeOf(group: Int): Area {
        val (wide, high) = wide(group) to high(group)
        val gone = leaving?.takeIf { it.group == group }
        val fromLeft = if (group == this.group) left else gone?.left ?: 0f
        val fromTop = if (group == this.group) top else gone?.top ?: 0f
        return Area(
            left = side + maxOf(0f, (between - wide) / 2) - fromLeft,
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
        val before = left to top
        move(toX, toY)
        if (before != left to top) asked = null
    }

    /** What can be scrolled. A rounding error can't. */
    private fun room(over: Float) = if (over < 0.5f) 0f else over

    /** How far a page is from the left edge of its group. */
    private fun startOf(page: Int): Float {
        val group = groups.of(page)
        val right = groups.half(group) == Half.Right || page > groups[group].first
        return if (right) wide(group) - shape(page) * high(group) else 0f
    }

    override fun scrollBy(byX: Float, byY: Float) = scrollTo(left + byX, top + byY)

    private fun move(toX: Float, toY: Float) {
        left = toX.coerceIn(0f, maxX)
        top = toY.coerceIn(0f, maxY)
    }

    override fun zoomBy(factor: Float, focusX: Float, focusY: Float) {
        if (width == 0 || !factor.isFinite()) return
        settle()
        val before = placeOf(group)
        val old = zoom
        kept = PageLayout.zoomed(kept, least, factor)
        val by = zoom / old
        scrollTo((focusX - before.left) * by - focusX + side, (focusY - before.top) * by - focusY)
    }

    /** Pulls the page aside, as far as there is another. Not one that is zoomed in. */
    fun shiftBy(by: Float) {
        if (width == 0 || zoom > 1f) return
        // Past its place it is a new turn, and only a finger goes there.
        if (shift * (shift + by) <= 0) swiped = true
        val least = if (group > 0) -apart(group - 1) else 0f
        val most = if (group < groups.size - 1) apart(group) else 0f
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
     * Goes [by] groups on, to the top of the page or [atEnd]. What was on the
     * screen stays where it is; taking [shift] to 0 brings in the new page.
     */
    fun turn(by: Int, atEnd: Boolean = false) {
        change(by, atEnd, byFinger = false)
    }

    private fun change(by: Int, atEnd: Boolean = false, byFinger: Boolean = true) {
        val to = (group + by).coerceIn(0, groups.size - 1)
        val turned = to - group
        if (turned == 0) return
        // Else it is the end of the turn that is under way.
        if (shift * turned <= 0) swiped = byFinger
        val apart = apart(minOf(group, to))
        val back = leaving?.takeIf { it.group == to }
        leaving = Leaving(group, left, top)
        val across = if (maxX > 0) left / maxX else 0f
        group = to
        asked = null
        // The reader may have moved the margin off the screen.
        left = back?.left ?: onScreen(across * maxX)
        top = back?.top ?: if (atEnd) maxY else 0f
        shift = when {
            zoom > 1f -> 0f
            else -> (shift - turned * apart).coerceIn(-apart, apart)
        }
    }

    /** The nearest to [left] that shows a page, and not just the empty half beside it. */
    private fun onScreen(left: Float): Float {
        if (groups.half(group) == Half.None) return left
        val page = groups[group].first
        val start = startOf(page)
        val end = start + shape(page) * high(group) - between
        return left.coerceIn(minOf(start, end), maxOf(start, end)).coerceIn(0f, maxX)
    }

    /**
     * The finger lets go of a page that was pulled aside, with [speed]
     * towards the next page. Above [fast] the speed decides where it goes,
     * unless the finger turned round.
     */
    fun letGo(speed: Float, fast: Float) {
        val pulled = shift - grabbed
        when {
            abs(speed) > fast -> if (speed * pulled > 0) change(if (speed > 0) 1 else -1)
            shift != 0f && abs(shift) > apart(below) / 2 -> change(if (shift > 0) 1 else -1)
        }
    }

    override fun place(): Place = asked ?: seen().let {
        Place(it, if (width == 0) 0f else top / scale(it))
    }

    /** The page that has most of the screen. It is the left one when both are there. */
    private fun seen(): Int {
        val (first, last) = groups[group].run { first to last }
        return if (first < last && maxX > 0 && startOf(last) - left < between / 2) last else first
    }

    override fun progress(): Float =
        if (group == groups.size - 1) 1f else groups[group].first.toFloat() / pages.lastIndex

    override fun goTo(place: Place) {
        val page = place.page.coerceIn(pages.indices)
        group = groups.of(page)
        asked = place.copy(page = page)
        shift = 0f
        if (width > 0) move(startOf(page), place.y * scale(page))
    }

    private companion object {
        /** The least part of the screen that is still there after a step: a line or two. */
        const val KEPT = 0.1f
    }
}
