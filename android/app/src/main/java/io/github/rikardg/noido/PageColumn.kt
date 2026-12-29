package io.github.rikardg.noido

/**
 * The pages below each other, and which part of them is on the screen.
 *
 * Every page fills the width between the sides: a wide one among them must not
 * make the others small. [gap] is in pixels and grows with the zoom, so
 * that all of the column is one picture that is made larger.
 */
class PageColumn(private val pages: List<PageSize>, private val gap: Float) : PageLayout {
    /** The top of each page without zoom, and the end of the last. */
    private val tops = DoubleArray(pages.size + 1)
    private val total get() = tops.last() - gap

    /** Between the sides. */
    private var width = 0
    private var side = 0
    private var height = 0

    // In pixels, from the start of the column. Doubles, as a float is off
    // by a pixel or so far into a long document.
    private var left = 0.0
    private var top = 0.0

    /** The place that was asked for, until the reader moves the pages. */
    private var asked: Place? = Place(0, 0f)

    override var zoom = 1f
        private set
    override val x get() = left.toFloat()
    override val y get() = top.toFloat()
    override val maxX get() = mostLeft().toFloat()
    override val maxY get() = mostTop().toFloat()

    private fun mostLeft() = width * (zoom - 1.0)

    private fun mostTop() = maxOf(0.0, total * zoom - height)

    /** The space above a document that is shorter than the screen. */
    private fun above() = maxOf(0.0, (height - total * zoom) / 2)

    override fun scale(page: Int): Float = scaled(page).toFloat()

    private fun scaled(page: Int) = width.toDouble() / pages[page].width * zoom

    override val visible: IntRange
        get() {
            val first = pageAt(top)
            var last = first
            while (last + 1 < pages.size && tops[last + 1] * zoom < top + height) last++
            return first..last
        }

    /** The first page that ends below [y]. */
    private fun pageAt(y: Double): Int {
        var low = 0
        var high = pages.size - 1
        while (low < high) {
            val middle = (low + high) / 2
            if ((tops[middle + 1] - gap) * zoom > y) high = middle else low = middle + 1
        }
        return low
    }

    override fun resize(width: Int, height: Int, side: Int) {
        val between = width - 2 * side
        if (between <= 0 || height <= 0) return
        val place = place()
        if (this.width > 0) left *= between.toDouble() / this.width
        this.width = between
        this.side = side
        this.height = height
        for ((page, size) in pages.withIndex()) {
            tops[page + 1] = tops[page] + size.height * (between.toDouble() / size.width) + gap
        }
        goTo(place)
    }

    override fun scrollTo(toX: Float, toY: Float) {
        if (width == 0) return
        asked = null
        move(toX.toDouble(), toY.toDouble())
    }

    override fun scrollBy(byX: Float, byY: Float) {
        if (width == 0) return
        asked = null
        move(left + byX, top + byY)
    }

    private fun move(toX: Double, toY: Double) {
        left = toX.coerceIn(0.0, mostLeft())
        top = toY.coerceIn(0.0, mostTop())
    }

    override fun zoomBy(factor: Float, focusX: Float, focusY: Float) {
        if (width == 0 || !factor.isFinite()) return
        asked = null
        val pointX = (left + focusX - side) / zoom
        val pointY = (top + focusY - above()) / zoom
        zoom = (zoom * factor).coerceIn(1f, PageLayout.MOST_ZOOM)
        move(pointX * zoom - focusX + side, pointY * zoom - focusY + above())
    }

    override fun area(page: Int): Area {
        return Area(
            left = (side - left).toFloat(),
            top = (tops[page] * zoom - top + above()).toFloat(),
            width = width * zoom,
            height = (pages[page].height * scaled(page)).toFloat(),
        )
    }

    override fun place(): Place = asked ?: run {
        val page = pageAt(top)
        Place(page, (maxOf(0.0, top - tops[page] * zoom) / scaled(page)).toFloat())
    }

    override fun progress(): Float = when {
        width == 0 -> 0f
        // A fling stops on whole pixels, up to one before the end.
        mostTop() - top < 1 -> 1f
        else -> (top / mostTop()).toFloat()
    }

    override fun goTo(place: Place) {
        val page = place.page.coerceIn(pages.indices)
        asked = place.copy(page = page)
        if (width > 0) move(left, tops[page] * zoom + place.y * scaled(page))
    }
}
