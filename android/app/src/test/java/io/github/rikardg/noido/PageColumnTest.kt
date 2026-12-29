package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PageColumnTest {
    private val close = 0.01f

    /** Three pages of 100 × 200 points, on a screen of 200 × 300 pixels. */
    private fun column(vararg pages: PageSize = Array(3) { PageSize(100f, 200f) }) =
        PageColumn(pages.toList(), gap = 10f).apply { resize(200, 300) }

    private fun assertArea(left: Float, top: Float, width: Float, height: Float, is_: Area) {
        assertEquals(left, is_.left, close)
        assertEquals(top, is_.top, close)
        assertEquals(width, is_.width, close)
        assertEquals(height, is_.height, close)
    }

    @Test
    fun pagesFillTheWidthBelowEachOther() {
        val column = column()
        assertEquals(2f, column.scale(0), close)
        assertArea(0f, 0f, 200f, 400f, column.area(0))
        assertArea(0f, 410f, 200f, 400f, column.area(1))
    }

    @Test
    fun aWidePageDoesNotMakeTheOthersSmall() {
        val column = column(PageSize(100f, 200f), PageSize(400f, 200f), PageSize(50f, 50f))
        assertArea(0f, 0f, 200f, 400f, column.area(0))
        assertArea(0f, 410f, 200f, 100f, column.area(1))
        assertArea(0f, 520f, 200f, 200f, column.area(2))
        assertEquals(0.5f, column.scale(1), close)
        column.goTo(Place(1, 20f))
        assertEquals(-10f, column.area(1).top, close)
        assertEquals(Place(1, 20f), column.place())
    }

    @Test
    fun aDocumentShorterThanTheScreenIsInTheMiddle() {
        val column = column(PageSize(100f, 50f))
        assertArea(0f, 100f, 200f, 100f, column.area(0))
        column.scrollTo(0f, 50f)
        assertArea(0f, 100f, 200f, 100f, column.area(0))
    }

    @Test
    fun scrollingStopsAtTheEnds() {
        val column = column()
        column.scrollTo(50f, 5000f)
        assertEquals(0f, column.x, close)
        // Three pages and two gaps, without the last screen.
        assertEquals(1220f - 300f, column.y, close)
        assertEquals(column.maxY, column.y, close)
        column.scrollTo(-5f, -5f)
        assertEquals(0f, column.y, close)
    }

    @Test
    fun onlyPagesOnTheScreenAreVisible() {
        val column = column()
        assertEquals(0..0, column.visible)
        column.scrollTo(0f, 300f)
        assertEquals(0..1, column.visible)
        // In the gap after the first page, and past it.
        column.scrollTo(0f, 401f)
        assertEquals(1..1, column.visible)
        column.scrollTo(0f, 5000f)
        assertEquals(2..2, column.visible)
    }

    @Test
    fun zoomingKeepsThePointBetweenTheFingers() {
        val column = column()
        column.scrollTo(0f, 500f)
        val before = column.area(1)
        val (x, y) = 150f to 100f
        column.zoomBy(2f, x, y)
        val after = column.area(1)
        assertEquals((x - before.left) / before.width, (x - after.left) / after.width, close)
        assertEquals((y - before.top) / before.height, (y - after.top) / after.height, close)
        assertEquals(2f, column.zoom, close)
        assertEquals(4f, column.scale(0), close)
        assertEquals(200f, column.maxX, close)
    }

    @Test
    fun pagesAreClearOfTheCamera() {
        val column = column()
        column.resize(400, 300, side = 50)
        assertArea(50f, 0f, 300f, 600f, column.area(0))
        assertArea(50f, 610f, 300f, 600f, column.area(1))
        assertEquals(0f, column.maxX, close)
        column.zoomBy(2f, 200f, 90f)
        assertArea(-100f, -90f, 600f, 1200f, column.area(0))
        column.scrollBy(-900f, 0f)
        assertEquals(50f, column.area(0).left, close)
        column.scrollBy(900f, 0f)
        assertEquals(350f, column.area(0).run { left + width }, close)
    }

    @Test
    fun aZoomedPageStaysWhereItIsSidewaysWhenTheCameraMoves() {
        val column = column()
        column.zoomBy(2f, 100f, 0f)
        column.resize(400, 300, side = 50)
        assertEquals(-100f, column.area(0).left, close)
    }

    @Test
    fun aScreenOnItsSideZoomsOutUntilAPageFits() {
        val column = column()
        column.resize(400, 300, side = 50)
        column.scrollTo(0f, 610f)
        column.zoomBy(0.8f, 200f, 0f)
        assertArea(80f, 0f, 240f, 480f, column.area(1))
        assertEquals(0f, column.maxX, 0f)
        column.zoomBy(0.1f, 200f, 0f)
        assertArea(125f, 0f, 150f, 300f, column.area(1))
        assertEquals(column.least, column.zoom, 0f)
        column.zoomBy(1.2f, 200f, 0f)
        assertEquals(0.6f, column.zoom, close)
    }

    @Test
    fun aZoomInFromAWholePageKeepsWhatIsUnderTheFingers() {
        val column = column()
        column.resize(400, 300, side = 50)
        column.zoomBy(0.1f, 200f, 0f)
        // 50 of its 150 pixels from the left, and then 200 of 600.
        column.zoomBy(4f, 175f, 0f)
        assertEquals(-25f, column.area(0).left, close)
    }

    @Test
    fun aKeptZoomIsThereFromTheStart() {
        val column = PageColumn(List(4) { PageSize(100f, 200f) }, gap = 10f)
        column.goTo(Place(2, 50f))
        column.resize(200, 300, zoom = 2f)
        assertArea(-100f, -200f, 400f, 800f, column.area(2))
        assertEquals(2f, column.kept, 0f)
        column.resize(400, 300, zoom = 0f)
        assertArea(125f, -75f, 150f, 300f, column.area(2))
        assertEquals(Place(2, 50f), column.place())
    }

    @Test
    fun aVeryLongPageDoesNotMakeTheOthersTiny() {
        val column = column(PageSize(100f, 200f), PageSize(100f, 20000f))
        column.resize(400, 300)
        column.zoomBy(0.001f, 200f, 0f)
        assertEquals(PageColumn.LEAST_ZOOM, column.zoom, close)
    }

    @Test
    fun zoomHasLimits() {
        val column = column()
        column.zoomBy(0.1f, 0f, 0f)
        assertEquals(0.5f, column.zoom, close)
        assertArea(50f, 0f, 100f, 200f, column.area(0))
        assertArea(50f, 205f, 100f, 200f, column.area(1))
        column.zoomBy(1000f, 0f, 0f)
        assertEquals(PageLayout.MOST_ZOOM, column.zoom, close)
        column.zoomBy(Float.NaN, 0f, 0f)
        assertEquals(PageLayout.MOST_ZOOM, column.zoom, close)
    }

    @Test
    fun aTurnedScreenKeepsThePlaceAtTheTop() {
        val column = column()
        column.scrollTo(0f, 510f)
        assertEquals(1, column.place().page)
        assertEquals(50f, column.place().y, close)
        column.resize(300, 200)
        assertEquals(1, column.place().page)
        assertEquals(50f, column.place().y, close)
        assertArea(0f, -150f, 300f, 600f, column.area(1))
    }

    @Test
    fun aPlaceThatWasGoneToBeforeTheScreenHasASizeIsKept() {
        val column = PageColumn(List(3) { PageSize(100f, 200f) }, gap = 10f)
        column.goTo(Place(1, 20f))
        assertEquals(Place(1, 20f), column.place())
        column.resize(200, 300)
        assertArea(0f, -40f, 200f, 400f, column.area(1))
    }

    @Test
    fun aPlaceInAGapIsTheTopOfTheNextPage() {
        val column = column()
        column.scrollTo(0f, 405f)
        assertEquals(Place(1, 0f), column.place())
    }

    @Test
    fun manyPagesAreExact() {
        val column = PageColumn(List(5000) { PageSize(100f, 200f) }, gap = 10f)
        column.resize(200, 300)
        column.goTo(Place(4000, 30f))
        assertTrue(column.visible.first == 4000)
        assertEquals(-60f, column.area(4000).top, 0.3f)
    }

    @Test
    fun smallStepsCountFarIntoALongDocument() {
        val column = PageColumn(List(5000) { PageSize(100f, 200f) }, gap = 10f)
        column.resize(1000, 2000)
        column.zoomBy(8f, 0f, 0f)
        column.goTo(Place(4000, 30f))
        val before = column.area(4000).top
        repeat(100) { column.scrollBy(0f, 1f) }
        assertEquals(before - 100f, column.area(4000).top, 0.1f)
    }

    @Test
    fun progressGoesFromTheStartToTheEnd() {
        val column = column()
        assertEquals(0f, column.progress(), 0f)
        column.scrollTo(0f, column.maxY / 2)
        assertEquals(0.5f, column.progress(), close)
        column.scrollTo(0f, column.maxY)
        assertEquals(1f, column.progress(), 0f)
        column.zoomBy(2f, 0f, 300f)
        assertEquals(1f, column.progress(), close)
    }

    @Test
    fun aDocumentThatFitsOnTheScreenIsReadAtOnce() =
        assertEquals(1f, column(PageSize(100f, 50f)).progress(), 0f)

    /** The scroller stops on whole pixels, and most columns end between two. */
    @Test
    fun aFlingToTheEndIsAllTheWay() {
        val column = column(*Array(20) { PageSize(595.3f, 841.9f) })
        assertTrue("${column.maxY}", column.maxY % 1 > 0.1f)
        column.scrollTo(0f, column.maxY.toInt().toFloat())
        assertEquals(1f, column.progress(), 0f)
        column.scrollBy(0f, -5f)
        assertTrue(column.progress() < 1f)
    }
}
