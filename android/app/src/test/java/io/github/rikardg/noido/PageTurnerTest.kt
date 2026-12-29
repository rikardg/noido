package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageTurnerTest {
    private val close = 0.01f

    /** Pages of 100 × 200 points, on a screen of 200 × 300 pixels. */
    private fun turner(vararg pages: PageSize = Array(4) { PageSize(100f, 200f) }) =
        PageTurner(pages.toList()).apply { resize(200, 300) }

    private fun assertArea(left: Float, top: Float, width: Float, height: Float, is_: Area) {
        assertEquals(left, is_.left, close)
        assertEquals(top, is_.top, close)
        assertEquals(width, is_.width, close)
        assertEquals(height, is_.height, close)
    }

    @Test
    fun aWholePageIsInTheMiddleOfAnUprightScreen() {
        val turner = turner(PageSize(100f, 200f), PageSize(200f, 100f))
        assertArea(25f, 0f, 150f, 300f, turner.area(0))
        turner.turn(1)
        turner.settle()
        assertArea(0f, 100f, 200f, 100f, turner.area(1))
        assertEquals(1..1, turner.visible)
    }

    @Test
    fun aScreenOnItsSideIsFilledAndScrolled() {
        val turner = turner()
        turner.resize(400, 300)
        assertArea(0f, 0f, 400f, 800f, turner.area(0))
        assertEquals(500f, turner.maxY, close)
        turner.scrollBy(0f, 900f)
        assertEquals(-500f, turner.area(0).top, close)
        assertEquals(Place(0, 125f), turner.place())
        turner.turn(1)
        turner.settle()
        assertEquals(Place(1, 0f), turner.place())
    }

    @Test
    fun turningStopsAtTheFirstAndTheLastPage() {
        val turner = turner()
        turner.turn(-1)
        assertEquals(Place(0, 0f), turner.place())
        assertEquals(0f, turner.shift, 0f)
        turner.turn(3)
        turner.settle()
        turner.turn(1)
        assertEquals(3, turner.place().page)
        assertEquals(0f, turner.shift, 0f)
        assertEquals(3..3, turner.visible)
    }

    @Test
    fun aTurnMovesTheNextPageInFromTheSide() {
        val turner = turner()
        turner.turn(1)
        // It counts at once, and is still to come in.
        assertEquals(1, turner.place().page)
        assertEquals(0..1, turner.visible)
        assertEquals(25f, turner.area(0).left, close)
        assertEquals(225f, turner.area(1).left, close)
        turner.shiftBy(150f)
        assertEquals(75f, turner.area(1).left, close)
        turner.settle()
        assertEquals(25f, turner.area(1).left, close)
        assertEquals(1..1, turner.visible)
    }

    @Test
    fun quickTurnsAllCount() {
        val turner = turner()
        repeat(3) { turner.turn(1) }
        assertEquals(3, turner.place().page)
        assertEquals(2..3, turner.visible)
        // The last one comes in from the side, not from three pages away.
        assertEquals(225f, turner.area(3).left, close)
        turner.turn(-1)
        assertEquals(2, turner.place().page)
    }

    @Test
    fun aPageFollowsTheFinger() {
        val turner = turner()
        turner.shiftBy(50f)
        assertEquals(0..1, turner.visible)
        assertEquals(-25f, turner.area(0).left, close)
        // Right behind it.
        assertEquals(125f, turner.area(1).left, close)
        assertEquals(0, turner.place().page)
    }

    @Test
    fun thereIsNothingToPullInAtTheEnds() {
        val turner = turner()
        turner.shiftBy(-50f)
        assertEquals(0f, turner.shift, 0f)
        turner.goTo(Place(3, 0f))
        turner.shiftBy(50f)
        assertEquals(0f, turner.shift, 0f)
        turner.shiftBy(-900f)
        assertEquals(2..3, turner.visible)
    }

    @Test
    fun aPageThatIsLetGoGoesOnOrBack() {
        // How far it was pulled, how fast it moved on, and where that ends.
        for ((far, speed, page) in listOf(
            Triple(40f, 0f, 1), Triple(120f, 0f, 2), Triple(40f, 900f, 2), Triple(120f, -900f, 1),
            Triple(-40f, 0f, 1), Triple(-120f, 0f, 0), Triple(-40f, -900f, 0), Triple(-120f, 900f, 1),
            Triple(0f, 900f, 1),
        )) {
            val turner = turner()
            turner.goTo(Place(1, 0f))
            turner.shiftBy(far)
            val before = turner.area(1).left
            turner.letGo(speed, fast = 500f)
            assertEquals("$far $speed", page, turner.place().page)
            assertEquals("it jumped", before, turner.area(1).left, close)
        }
    }

    @Test
    fun aZoomKeepsWhatIsUnderTheFingers() {
        val turner = turner()
        turner.zoomBy(2f, 100f, 90f)
        assertArea(-50f, -90f, 300f, 600f, turner.area(0))
        turner.scrollBy(-500f, -500f)
        assertArea(0f, 0f, 300f, 600f, turner.area(0))
        turner.zoomBy(0.5f, 0f, 0f)
        assertArea(25f, 0f, 150f, 300f, turner.area(0))
    }

    @Test
    fun aPageOnAScreenOnItsSideIsClearOfTheCamera() {
        val turner = turner()
        turner.resize(400, 300, side = 50)
        assertArea(50f, 0f, 300f, 600f, turner.area(0))
        assertEquals(0f, turner.maxX, close)
        turner.turn(1)
        // The other one is off the screen, and not just beside the camera.
        assertEquals(450f, turner.area(1).left, close)
        turner.settle()
        assertArea(50f, 0f, 300f, 600f, turner.area(1))
    }

    @Test
    fun bothSidesOfAZoomedPageCanBeMovedClearOfTheCamera() {
        val turner = turner()
        turner.resize(400, 300, side = 50)
        turner.zoomBy(2f, 200f, 90f)
        assertArea(-100f, -90f, 600f, 1200f, turner.area(0))
        turner.scrollBy(-900f, 0f)
        assertEquals(50f, turner.area(0).left, close)
        turner.scrollBy(900f, 0f)
        assertEquals(350f, turner.area(0).run { left + width }, close)
    }

    @Test
    fun aScreenOnItsSideZoomsOutToTheWholePage() {
        val turner = turner()
        turner.resize(400, 300, side = 50)
        turner.zoomBy(0.8f, 200f, 0f)
        assertArea(80f, 0f, 240f, 480f, turner.area(0))
        assertEquals(0.8f, turner.zoom, close)
        assertEquals(180f, turner.maxY, close)
        turner.zoomBy(0.1f, 200f, 0f)
        assertArea(125f, 0f, 150f, 300f, turner.area(0))
        assertEquals(turner.least, turner.zoom, 0f)
        assertEquals(0.5f, turner.zoom, close)
        // There is no more of it, so a tap turns the page.
        assertEquals(null, turner.step(1))
        // It grows with the fingers at once.
        turner.zoomBy(1.2f, 200f, 0f)
        assertEquals(0.6f, turner.zoom, close)
    }

    @Test
    fun aZoomInFromAWholePageKeepsWhatIsUnderTheFingers() {
        val turner = turner()
        turner.resize(400, 300, side = 50)
        turner.zoomBy(0.1f, 200f, 0f)
        // 50 of its 150 pixels from the left, and then 200 of 600.
        turner.zoomBy(4f, 175f, 0f)
        assertEquals(-25f, turner.area(0).left, close)
    }

    @Test
    fun aPageThatIsZoomedOutIsPulledAndTurned() {
        val turner = turner()
        turner.resize(400, 300)
        turner.zoomBy(0.8f, 200f, 0f)
        turner.shiftBy(50f)
        assertEquals(0..1, turner.visible)
        turner.settle()
        turner.turn(1)
        assertEquals(-400f, turner.shift, 0f)
        turner.settle()
        assertArea(40f, 0f, 320f, 640f, turner.area(1))
    }

    @Test
    fun wholePagesOfAnySizeStayWholeWhenTheyAreTurned() {
        val turner = turner(PageSize(100f, 200f), PageSize(100f, 220f), PageSize(100f, 80f), PageSize(400f, 100f))
        turner.resize(400, 300)
        turner.zoomBy(0.1f, 200f, 0f)
        assertArea(125f, 0f, 150f, 300f, turner.area(0))
        turner.turn(1)
        turner.settle()
        assertEquals(300f, turner.area(1).height, close)
        assertEquals(0f, turner.maxY, close)
        turner.turn(1)
        turner.settle()
        // No smaller than it has to be, and never wider than the screen.
        assertArea(12.5f, 0f, 375f, 300f, turner.area(2))
        turner.turn(1)
        turner.settle()
        assertArea(0f, 100f, 400f, 100f, turner.area(3))
        assertEquals(1f, turner.zoom, 0f)
        // Pinching a page that is whole already leaves the others alone.
        turner.zoomBy(0.5f, 200f, 0f)
        turner.goTo(Place(0, 0f))
        assertEquals(300f, turner.area(0).height, close)
    }

    @Test
    fun anUprightScreenZoomsOutToHalf() {
        val turner = turner(PageSize(100f, 200f), PageSize(200f, 100f))
        assertEquals(0.5f, turner.least, 0f)
        turner.zoomBy(0.1f, 100f, 0f)
        assertArea(62.5f, 75f, 75f, 150f, turner.area(0))
        turner.turn(1)
        turner.settle()
        assertArea(50f, 125f, 100f, 50f, turner.area(1))
        turner.zoomBy(2f, 100f, 0f)
        assertEquals(1f, turner.zoom, 0f)
    }

    @Test
    fun aZoomBackToTheWidthIsExact() {
        for (steps in 1..50) {
            val turner = turner()
            turner.resize(400, 300)
            turner.zoomBy(0.5f + steps / 101f, 200f, 0f)
            turner.zoomBy(1f / turner.zoom, 200f, 0f)
            assertEquals(1f, turner.zoom, 0f)
        }
    }

    @Test
    fun aKeptZoomIsThereFromTheStart() {
        val turner = PageTurner(List(4) { PageSize(100f, 200f) })
        turner.goTo(Place(2, 50f))
        turner.resize(200, 300, zoom = 2f)
        // In the middle, as the reader may have zoomed in past the margins.
        assertArea(-50f, -150f, 300f, 600f, turner.area(2))
        assertEquals(2f, turner.kept, 0f)
        // The least, whatever that is there.
        turner.resize(400, 300, zoom = 0f)
        assertArea(125f, 0f, 150f, 300f, turner.area(2))
        assertEquals(Place(2, 50f), turner.place())
        turner.resize(200, 300, zoom = Float.NaN)
        assertEquals(1f, turner.zoom, 0f)
        turner.resize(200, 300, zoom = 99f)
        assertEquals(PageLayout.MOST_ZOOM, turner.zoom, 0f)
    }

    @Test
    fun aZoomDuringATurnPutsThePageInItsPlace() {
        val turner = turner()
        turner.turn(1)
        turner.zoomBy(2f, 100f, 90f)
        assertEquals(1..1, turner.visible)
        assertArea(-50f, -90f, 300f, 600f, turner.area(1))
    }

    @Test
    fun aZoomedPageIsNotPulledButTurned() {
        val turner = turner()
        turner.zoomBy(2f, 100f, 90f)
        turner.shiftBy(50f)
        assertEquals(0..0, turner.visible)
        turner.turn(1)
        assertEquals(1..1, turner.visible)
        assertEquals(2f, turner.zoom, close)
        // From its top, and as far sideways: it may be the margins that are cut away.
        assertArea(-50f, 0f, 300f, 600f, turner.area(1))
    }

    @Test
    fun aPlaceStaysUntilTheReaderMoves() {
        val column = PageColumn(List(4) { PageSize(100f, 200f) }, gap = 10f)
        column.resize(200, 300)
        column.goTo(Place(2, 60f))
        val turner = PageTurner(List(4) { PageSize(100f, 200f) })
        turner.goTo(column.place())
        turner.resize(200, 300)
        assertEquals(2..2, turner.visible)
        assertEquals(Place(2, 60f), turner.place())
        turner.resize(400, 300)
        assertEquals(-240f, turner.area(2).top, close)
        turner.resize(200, 300)
        assertEquals(Place(2, 60f), turner.place())
    }

    @Test
    fun progressIsThePageAmongAll() {
        val turner = turner()
        assertEquals(0f, turner.progress(), 0f)
        turner.goTo(Place(3, 0f))
        assertEquals(1f, turner.progress(), 0f)
        assertEquals(1f, turner(PageSize(100f, 200f)).progress(), 0f)
    }

    @Test
    fun nothingBreaksBeforeThereIsASize() {
        val turner = PageTurner(listOf(PageSize(100f, 200f), PageSize(100f, 200f)))
        turner.shiftBy(10f)
        turner.zoomBy(2f, 1f, 1f)
        turner.turn(1)
        turner.letGo(900f, fast = 500f)
        turner.resize(200, 300)
        assertTrue(turner.place().page in 0..1)
        assertEquals(1f, turner.zoom, 0f)
    }

    @Test
    fun aScrolledPageLeavesAsItWas() {
        val turner = turner()
        turner.resize(400, 300)
        turner.scrollBy(0f, 250f)
        turner.turn(1)
        assertArea(0f, -250f, 400f, 800f, turner.area(0))
        assertArea(400f, 0f, 400f, 800f, turner.area(1))
        turner.shiftBy(100f)
        assertArea(-100f, -250f, 400f, 800f, turner.area(0))
        // The reader changes their mind.
        turner.turn(-1)
        assertArea(-100f, -250f, 400f, 800f, turner.area(0))
    }

    @Test
    fun aPageThatIsPulledInAgainIsAtItsTop() {
        val turner = turner()
        turner.resize(400, 300)
        for (end in listOf<() -> Unit>({ turner.settle() }, { turner.shiftBy(400f) }, { turner.goTo(Place(1, 0f)) })) {
            turner.goTo(Place(0, 60f))
            turner.scrollBy(0f, 10f)
            turner.turn(1)
            end()
            turner.shiftBy(-100f)
            assertEquals(0f, turner.area(0).top, close)
        }
    }

    @Test
    fun aSwipeDuringATurnCountsByItself() {
        // Where the page still was, how far the finger went, and how fast.
        for ((left, far, speed, page) in listOf(
            listOf(-150f, 50f, 900f, 2f), listOf(-50f, 50f, 900f, 2f), listOf(-50f, 100f, 900f, 2f),
            listOf(-100f, -50f, -900f, 0f), listOf(-100f, 50f, -900f, 1f), listOf(-150f, 50f, 0f, 1f),
        )) {
            val turner = turner()
            turner.turn(1)
            turner.shiftBy(left + 200)
            turner.grab()
            turner.shiftBy(far)
            turner.letGo(speed, fast = 500f)
            assertEquals("$left $far $speed", page.toInt(), turner.place().page)
        }
    }

    @Test
    fun aPageThatIsHigherThanTheScreenIsReadInSteps() {
        val turner = turner()
        turner.resize(400, 300)
        val tops = generateSequence { turner.step(1)?.also { turner.scrollTo(0f, it) } }.toList()
        // Steps of 270 would keep a tenth in view, and leave a shorter one.
        assertEquals(listOf(250f, 500f), tops)
        val back = generateSequence { turner.step(-1)?.also { turner.scrollTo(0f, it) } }.toList()
        assertEquals(listOf(250f, 0f), back)
    }

    @Test
    fun theStepsAreEvenFromWhereTheReaderHasScrolledTo() {
        val turner = turner()
        turner.resize(400, 300)
        turner.scrollTo(0f, 100f)
        assertEquals(300f, turner.step(1)!!, close)
        // It fits exactly, but for the rounding.
        turner.scrollTo(0f, 229.999f)
        assertEquals(500f, turner.step(1)!!, close)
        assertEquals(0f, turner.step(-1)!!, close)
    }

    @Test
    fun aWholePageHasNoSteps() {
        val turner = turner()
        assertEquals(null, turner.step(1))
        assertEquals(null, turner.step(-1))
    }

    @Test
    fun aPageCanBeEnteredAtItsEnd() {
        val turner = turner()
        turner.resize(400, 300)
        turner.goTo(Place(2, 0f))
        turner.turn(-1, atEnd = true)
        assertArea(-400f, -500f, 400f, 800f, turner.area(1))
        turner.settle()
        turner.turn(-1)
        turner.settle()
        assertEquals(Place(0, 0f), turner.place())
    }

    @Test
    fun aNarrowerPageIsAsFarSidewaysAsItCanBe() {
        val turner = turner(PageSize(100f, 200f), PageSize(80f, 200f))
        turner.zoomBy(2f, 0f, 0f)
        turner.scrollTo(50f, 0f)
        turner.turn(1)
        // Both are in the middle of what doesn't fit: 100 pixels, and 40.
        assertEquals(20f, turner.x, close)
    }

    /** The same pages in pairs, on a screen of 400 × 300. */
    private fun pairs(
        vararg pages: PageSize = Array(6) { PageSize(100f, 200f) },
        firstAlone: Boolean = false,
        side: Int = 0,
    ) = PageTurner(pages.toList(), Groups.pairs(pages.toList(), firstAlone)).apply { resize(400, 300, side) }

    @Test
    fun aPairIsWholeInTheMiddleAndItsPagesTouch() {
        val turner = pairs()
        assertEquals(0..1, turner.visible)
        assertArea(50f, 0f, 150f, 300f, turner.area(0))
        assertArea(200f, 0f, 150f, 300f, turner.area(1))
        assertEquals(1f, turner.zoom, 0f)
        assertEquals(1f, turner.least, 0f)
        assertEquals(0f, turner.maxX, close)
        assertEquals(0f, turner.maxY, close)
    }

    @Test
    fun aPairKeepsClearOfTheSides() {
        val turner = pairs(side = 60)
        assertArea(60f, 10f, 140f, 280f, turner.area(0))
        assertArea(200f, 10f, 140f, 280f, turner.area(1))
    }

    @Test
    fun thePagesOfAPairAreEquallyTall() {
        val turner = pairs(PageSize(100f, 200f), PageSize(50f, 100f))
        assertArea(50f, 0f, 150f, 300f, turner.area(0))
        assertArea(200f, 0f, 150f, 300f, turner.area(1))
        assertEquals(1.5f, turner.scale(0), close)
        assertEquals(3f, turner.scale(1), close)
    }

    @Test
    fun aPageWithoutAPartnerIsAsLargeAsInAPair() {
        val turner = pairs(*Array(4) { PageSize(100f, 200f) }, firstAlone = true)
        assertArea(200f, 0f, 150f, 300f, turner.area(0))
        turner.turn(2)
        turner.settle()
        assertEquals(3..3, turner.visible)
        assertArea(50f, 0f, 150f, 300f, turner.area(3))
    }

    @Test
    fun aWidePageIsWholeInTheMiddle() {
        val turner = pairs(PageSize(200f, 100f), PageSize(100f, 200f))
        assertArea(0f, 50f, 400f, 200f, turner.area(0))
    }

    @Test
    fun pairsAreTurnedTogether() {
        val turner = pairs()
        turner.turn(1)
        assertEquals(0..3, turner.visible)
        assertEquals(450f, turner.area(2).left, close)
        assertEquals(600f, turner.area(3).left, close)
        assertEquals(50f, turner.area(0).left, close)
        turner.settle()
        assertEquals(2..3, turner.visible)
        assertEquals(Place(2, 0f), turner.place())
        turner.turn(1)
        turner.settle()
        turner.turn(1)
        assertEquals(4..5, turner.visible)
        assertEquals(1f, turner.progress(), 0f)
        turner.shiftBy(100f)
        assertEquals(0f, turner.shift, 0f)
    }

    @Test
    fun aPairIsZoomedAsOnePage() {
        val turner = pairs()
        turner.zoomBy(2f, 200f, 0f)
        assertArea(-100f, 0f, 300f, 600f, turner.area(0))
        assertArea(200f, 0f, 300f, 600f, turner.area(1))
        assertEquals(200f, turner.maxX, close)
        assertEquals(300f, turner.maxY, close)
        // The other way is the same, and it can't be smaller than whole.
        turner.zoomBy(0.1f, 200f, 0f)
        assertEquals(1f, turner.zoom, 0f)
        assertEquals(1f, turner.kept, 0f)
        assertArea(50f, 0f, 150f, 300f, turner.area(0))
    }

    @Test
    fun theOtherPageOfAPairIsTheSameGroup() {
        val turner = pairs()
        turner.goTo(Place(3, 40f))
        assertEquals(1, turner.group)
        assertEquals(Place(3, 40f), turner.place())
        assertEquals(2..3, turner.visible)
        turner.goTo(Place(2, 0f))
        assertEquals(1, turner.group)
        turner.goTo(Place(3, 40f))
        // There is nothing to move here, so it is still that one.
        turner.scrollBy(0f, 5f)
        assertEquals(Place(3, 40f), turner.place())
    }

    @Test
    fun inAPairThatIsZoomedInThePageIsGoneTo() {
        val turner = pairs()
        turner.zoomBy(4f, 200f, 0f)
        turner.goTo(Place(3, 40f))
        assertEquals(0f, turner.area(3).left, close)
        turner.goTo(Place(2, 40f))
        assertEquals(0f, turner.area(2).left, close)
    }

    @Test
    fun inAPairThatIsZoomedInThePageThatIsSeenCounts() {
        val turner = pairs()
        turner.zoomBy(4f, 0f, 0f)
        turner.scrollTo(790f, 60f)
        assertEquals(Place(1, 10f), turner.place())
        turner.scrollTo(390f, 60f)
        assertEquals(Place(0, 10f), turner.place())
    }

    @Test
    fun aPageWithoutAPartnerIsOnTheScreenAfterATurn() {
        val turner = pairs(*Array(4) { PageSize(100f, 200f) }, firstAlone = true)
        turner.zoomBy(4f, 0f, 0f)
        turner.goTo(Place(0, 0f))
        assertEquals(0f, turner.area(0).left, close)
        turner.goTo(Place(1, 0f))
        turner.turn(-1)
        assertEquals(0f, turner.area(0).left, close)
        turner.goTo(Place(2, 0f))
        turner.scrollTo(turner.maxX, 0f)
        turner.turn(1)
        assertEquals(400f, turner.area(3).run { left + width }, close)
    }

    @Test
    fun aRoundingErrorIsNoRoomToScroll() {
        for (width in 300..2200) {
            val turner = PageTurner(listOf(PageSize(595f, 842f))).apply { resize(width, 3000) }
            assertEquals("$width", 0f, turner.maxX, 0f)
        }
    }

    private fun assertFade(below: IntRange, above: IntRange, progress: Float, fade: Fade?) {
        assertEquals(below to above, fade?.run { this.below to this.above })
        assertEquals(progress, fade!!.progress, close)
    }

    @Test
    fun withRoomBesideThePagesTheNextOneFadesInOverTheOther() {
        val turner = pairs()
        assertNull(turner.fade)
        turner.turn(1)
        assertFade(0..1, 2..3, 0f, turner.fade)
        turner.shiftBy(100f)
        assertFade(0..1, 2..3, 0.25f, turner.fade)
        assertNull(turner.frame)
        // The pages themselves stay where they are.
        assertArea(50f, 0f, 150f, 300f, turner.placed(0))
        assertArea(200f, 0f, 150f, 300f, turner.placed(3))
        turner.settle()
        assertNull(turner.fade)
    }

    @Test
    fun goingBackThePageOnTopFadesOut() {
        val turner = pairs()
        turner.goTo(Place(2, 0f))
        turner.turn(-1)
        turner.shiftBy(-100f)
        assertFade(0..1, 2..3, 0.75f, turner.fade)
    }

    @Test
    fun aSwipeMovesThePagesInsideTheirOwnFrame() {
        val turner = pairs()
        assertNull(turner.frame)
        turner.shiftBy(100f)
        assertNull(turner.fade)
        assertEquals(50f..350f, turner.frame)
        // They follow the finger, and the next pair is right behind.
        assertArea(-50f, 0f, 150f, 300f, turner.area(0))
        assertArea(250f, 0f, 150f, 300f, turner.area(2))
        turner.shiftBy(1000f)
        assertArea(50f, 0f, 150f, 300f, turner.area(2))
        turner.shiftBy(-140f)
        // More than half the frame, but less than half the screen.
        turner.letGo(0f, 10f)
        assertEquals(1, turner.group)
        assertEquals(50f..350f, turner.frame)
        assertArea(190f, 0f, 150f, 300f, turner.area(2))
        assertArea(-110f, 0f, 150f, 300f, turner.area(0))
        turner.settle()
        assertNull(turner.frame)
    }

    @Test
    fun theFrameHasRoomForBothGroups() {
        val turner = pairs(*Array(3) { PageSize(200f, 300f) }, firstAlone = true)
        turner.shiftBy(50f)
        // The cover is on the right, and the pair takes all of the width.
        assertEquals(0f..400f, turner.frame)
        assertArea(150f, 0f, 200f, 300f, turner.area(0))
        assertArea(350f, 0f, 200f, 300f, turner.area(1))
    }

    @Test
    fun aTurnGoesOnTheWayItBegan() {
        val turner = pairs()
        turner.turn(1)
        turner.shiftBy(100f)
        turner.grab()
        turner.shiftBy(100f)
        assertFade(0..1, 2..3, 0.5f, turner.fade)
        // Past its place it is a new turn, made by the finger.
        turner.shiftBy(300f)
        assertNull(turner.fade)
        assertEquals(50f..350f, turner.frame)
        turner.turn(1)
        assertNull(turner.fade)
        turner.settle()
        turner.turn(-1)
        assertNull(turner.frame)
        assertTrue(turner.fade != null)
    }

    @Test
    fun aFlingFromThePlaceOfThePageIsASwipeToo() {
        val turner = pairs()
        turner.goTo(Place(2, 0f))
        turner.shiftBy(-50f)
        turner.grab()
        turner.shiftBy(50f)
        turner.letGo(100f, 10f)
        assertEquals(2, turner.group)
        assertNull(turner.fade)
        assertEquals(50f..350f, turner.frame)
    }

    @Test
    fun aTapFadesHoweverWideThePagesAre() {
        val (full, nearly, narrow) = listOf(200f, 195f, 100f).map { PageSize(it, 300f) }
        for (pages in listOf(listOf(full, full), listOf(full, narrow), listOf(narrow, full), listOf(nearly, nearly))) {
            val turner = turner(*pages.toTypedArray())
            turner.turn(1)
            assertFade(0..0, 1..1, 0f, turner.fade)
            assertNull("$pages", turner.frame)
        }
    }

    @Test
    fun aSwipeTakesAlongNoMoreThanThePagesCover() {
        val (full, nearly, narrow) = listOf(200f, 195f, 100f).map { PageSize(it, 300f) }
        for (pages in listOf(listOf(full, full), listOf(full, narrow), listOf(narrow, full))) {
            val turner = turner(*pages.toTypedArray())
            turner.shiftBy(50f)
            assertEquals("$pages", 0f..200f, turner.frame)
        }
        val turner = turner(nearly, nearly)
        turner.shiftBy(50f)
        assertEquals(2.5f..197.5f, turner.frame)
        assertArea(147.5f, 0f, 195f, 300f, turner.area(1))
    }

    @Test
    fun inLandscapeATapFadesPagesThatFillTheWidthToo() {
        val turner = pairs(*Array(4) { PageSize(200f, 300f) })
        turner.turn(1)
        assertFade(0..1, 2..3, 0f, turner.fade)
        turner.settle()
        // A swipe takes the whole screen along, as there is nothing beside them.
        turner.shiftBy(-100f)
        assertNull(turner.fade)
        assertEquals(0f..400f, turner.frame)
        assertArea(100f, 0f, 200f, 300f, turner.area(2))
        assertArea(-300f, 0f, 200f, 300f, turner.area(0))
    }

    @Test
    fun aThinStripBesideThePagesStaysStillInASwipe() {
        val turner = pairs(*Array(4) { PageSize(197f, 300f) })
        turner.shiftBy(100f)
        assertEquals(3f, turner.frame!!.start, close)
        assertEquals(397f, turner.frame!!.endInclusive, close)
        assertArea(297f, 0f, 197f, 300f, turner.area(2))
    }

    @Test
    fun aTallPageInLandscapeFadesWhereItWasScrolled() {
        val turner = PageTurner(List(2) { PageSize(100f, 200f) }).apply { resize(400, 300) }
        turner.scrollTo(0f, 500f)
        turner.turn(1)
        assertFade(0..0, 1..1, 0f, turner.fade)
        assertArea(0f, -500f, 400f, 800f, turner.placed(0))
        assertArea(0f, 0f, 400f, 800f, turner.placed(1))
    }

    @Test
    fun aFlingDuringTheFadeOfATapIsASwipe() {
        val turner = pairs()
        turner.turn(1)
        turner.shiftBy(300f)
        turner.grab()
        turner.shiftBy(60f)
        turner.letGo(100f, 10f)
        assertEquals(2, turner.group)
        assertNull(turner.fade)
        assertEquals(50f..350f, turner.frame)
        assertArea(350f, 0f, 150f, 300f, turner.area(4))
    }

    @Test
    fun aFlingPastTheEndLeavesTheFadeAsItIs() {
        val turner = PageTurner(List(4) { PageSize(100f, 200f) }, Groups.pairs(List(4) { PageSize(100f, 200f) }, false))
        turner.resize(400, 300)
        turner.turn(1)
        turner.shiftBy(300f)
        turner.grab()
        turner.shiftBy(60f)
        turner.letGo(100f, 10f)
        assertEquals(1, turner.group)
        assertFade(0..1, 2..3, 0.9f, turner.fade)
    }

    @Test
    fun aTapRightAfterASwipeFades() {
        val turner = pairs()
        turner.shiftBy(200f)
        turner.letGo(0f, 10f)
        assertEquals(50f..350f, turner.frame)
        turner.turn(1)
        assertFade(2..3, 4..5, 0f, turner.fade)
    }

    @Test
    fun aFlingBackDuringTheFadeOfATapUndoesIt() {
        val turner = pairs()
        turner.turn(1)
        turner.shiftBy(200f)
        turner.grab()
        turner.shiftBy(-60f)
        turner.letGo(-100f, 10f)
        assertEquals(0, turner.group)
        assertFade(0..1, 2..3, 0.35f, turner.fade)
    }

    @Test
    fun pagesBesideTheCameraMoveInTheirOwnFrame() {
        // They fill what the camera leaves, and that isn't all of the width.
        val turner = pairs(side = 50)
        turner.shiftBy(100f)
        assertEquals(50f..350f, turner.frame)
    }

    @Test
    fun pagesThatAreZoomedOutMoveInTheirOwnFrame() {
        val turner = PageTurner(listOf(PageSize(100f, 200f), PageSize(100f, 100f)))
        turner.resize(400, 300, zoom = 0f)
        turner.shiftBy(100f)
        // One is 150 wide and the other 300, as each is as tall as the screen.
        assertEquals(50f..350f, turner.frame)
        assertArea(25f, 0f, 150f, 300f, turner.area(0))
        assertArea(250f, 0f, 300f, 300f, turner.area(1))
    }

    @Test
    fun theEmptyHalfBesideACoverIsRoomToo() {
        val wide = Array(3) { PageSize(200f, 300f) }
        val turner = pairs(*wide, firstAlone = true)
        turner.turn(1)
        turner.shiftBy(50f)
        assertFade(0..0, 1..2, 0.125f, turner.fade)
    }
}
