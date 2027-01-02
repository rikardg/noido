package io.github.rikardg.noido

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.os.Looper
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import java.time.Duration
import kotlin.math.ceil
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PagesViewTest {
    private val drawn = mutableListOf<Runnable>()
    private var hold = false
    private lateinit var document: Document
    private lateinit var view: PagesView
    private var place = Place(0, 0f)
    private var menus = 0
    private val followed = mutableListOf<Goes>()

    @Before
    fun setUp() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        view = PagesView(activity) { if (hold) drawn += it else it.run() }
        activity.setContentView(view)
        view.onMenu = { menus++ }
        view.onFollow = { followed += it }
        view.onMoved = { moved, _ -> place = moved }
        settle()
        view.layout(0, 0, 400, 600)
    }

    @After
    fun tearDown() = document.close()

    private fun ways(turning: Boolean) = Ways(if (turning) Way.Turn else Way.Scroll)

    private fun show(name: String, at: Place = Place(0, 0f), turning: Boolean = false) {
        document = Document.open(fixture(name), ScreenSize(80.0, 160.0))
        view.show(document, at, ways(turning))
        settle()
    }

    /** Lets everything run that waits for the main thread or a delay. */
    private fun settle(ms: Long = 1000) = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))

    private fun screen(): Bitmap {
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun touch(action: Int, x: Float, y: Float, down: Long) {
        val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0)
        view.dispatchTouchEvent(event)
        event.recycle()
    }

    /** Slowly, and with a rest at the end, so that it is no fling. */
    private fun drag(fromX: Float, fromY: Float, toX: Float, toY: Float) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, fromX, fromY, down)
        for (step in 1..10) {
            settle(20)
            val x = fromX + (toX - fromX) * step / 10
            touch(MotionEvent.ACTION_MOVE, x, fromY + (toY - fromY) * step / 10, down)
        }
        settle(300)
        touch(MotionEvent.ACTION_MOVE, toX, toY, down)
        touch(MotionEvent.ACTION_UP, toX, toY, down)
    }

    private fun doubleTap(x: Float, y: Float) {
        repeat(2) {
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, x, y, down)
            settle(30)
            touch(MotionEvent.ACTION_UP, x, y, down)
            settle(70)
        }
        settle()
    }

    /** The mean difference of the pixels, 0 to 255. */
    private fun difference(a: Bitmap, b: Bitmap): Double {
        var sum = 0L
        for (y in 0 until a.height) for (x in 0 until a.width) {
            sum += kotlin.math.abs(Color.green(a.getPixel(x, y)) - Color.green(b.getPixel(x, y)))
        }
        return sum.toDouble() / (a.width * a.height)
    }

    @Test
    fun aPageIsOnTheScreenAsItIsDrawn() {
        show("sample.md")
        val page = document.pages[0]
        val scale = 400 / page.width
        val expected = document.drawPart(0, scale, 0, 0, 400, 600)
        assertTrue("${difference(expected, screen())}", difference(expected, screen()) < 1)
    }

    @Test
    fun anUndrawnPageIsWhitePaper() {
        hold = true
        show("black.pdf")
        assertEquals(Color.WHITE, screen().getPixel(200, 300))
        while (drawn.isNotEmpty()) {
            drawn.removeAt(0).run()
            settle()
        }
        assertEquals(Color.BLACK, screen().getPixel(200, 300))
    }

    @Test
    fun aDragScrolls() {
        show("mixed-sizes.pdf")
        drag(200f, 500f, 200f, 200f)
        // Less the short way that makes it a drag.
        val pixels = place.y * 400 / document.pages[0].width
        assertEquals(290f, pixels, 15f)
    }

    @Test
    fun aFlingGoesOnAfterTheFingerLeft() {
        show("mixed-sizes.pdf")
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 200f, 550f, down)
        for (step in 1..5) {
            settle(10)
            touch(MotionEvent.ACTION_MOVE, 200f, 550f - 60 * step, down)
        }
        touch(MotionEvent.ACTION_UP, 200f, 250f, down)
        val released = place
        repeat(100) {
            settle(16)
            view.computeScroll()
        }
        assertTrue("$released $place", place.page > released.page || place.y > released.y + 50)
    }

    @Test
    fun aDoubleTapZoomsInSharplyAndOutAgain() {
        show("sample.md")
        val whole = screen()
        doubleTap(0f, 0f)
        val scale = 400 / document.pages[0].width * PagesView.DOUBLE_TAP_ZOOM
        val expected = document.drawPart(0, scale, 0, 0, 400, 600)
        assertTrue("it zoomed", difference(whole, screen()) > 1)
        assertTrue("${difference(expected, screen())}", difference(expected, screen()) < 1)
        doubleTap(200f, 300f)
        assertTrue("${difference(whole, screen())}", difference(whole, screen()) < 1)
    }

    @Test
    fun aDragMovesAPageThatIsZoomedIn() {
        show("sample.md")
        doubleTap(0f, 0f)
        drag(300f, 300f, 100f, 250f)
        val scale = 400 / document.pages[0].width * PagesView.DOUBLE_TAP_ZOOM
        settle()
        val images = (180..200).map { x -> document.drawPart(0, scale, x, (place.y * scale).toInt(), 400, 600) }
        val best = images.minOf { difference(it, screen()) }
        assertTrue("$best", best < 3)
    }

    @Test
    fun aTurnedScreenKeepsThePlace() {
        show("mixed-sizes.pdf", Place(1, 100f))
        view.layout(0, 0, 600, 400)
        settle()
        assertEquals(Place(1, 100f), place)
        val size = document.pages[1]
        val (width, height) = imageSize(600f, 600 / size.width * size.height, small = false)
        val page = document.drawPage(1, width, height)
        assertTrue(shifts(page, (600 / size.width * 100).toInt()).any { difference(it, screen()) < 1 })
    }

    @Test
    fun pagesAreDrawnAnewBesideTheCamera() {
        for (turning in listOf(false, true)) {
            show("mixed-sizes.pdf", Place(1, 100f), turning)
            view.layout(0, 0, 600, 400)
            settle()
            view.side = 50
            settle()
            assertEquals(Place(1, 100f), place)
            val size = document.pages[1]
            val (width, height) = imageSize(500f, 500 / size.width * size.height, small = false)
            val page = document.drawPage(1, width, height)
            val beside = Bitmap.createBitmap(screen(), 50, 0, 500, 400)
            assertTrue("$turning", shifts(page, (500 / size.width * 100).toInt()).any { difference(it, beside) < 1 })
            // The next document is beside it from the start.
            val before = screen()
            show("mixed-sizes.pdf", Place(1, 100f), turning)
            assertEquals(0.0, difference(before, screen()), 0.0)
            view.side = 0
        }
    }

    @Test
    fun aDocumentIsShownAtItsPlace() {
        show("mixed-sizes.pdf", Place(2, 0f))
        val top = place
        assertEquals(2, top.page)
    }

    @Test
    fun imagesAreDrawnAgainAfterTheAppWasInTheBackground() {
        show("black.pdf")
        view.dispatchWindowVisibilityChanged(View.GONE)
        hold = true
        view.dispatchWindowVisibilityChanged(View.VISIBLE)
        assertEquals(Color.WHITE, screen().getPixel(200, 300))
        hold = false
        while (drawn.isNotEmpty()) {
            drawn.removeAt(0).run()
            settle()
        }
        assertEquals(Color.BLACK, screen().getPixel(200, 300))
    }

    /** What the screen shows of [page] with about [top] pixels above it. */
    private fun shifts(page: Bitmap, top: Int) = (top - 2..top + 2)
        .filter { it >= 0 && it + view.height <= page.height }
        .map { Bitmap.createBitmap(page, 0, it, page.width, view.height) }

    @Test
    fun aPageIsNotBlurredWhereverItIs() {
        show("sample.md", Place(1, 33.3f))
        val size = document.pages[1]
        val scale = 400 / size.width
        val (width, height) = imageSize(400f, size.height * scale, small = false)
        val page = document.drawPage(1, width, height)
        assertEquals(0.0, shifts(page, (33.3f * scale).toInt()).minOf { difference(it, screen()) }, 0.0)
    }

    @Test
    fun aDragWorksAfterTheFingerHasRested() {
        show("mixed-sizes.pdf")
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 200f, 500f, down)
        settle(1500)
        for (step in 1..10) {
            settle(20)
            touch(MotionEvent.ACTION_MOVE, 200f, 500f - 30 * step, down)
        }
        touch(MotionEvent.ACTION_UP, 200f, 200f, down)
        assertTrue("$place", place.y > 200)
    }

    @Test
    fun aSwipeRightAfterATapScrolls() {
        show("mixed-sizes.pdf")
        val whole = document.pages[0].width
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 200f, 500f, down)
        settle(30)
        touch(MotionEvent.ACTION_UP, 200f, 500f, down)
        settle(70)
        drag(200f, 500f, 200f, 200f)
        settle()
        assertEquals("not zoomed", 290f, place.y * 400 / whole, 20f)
    }

    /**
     * One finger may go on for [after] pixels when the other is lifted, or
     * [flick] downwards at once.
     */
    private fun pinch(from: Float, to: Float, after: Float = 0f, flick: Float = 0f) {
        val down = SystemClock.uptimeMillis()
        val fingers = Array(2) { MotionEvent.PointerProperties().apply { id = it } }
        fun send(action: Int, count: Int, apart: Float, by: Float = 0f, lower: Float = 0f) {
            val at = Array(2) {
                MotionEvent.PointerCoords().apply {
                    x = 200f + by + (if (it == 0) -apart else apart) / 2
                    y = 300f + lower
                    pressure = 1f
                    size = 1f
                }
            }
            val event = MotionEvent.obtain(
                down, SystemClock.uptimeMillis(), action, count, fingers, at, 0, 0, 1f, 1f, 0, 0, 0, 0,
            )
            view.dispatchTouchEvent(event)
            event.recycle()
        }
        val second = 1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT
        send(MotionEvent.ACTION_DOWN, 1, from)
        send(MotionEvent.ACTION_POINTER_DOWN or second, 2, from)
        for (step in 1..20) {
            settle(16)
            send(MotionEvent.ACTION_MOVE, 2, from + (to - from) * step / 20)
        }
        send(MotionEvent.ACTION_POINTER_UP or second, 2, to)
        for (step in 1..5) {
            // Animations end at once when the main thread gets to run.
            if (flick != 0f) ShadowSystemClock.advanceBy(Duration.ofMillis(10)) else settle(16)
            send(MotionEvent.ACTION_MOVE, 1, to, after * step / 5, flick * step / 5)
        }
        send(MotionEvent.ACTION_UP, 1, to, after, flick)
        settle()
    }

    @Test
    fun aPinchZoomsInAndOut() {
        show("sample.md")
        val whole = screen()
        pinch(100f, 350f)
        assertTrue("in", difference(whole, screen()) > 1)
        pinchOut()
        assertTrue("out", difference(whole, screen()) > 1)
        doubleTap(200f, 300f)
        view.goTo(Place(0, 0f))
        settle()
        assertTrue("back", difference(whole, screen()) < 1)
    }

    @Test
    fun aFlickWhileAPinchGoesAllTheWayMovesNothing() {
        show("sample.md", Place(1, 100f))
        fun nearly(flick: Float): Place {
            view.goTo(Place(1, 100f))
            pinch(200f, 260f)
            pinch(260f, 209f, flick = flick)
            return place
        }
        val still = nearly(flick = 0f)
        val flicked = nearly(flick = 200f)
        assertEquals(still.page, flicked.page)
        assertEquals(still.y, flicked.y, 1f)
    }

    @Test
    fun aDocumentMayBeClosedWhileItsPagesAreDrawn() {
        hold = true
        show("black.pdf")
        document.close()
        while (drawn.isNotEmpty()) {
            drawn.removeAt(0).run()
            settle()
        }
        assertEquals(Color.WHITE, screen().getPixel(200, 300))
    }

    @Test
    fun nothingIsDrawnForAWindowThatWentAway() {
        show("mixed-sizes.pdf")
        hold = true
        view.show(document, Place(2, 0f))
        assertTrue(drawn.isNotEmpty())
        view.dispatchWindowVisibilityChanged(View.GONE)
        assertEquals(0, Document.keptBytes())
        while (drawn.isNotEmpty()) drawn.removeAt(0).run()
        // A page that was drawn would leave its buffer.
        assertEquals(0, Document.keptBytes())
    }

    private fun tap(x: Float, y: Float) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, x, y, down)
        settle(30)
        touch(MotionEvent.ACTION_UP, x, y, down)
    }

    /** Quickly, without a rest at the end. */
    private fun swipe(fromX: Float, toX: Float, y: Float = 300f) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, fromX, y, down)
        for (step in 1..5) {
            settle(10)
            touch(MotionEvent.ACTION_MOVE, fromX + (toX - fromX) * step / 5, y, down)
        }
        touch(MotionEvent.ACTION_UP, toX, y, down)
        settle()
    }

    /** Four pages that look different, each as large as the screen. */
    private fun turned(at: Int = 0, name: String = "comic.cbz") = show(name, Place(at, 0f), turning = true)

    /** What the screen shows of a page that nobody touched. */
    private fun untouched(page: Int): Bitmap {
        view.show(document, Place(page, 0f), ways(true))
        settle()
        return screen()
    }

    /** A screen on its side, where a page doesn't fit. */
    private fun turnedOnItsSide(at: Int = 0) {
        turned(at)
        view.layout(0, 0, 600, 400)
        settle()
    }

    /** How far down the page can be moved, in points. */
    private fun end(page: Int = 0) = document.pages[page].run { height - 400 / (600 / width) }

    /** What a tap moves the first page by: a tenth of the screen stays, or more. */
    private val step get() = end().let { it / ceil(it / (360 / (600 / document.pages[0].width))) }

    @Test
    fun tapsReadAPageToItsEndBeforeTheyTurnIt() {
        turnedOnItsSide()
        assertTrue("more than one step", end() > step)
        tap(590f, 300f)
        settle()
        assertEquals(0, place.page)
        assertEquals(step, place.y, 0.5f)
        while (place.y < end() - 0.5f) {
            tap(590f, 300f)
            settle()
            assertEquals(0, place.page)
        }
        tap(590f, 300f)
        settle()
        assertEquals(Place(1, 0f), place)
        tap(10f, 300f)
        settle()
        assertEquals(0, place.page)
        assertEquals("at its end", end(), place.y, 0.5f)
    }

    /** The one beside it is then where this one was. */
    @Test
    fun anotherPageIsADifferenceHoweverFarThisOneIsMovedSideways() {
        turnedOnItsSide()
        doubleTap(300f, 200f)
        view.goTo(Place(0, 0f), across = 600 / (600 * (PagesView.DOUBLE_TAP_ZOOM - 1)))
        assertTrue(view.goTo(Place(1, 0f), across = 0f))
        assertFalse(view.goTo(Place(1, 0f), across = 0f))
    }

    @Test
    fun aPageMovesInAStepInsteadOfJumping() {
        turnedOnItsSide()
        tap(590f, 300f)
        assertEquals(Place(0, 0f), place)
        settle()
        assertTrue(place.y > 0)
    }

    @Test
    fun quickTapsAllCountInAPage() {
        turnedOnItsSide()
        // The clock goes on without the animation: the page is still on its way.
        repeat(2) {
            ShadowSystemClock.advanceBy(Duration.ofMillis(60))
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, 590f, 300f, down)
            touch(MotionEvent.ACTION_UP, 590f, 300f, down)
        }
        settle()
        assertEquals(0, place.page)
        assertEquals(minOf(2 * step, end()), place.y, 0.5f)
        // Nothing of the steps is left that would move the page again.
        drag(300f, 200f, 300f, 300f)
        val dragged = place
        tap(300f, 200f)
        settle()
        assertEquals(dragged, place)
    }

    @Test
    fun aSwipeGoesToTheTopOfThePageInBothDirections() {
        turnedOnItsSide(at = 1)
        tap(590f, 300f)
        settle()
        drag(500f, 200f, 50f, 200f)
        settle()
        assertEquals(Place(2, 0f), place)
        drag(50f, 200f, 500f, 200f)
        settle()
        assertEquals(Place(1, 0f), place)
    }

    @Test
    fun aTapAtTheSideTurnsThePageAtOnce() {
        turned()
        tap(390f, 300f)
        assertEquals(1, place.page)
        settle()
        tap(10f, 300f)
        assertEquals(0, place.page)
        settle()
        assertEquals("only turned", 0, menus)
    }

    @Test
    fun quickTapsTurnAsManyPages() {
        turned()
        repeat(3) {
            tap(390f, 300f)
            settle(50)
        }
        assertEquals(3, place.page)
        settle()
        assertEquals(0, menus)
    }

    @Test
    fun theTurnedPageEndsInItsPlace() {
        turned(1)
        tap(390f, 300f)
        val coming = screen()
        settle()
        val there = screen()
        assertEquals(0.0, difference(there, untouched(2)), 0.0)
        assertTrue("it came in from the side", difference(coming, there) > 0)
    }

    @Test
    fun aTapInTheMiddleIsTheMenuOnceItIsNoDoubleTap() {
        turned()
        tap(200f, 300f)
        assertEquals(0, menus)
        settle()
        assertEquals(1, menus)
        doubleTap(200f, 300f)
        assertEquals(1, menus)
        assertEquals(0, place.page)
    }

    @Test
    fun everyTapIsTheMenuWhenScrolling() {
        show("mixed-sizes.pdf")
        tap(390f, 300f)
        settle()
        assertEquals(1, menus)
        assertEquals(Place(0, 0f), place)
    }

    @Test
    fun aTapWithTheMenuOpenOnlyClosesIt() {
        turned()
        view.menuShown = true
        view.onMenu = {
            menus++
            view.menuShown = false
        }
        tap(390f, 300f)
        assertEquals("at once", 1, menus)
        settle()
        assertEquals("and once", 1, menus)
        assertEquals(0, place.page)
    }

    @Test
    fun aSwipeTurnsThePage() {
        turned()
        swipe(300f, 200f)
        assertEquals(1, place.page)
        swipe(200f, 300f)
        assertEquals(0, place.page)
        swipe(200f, 300f)
        assertEquals(0, place.page)
    }

    @Test
    fun aSwipeSoonAfterATapTurnsThePage() {
        turned()
        tap(300f, 300f)
        settle(50)
        swipe(300f, 200f)
        assertEquals(2, place.page)
    }

    @Test
    fun aSwipeWhileThePageComesInTurnsTheNext() {
        turned()
        tap(390f, 300f)
        swipe(300f, 200f)
        assertEquals(2, place.page)
    }

    @Test
    fun aSlowShortPullLetsThePageGoBack() {
        turned()
        val whole = screen()
        drag(300f, 300f, 200f, 300f)
        settle()
        assertEquals(0, place.page)
        assertEquals(0.0, difference(whole, screen()), 0.0)
        drag(380f, 300f, 100f, 300f)
        settle()
        assertEquals(1, place.page)
    }

    @Test
    fun aTurnThatIsTouchedStillEnds() {
        turned()
        tap(390f, 300f)
        settle(50)
        tap(200f, 300f)
        settle()
        val stopped = screen()
        assertEquals(1, place.page)
        assertEquals(0.0, difference(stopped, untouched(1)), 0.0)
    }

    @Test
    fun aDragMovesAZoomedPageAndTapsTurnIt() {
        turned(name = "layout.md")
        doubleTap(200f, 300f)
        val zoomed = screen()
        drag(300f, 300f, 50f, 300f)
        settle()
        assertEquals(0, place.page)
        assertTrue("it moved", difference(zoomed, screen()) > 0)
        val across = view.across
        tap(390f, 300f)
        settle()
        assertEquals("more of it first", 0, place.page)
        repeat(3) {
            tap(390f, 300f)
            settle()
            if (place.page == 1) return assertEquals(across, view.across, 0.01f)
        }
        fail("not turned")
    }

    @Test
    fun aDoubleTapZoomsInWhereItIs() {
        show("outline.pdf", turning = true)
        // There is room above and below the page, which goes away.
        doubleTap(200f, 200f)
        val scale = 400 / document.pages[0].width
        val above = (600 - document.pages[0].height * scale) / 2
        val tapped = (200 - above) / scale
        assertEquals(tapped, place.y + 200 / (scale * PagesView.DOUBLE_TAP_ZOOM), 1f)
    }

    @Test
    fun aDoubleTapWhileAPageComesInZoomsInWhereItIs() {
        show("page-buttons.pdf", turning = true)
        doubleTap(130f, 100f)
        val atRest = screen()
        val blank = Bitmap.createBitmap(400, 600, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.WHITE) }
        assertTrue("there is something to compare", difference(atRest, blank) > 1)
        view.show(document, Place(1, 0f), ways(true))
        settle()
        // The clock goes on without the animation: the page is still on its way.
        for (x in listOf(10f, 130f, 130f)) {
            ShadowSystemClock.advanceBy(Duration.ofMillis(60))
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, x, 100f, down)
            touch(MotionEvent.ACTION_UP, x, 100f, down)
        }
        settle()
        assertEquals(0, place.page)
        assertTrue("${difference(atRest, screen())}", difference(atRest, screen()) < 1)
    }

    @Test
    fun aPageOnItsSideIsScrolledDownAndTurnedSideways() {
        turned(name = "mixed-sizes.pdf")
        view.layout(0, 0, 600, 400)
        settle()
        drag(300f, 350f, 310f, 200f)
        settle()
        assertEquals(0, place.page)
        assertTrue("$place", place.y > 50)
        swipe(400f, 250f, y = 200f)
        assertEquals(Place(1, 0f), place)
    }

    @Test
    fun aTapInTheMiddleSoonAfterOneAtTheSideIsTheMenu() {
        turned()
        tap(305f, 300f)
        settle(50)
        tap(290f, 300f)
        settle()
        assertEquals(1, place.page)
        assertEquals(1, menus)
        assertEquals("not zoomed", 0.0, difference(screen(), untouched(1)), 0.0)
    }

    @Test
    fun aPinchPullsNoPageAside() {
        turned()
        pinch(100f, 350f)
        pinch(390f, 60f, after = -150f)
        assertEquals(0, place.page)
        assertEquals(0.0, difference(screen(), untouched(0)), 0.0)
    }

    @Test
    fun aHigherScreenDrawsTurnedPagesAnew() {
        turned(name = "sample.md")
        view.layout(0, 0, 400, 300)
        settle()
        view.layout(0, 0, 400, 900)
        settle()
        assertEquals(0.0, difference(screen(), untouched(0)), 0.0)
    }

    @Test
    fun aPageIsShownWhenItIsAskedFor() {
        turned(at = 1)
        view.goTo(Place(3, 0f))
        settle()
        assertEquals(Place(3, 0f), place)
        assertEquals(0.0, difference(untouched(3), screen()), 1.0)
    }

    @Test
    fun aPageThatIsAskedForStopsAFling() {
        show("layout.md")
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 200f, 500f, down)
        for (step in 1..5) {
            settle(10)
            touch(MotionEvent.ACTION_MOVE, 200f, 500f - 60 * step, down)
        }
        touch(MotionEvent.ACTION_UP, 200f, 200f, down)
        view.goTo(Place(0, 20f))
        view.computeScroll()
        settle()
        view.computeScroll()
        assertEquals(Place(0, 20f), place)
    }

    @Test
    fun theReaderStaysWhereTheyAreBetweenTurningAndScrolling() {
        turned(at = 2)
        view.read(ways(false))
        settle()
        assertEquals(Place(2, 0f), place)
        tap(390f, 300f)
        settle()
        assertEquals(2 to 1, place.page to menus)
        view.read(ways(true))
        settle()
        tap(390f, 300f)
        settle()
        assertEquals(3 to 1, place.page to menus)
        assertEquals(0.0, difference(untouched(3), screen()), 1.0)
    }

    @Test
    fun thePageThatIsReadIsTheOneThatIsTurned() {
        val high = 0.9f
        show("comic.cbz")
        view.goTo(Place(1, document.pages[1].height * high))
        view.read(ways(true))
        assertEquals(Place(2, 0f), place)
        view.read(ways(false))
        view.goTo(Place(1, document.pages[1].height * (1 - high)))
        view.read(ways(true))
        assertEquals(1, place.page)
    }

    @Test
    fun aChoiceThatIsTheSameChangesNothing() {
        show("layout.md")
        doubleTap(200f, 300f)
        val before = screen()
        view.read(ways(false))
        assertEquals(0.0, difference(before, screen()), 0.0)
    }

    /** A swipe that Android takes over, as for Back or the home screen. */
    private fun swipeThatIsTaken(fromX: Float, toX: Float) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, fromX, 300f, down)
        for (step in 1..5) {
            settle(10)
            touch(MotionEvent.ACTION_MOVE, fromX + (toX - fromX) * step / 5, 300f, down)
        }
        touch(MotionEvent.ACTION_CANCEL, toX, 300f, down)
    }

    @Test
    fun aSwipeThatAndroidTakesTurnsNoPage() {
        turned(at = 1)
        swipeThatIsTaken(5f, 300f)
        settle()
        assertEquals(1, place.page)
        assertEquals(0.0, difference(screen(), untouched(1)), 0.0)
    }

    @Test
    fun aTurnEndsWhileNobodySeesIt() {
        turned()
        tap(390f, 300f)
        view.dispatchWindowVisibilityChanged(View.GONE)
        view.dispatchWindowVisibilityChanged(View.VISIBLE)
        settle()
        assertEquals(1, place.page)
        assertEquals(0.0, difference(screen(), untouched(1)), 0.0)
    }

    @Test
    fun aStepEndsWhileNobodySeesIt() {
        turnedOnItsSide()
        tap(590f, 300f)
        view.dispatchWindowVisibilityChanged(View.GONE)
        assertEquals(step, place.y, 0.5f)
        view.dispatchWindowVisibilityChanged(View.VISIBLE)
        settle()
        assertEquals(step, place.y, 0.5f)
    }

    /** Leaves the pages moving. Waiting, however short, runs it to its end. */
    private fun fling() {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 350f, 350f, down)
        for (step in 1..5) {
            settle(10)
            touch(MotionEvent.ACTION_MOVE, 350f, 350f - 20 * step, down)
        }
        touch(MotionEvent.ACTION_UP, 350f, 250f, down)
    }

    @Test
    fun aTapThatStopsAFlingDoesNothingElse() {
        show("mixed-sizes.pdf")
        fling()
        tap(200f, 300f)
        settle()
        assertEquals(0, menus)
        tap(200f, 300f)
        settle()
        assertEquals(1, menus)
    }

    @Test
    fun aTapThatStopsAFlingTurnsNoPage() {
        turned(name = "layout.md")
        view.layout(0, 0, 400, 390)
        settle()
        fling()
        tap(390f, 200f)
        val stopped = place
        settle()
        assertEquals(stopped, place)
        tap(390f, 200f)
        settle()
        assertNotEquals(stopped, place)
    }

    @Test
    fun aPinchThatEndsNearlyAtTheWholePageGoesAllTheWay() {
        turned(name = "layout.md")
        val whole = screen()
        pinch(200f, 260f)
        assertTrue("in", difference(whole, screen()) > 0)
        pinch(260f, 209f)
        assertEquals(0.0, difference(whole, screen()), 0.0)
        swipe(300f, 200f)
        assertEquals(1, place.page)
    }

    /** Twice, as fingers that are close together aren't counted. */
    private fun pinchOut() = repeat(2) { pinch(390f, 60f) }

    /** What the first page looks like when all of it is on the screen. */
    private fun assertWhole() {
        assertSharp(400 / document.pages[0].height)
    }

    /** The start of the first page is in the middle, drawn for that scale. */
    private fun assertSharp(scale: Float) {
        val wide = document.pages[0].width * scale
        val image = document.drawPart(0, scale, 0, 0, wide.toInt(), 400)
        val left = ((600 - wide) / 2).toInt()
        val off = (left - 1..left + 1).minOf {
            difference(image, Bitmap.createBitmap(screen(), it, 0, wide.toInt(), 400))
        }
        assertTrue("$off", off < 0.05)
    }

    @Test
    fun aPinchZoomsOutToASharpWholePage() {
        for (turning in listOf(true, false)) {
            show("sample.md", turning = turning)
            view.layout(0, 0, 600, 400)
            settle()
            val wide = screen()
            pinchOut()
            if (turning) assertWhole() else assertSharp(PageColumn(document.pages, 8f).run {
                resize(600, 400)
                fit(0) * least
            })
            doubleTap(300f, 5f + 200)
            view.goTo(Place(0, 0f))
            settle()
            assertEquals("back to the width", 0.0, difference(wide, screen()), 0.0)
        }
    }

    @Test
    fun wholePagesAreTurnedByTapsAndSwipes() {
        turnedOnItsSide()
        pinchOut()
        val first = screen()
        tap(590f, 300f)
        settle()
        assertEquals(Place(1, 0f), place)
        swipe(300f, 200f)
        assertEquals(Place(2, 0f), place)
        repeat(2) {
            tap(10f, 300f)
            settle()
        }
        assertEquals(Place(0, 0f), place)
        assertEquals(0.0, difference(first, screen()), 0.0)
    }

    @Test
    fun theZoomIsToldAndUsedForEachWayTheScreenIsHeld() {
        var told = Zooms()
        view.onZoomed = { told = it }
        turnedOnItsSide()
        assertEquals(Zooms(), told)
        pinchOut()
        assertEquals(Zooms(upright = 1f, onItsSide = 0f), told)
        val whole = screen()
        view.layout(0, 0, 400, 600)
        settle()
        assertEquals(1f, view.zoom, 0f)
        doubleTap(200f, 300f)
        assertEquals(Zooms(PagesView.DOUBLE_TAP_ZOOM, 0f), told)
        // Another view of it, as when the device was turned.
        view.show(document, Place(0, 0f), ways(true), told)
        settle()
        assertEquals(PagesView.DOUBLE_TAP_ZOOM, view.zoom, 0f)
        view.layout(0, 0, 600, 400)
        settle()
        assertEquals(0.0, difference(whole, screen()), 0.0)
        // It is as small in the other view.
        view.read(ways(false))
        settle()
        assertTrue("${view.zoom}", view.zoom < 0.9f)
        assertEquals(Zooms(PagesView.DOUBLE_TAP_ZOOM, 0f), told)
    }

    @Test
    fun aScreenThatChangesDuringAStepKeepsBothZooms() {
        turnedOnItsSide()
        val told = mutableListOf<Zooms>()
        view.show(document, Place(0, 0f), ways(true), Zooms(upright = 2f))
        settle()
        view.onZoomed = { told += it }
        tap(590f, 300f)
        view.layout(0, 0, 400, 600)
        settle()
        assertEquals(emptyList<Zooms>(), told)
        assertEquals(2f, view.zoom, 0f)
    }

    @Test
    fun aZoomThatIsCutShortGoesAllTheWay() {
        turned()
        var told = Zooms()
        view.onZoomed = { told = it }
        repeat(2) {
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, 200f, 300f, down)
            if (it == 0) settle(30)
            touch(MotionEvent.ACTION_UP, 200f, 300f, down)
            if (it == 0) settle(70)
        }
        // The screen changes at once, as does the zoom that is for it.
        view.layout(0, 0, 600, 400)
        assertEquals(Zooms(upright = PagesView.DOUBLE_TAP_ZOOM), told)
        assertEquals(1f, view.zoom, 0f)
    }

    @Test
    fun aPinchFeelsWhereTheFullSizeIs() {
        turned()
        val whole = screen()
        pinch(200f, 390f)
        assertEquals(-1, shadowOf(view).lastHapticFeedbackPerformed())
        val zoomed = view.zoom
        // Somewhat past the full size, which would show if it weren't held.
        // The first tenth of the way isn't counted, until it is a pinch.
        pinch(390f, 356f / zoomed / 1.09f)
        assertEquals(1f, view.zoom, 0f)
        assertEquals(0.0, difference(whole, screen()), 0.0)
        assertEquals(HapticFeedbackConstants.CLOCK_TICK, shadowOf(view).lastHapticFeedbackPerformed())
        // The next one goes on at once.
        pinch(390f, 300f)
        assertTrue("${view.zoom}", view.zoom < 0.9f)
    }

    @Test
    fun aPinchThatEndsNearlyAtTheWidthGoesThere() {
        turnedOnItsSide()
        val wide = screen()
        pinchOut()
        // The first pixels aren't counted, until it is a pinch.
        val whole = 400 / (600 / document.pages[0].width * document.pages[0].height)
        pinch(200f, 200 / whole * 0.97f)
        view.goTo(Place(0, 0f))
        settle()
        assertEquals(0.0, difference(wide, screen()), 0.0)
    }

    /** As the screen does, which shows the menu or hides it. */
    private fun openMenu() {
        view.menuShown = true
        view.onMenu = {
            menus++
            view.menuShown = !view.menuShown
        }
    }

    @Test
    fun aDoubleTapWithTheMenuOpenClosesItAndZooms() {
        for (turning in listOf(true, false)) {
            menus = 0
            show("text.pdf", turning = turning)
            val before = screen()
            openMenu()
            tap(200f, 300f)
            assertEquals("at once", 1, menus)
            settle(50)
            tap(200f, 300f)
            settle()
            assertEquals("it stays closed", 1, menus)
            assertTrue("zoomed in", difference(before, screen()) > 0)
            openMenu()
            doubleTap(200f, 300f)
            assertEquals(2, menus)
            assertEquals("and out again", 0.0, difference(before, screen()), 0.0)
        }
    }

    @Test
    fun aSecondTapAtTheSideTurnsThePageAfterTheMenuClosed() {
        turned()
        openMenu()
        tap(390f, 300f)
        settle(50)
        tap(390f, 300f)
        settle()
        assertEquals(1, menus)
        assertEquals(1, place.page)
    }

    @Test
    fun aTapWithTheMenuOpenClosesItWhileThePagesMove() {
        show("mixed-sizes.pdf")
        view.menuShown = true
        fling()
        tap(200f, 300f)
        assertEquals(1, menus)
    }

    /** What a tap on the first link of links.pdf gives. */
    private val firstLink = Goes.To(Place(1, 192f))

    /** Taps in the middle of that link, which is at the left. */
    private fun tapFirstLink() = pointOf(122f, 92f).let { (x, y) -> tap(x, y) }

    /** Where a point of the first page is on the screen. */
    private fun pointOf(x: Float, y: Float): Pair<Float, Float> {
        val scale = 400 / document.pages[0].width
        val above = if (whole) (600 - document.pages[0].height * scale) / 2 else 0f
        return x * scale to above + y * scale
    }

    /** Whether the whole page is on the screen, in the middle. */
    private var whole = true

    private fun showLinks(turning: Boolean = true) {
        whole = turning
        show("links.pdf", turning = turning)
    }

    @Test
    fun aTapOnALinkFollowsItAtOnce() {
        for (turning in listOf(true, false)) {
            showLinks(turning)
            followed.clear()
            val (x, y) = pointOf(122f, 92f)
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, x, y, down)
            touch(MotionEvent.ACTION_UP, x, y, down)
            assertEquals(listOf<Goes>(firstLink), followed)
            settle()
            assertEquals("no menu", 0, menus)
            assertEquals(0, place.page)
        }
    }

    @Test
    fun aTapJustBesideALinkFollowsIt() {
        showLinks()
        val (x, y) = pointOf(172f, 82f)
        tap(x + 5, y - 5)
        assertEquals(listOf<Goes>(firstLink), followed)
        settle()
        tap(x + 30, y)
        settle()
        assertEquals(1, followed.size)
        assertEquals(1, menus)
    }

    @Test
    fun aLinkIsWhereItIsDrawnAfterAZoom() {
        showLinks()
        doubleTap(130f, 126f)
        // What was tapped stays where it is, and the rest moves away from it.
        val (x, y) = pointOf(122f, 92f)
        val zoom = PagesView.DOUBLE_TAP_ZOOM
        tap(130 + (x - 130) * zoom, 126 + (y - 126) * zoom)
        assertEquals(listOf<Goes>(firstLink), followed)
    }

    @Test
    fun aLinkIsWhereItIsDrawnOnAPageWithMargins() {
        view.layout(0, 0, 590, 600)
        showLinks()
        // As high as the screen, with room at its sides that goes away.
        val scale = 600 / document.pages[0].height
        // Its right edge.
        val x = (590 - document.pages[0].width * scale) / 2 + 172 * scale
        val y = 92 * scale
        doubleTap(230f, 110f)
        val zoom = PagesView.DOUBLE_TAP_ZOOM
        tap(230 + (x - 230) * zoom, 110 + (y - 110) * zoom)
        assertEquals(listOf<Goes>(firstLink), followed)
    }

    @Test
    fun aTapOnALinkWithTheMenuOpenOnlyClosesIt() {
        showLinks()
        view.menuShown = true
        tapFirstLink()
        assertEquals(1, menus)
        assertEquals(emptyList<Goes>(), followed)
    }

    @Test
    fun theSecondTapOnALinkDoesNothing() {
        showLinks()
        val (x, y) = pointOf(122f, 92f)
        view.onFollow = {
            followed += it
            view.goTo((it as Goes.To).place)
        }
        doubleTap(x, y)
        assertEquals(1, followed.size)
        assertEquals("no menu", 0, menus)
        assertEquals("no page is turned, and no zoom", Place(1, 192f), place)
    }

    @Test
    fun aTapDuringAPageTurnFollowsNoLink() {
        showLinks()
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, 390f, 300f, down)
        touch(MotionEvent.ACTION_UP, 390f, 300f, down)
        assertEquals(1, place.page)
        // The first page is on its way out, with its links still there.
        val (x, y) = pointOf(122f, 92f)
        touch(MotionEvent.ACTION_DOWN, x, y, down)
        touch(MotionEvent.ACTION_UP, x, y, down)
        assertEquals(emptyList<Goes>(), followed)
        assertEquals("it is a tap at the side", 0, place.page)
    }

    @Test
    fun aTapDuringAStepFollowsNoLink() {
        show("links.pdf", Place(0, 100f), turning = true)
        view.layout(0, 0, 600, 400)
        settle()
        val scale = 600 / document.pages[0].width
        val down = SystemClock.uptimeMillis()
        // To the top, which puts the link under the finger.
        for ((x, y) in listOf(10f to 390f, 122 * scale to 92 * scale)) {
            touch(MotionEvent.ACTION_DOWN, x, y, down)
            touch(MotionEvent.ACTION_UP, x, y, down)
        }
        assertEquals(Place(0, 0f), place)
        assertEquals(emptyList<Goes>(), followed)
        settle()
        tap(122 * scale, 92 * scale)
        assertEquals(listOf<Goes>(firstLink), followed)
    }

    @Test
    fun aDoubleTapZoomsAgainAfterALink() {
        showLinks()
        tapFirstLink()
        settle()
        doubleTap(200f, 300f)
        assertTrue("${place.y}", place.y > 0)
    }

    @Test
    fun linksAreKeptForAPageThatIsShownAgain() {
        showLinks()
        hold = true
        view.goTo(Place(1, 0f))
        settle()
        view.goTo(Place(0, 0f))
        settle()
        tapFirstLink()
        assertEquals(1, followed.size)
    }

    @Test
    fun aTapDoesNotWaitForTheLinks() {
        hold = true
        showLinks()
        tapFirstLink()
        assertEquals(emptyList<Goes>(), followed)
        hold = false
        while (drawn.isNotEmpty()) drawn.removeAt(0).run()
        settle()
        tapFirstLink()
        assertEquals(1, followed.size)
    }

    @Test
    fun aPlaceIsShownWithRoomAbove() {
        show("outline.pdf")
        assertTrue(view.goTo(Place(1, 192f), room = true))
        val scale = 400f / 612
        assertEquals(1, place.page)
        assertEquals(192f - 16 / scale, place.y, 0.01f)
        assertTrue(view.goTo(Place(1, 5f), room = true))
        assertEquals("it stays on its page", Place(1, 0f), place)
    }

    @Test
    fun goingToAPlaceSaysWhetherAnythingMoved() {
        show("outline.pdf")
        assertTrue(view.goTo(Place(1, 100f)))
        assertEquals(false, view.goTo(Place(1, 100f)))
        view.read(ways(true))
        assertTrue(view.goTo(Place(2, 0f)))
        assertEquals("all of the page is there already", false, view.goTo(Place(2, 100f)))
        view.read(ways(false))
        view.goTo(Place(2, 100f))
        // Less than a line is not worth a jump, but it goes there.
        assertEquals(false, view.goTo(Place(2, 110f)))
        assertEquals(110f, place.y, 0.01f)
        assertTrue(view.goTo(Place(2, 150f)))
    }

    @Test
    fun aPlaceInAZoomedPageCanBeFoundAgain() {
        for (turning in listOf(true, false)) {
            show("outline.pdf", turning = turning)
            doubleTap(250f, 300f)
            val (before, across) = place to view.across
            assertTrue("$across", across > 0.3f)
            view.goTo(Place(2, 0f))
            view.goTo(Place(2, 0f), across = 0f)
            assertEquals(0f, view.across, 0.01f)
            view.goTo(before, across = across)
            assertEquals(across, view.across, 0.01f)
            assertEquals(before.page, place.page)
            assertEquals(before.y, place.y, 0.5f)
        }
    }

    private val twoPages = Ways(Way.Scroll, Way.TwoPages, firstAlone = false)

    /** Two pages side by side. */
    private fun paired(name: String = "comic.cbz", at: Place = Place(0, 0f), ways: Ways = twoPages) {
        view.layout(0, 0, 600, 400)
        show(name, at)
        view.read(ways)
        settle()
    }

    @Test
    fun bothPagesOfAPairAreDrawnAndTurned() {
        paired()
        fun colours() = screen().run { getPixel(290, 200) to getPixel(310, 200) }
        // The pages of the comic have one colour each.
        val (red, green, blue, white) = List(4) { document.drawPart(it, 10f, 0, 0, 50, 50).getPixel(20, 20) }
        assertEquals(4, setOf(red, green, blue, white).size)
        assertEquals(red to green, colours())
        drag(500f, 200f, 150f, 200f)
        settle()
        assertEquals(Place(2, 0f), place)
        assertEquals(blue to white, colours())
        tap(10f, 300f)
        settle()
        assertEquals(Place(0, 0f), place)
        assertEquals(red to green, colours())
    }

    @Test
    fun theFirstPageAloneMovesThePairs() {
        paired(at = Place(1, 0f))
        assertEquals(Place(1, 0f), place)
        val before = screen()
        view.read(twoPages.copy(firstAlone = true))
        settle()
        assertEquals(Place(1, 0f), place)
        assertTrue(difference(before, screen()) > 1)
        tap(590f, 300f)
        settle()
        assertEquals(Place(3, 0f), place)
    }

    @Test
    fun aScreenThatChangesShapeShowsPairsOnlyOnItsSide() {
        paired(at = Place(2, 0f))
        assertEquals(1f, view.zoom, 0f)
        var told = Zooms()
        view.onZoomed = { told = it }
        doubleTap(300f, 200f)
        assertEquals(Zooms(twoPages = PagesView.DOUBLE_TAP_ZOOM), told)
        view.layout(0, 0, 400, 600)
        settle()
        // Scrolled now, at the size a page has at first.
        assertEquals(1f, view.zoom, 0f)
        assertEquals(2, place.page)
        assertEquals(Tap.Menu, view.tapAt(390f, 300f))
        view.layout(0, 0, 600, 400)
        settle()
        assertEquals(PagesView.DOUBLE_TAP_ZOOM, view.zoom, 0f)
        assertEquals(Tap.Next, view.tapAt(590f, 300f))
    }

    @Test
    fun aStripOfThePageBeforeDoesNotDecideWhichPairIsShown() {
        show("comic.cbz")
        view.read(twoPages)
        view.goTo(Place(1, document.pages[1].height * 0.9f))
        settle()
        assertEquals(1 to 2, place.page to view.read)
        view.layout(0, 0, 600, 400)
        settle()
        assertEquals(Place(2, 0f), place)
    }

    @Test
    fun goingToTheOtherPageOfAPairMovesNothing() {
        paired()
        val before = screen()
        assertEquals(false, view.goTo(Place(1, 0f)))
        settle()
        assertEquals(0.0, difference(before, screen()), 0.0)
        assertEquals(true, view.goTo(Place(2, 0f)))
    }

    @Test
    fun aLinkOnTheRightPageOfAPairIsFollowed() {
        whole = true
        paired("page-buttons.pdf", ways = twoPages.copy(firstAlone = true))
        val pages = Groups.pairs(document.pages, firstAlone = true)
        for (page in document.pages.indices.filter { it > pages[pages.of(it)].first }) {
            val link = document.links(page).firstOrNull() ?: continue
            view.goTo(Place(page, 0f))
            settle()
            val turner = PageTurner(document.pages, pages).apply { resize(600, 400); goTo(Place(page, 0f)) }
            val (area, scale) = turner.area(page) to turner.scale(page)
            val at = link.areas.first()
            tap(area.left + (at.left + at.width / 2) * scale, area.top + (at.top + at.height / 2) * scale)
            settle()
            assertEquals(listOf(link.goes), followed)
            return
        }
        throw AssertionError("no such link")
    }

    @Test
    fun aPlaceIsKeptUntilTheScreenHasASize() {
        document = Document.open(fixture("comic.cbz"), ScreenSize(80.0, 160.0))
        val at = Place(1, document.pages[1].height * 0.9f)
        for ((ways, there) in listOf(Ways(Way.Turn, Way.Scroll) to at, Ways(Way.Scroll, Way.Turn) to Place(2, 0f))) {
            val view = PagesView(view.context) { it.run() }
            val told = mutableListOf<Place>()
            view.onMoved = { moved, _ -> told += moved }
            view.show(document, at, ways, read = 2)
            view.layout(0, 0, 600, 400)
            settle()
            assertEquals(there, told.last())
            assertEquals(2, view.read)
            assertEquals(setOf(at, there), told.toSet())
        }
    }

    @Test
    fun theZoomOfAPairThatIsCutShortIsForPairs() {
        paired()
        var told = Zooms()
        view.onZoomed = { told = it }
        repeat(2) {
            val down = SystemClock.uptimeMillis()
            touch(MotionEvent.ACTION_DOWN, 300f, 300f, down)
            if (it == 0) settle(30)
            touch(MotionEvent.ACTION_UP, 300f, 300f, down)
            if (it == 0) settle(70)
        }
        view.layout(0, 0, 400, 600)
        assertEquals(Zooms(twoPages = PagesView.DOUBLE_TAP_ZOOM), told)
        assertEquals(1f, view.zoom, 0f)
    }

    @Test
    fun aLinkInAZoomedPairGoesToItsPage() {
        paired()
        doubleTap(300f, 200f)
        view.goTo(Place(3, 0f), room = true, across = 0f)
        settle()
        assertEquals(3, place.page)
        assertEquals(document.drawPart(3, 10f, 0, 0, 50, 50).getPixel(20, 20), screen().getPixel(5, 200))
    }

    @Test
    fun noLineIsSeenBetweenThePagesOfAPair() {
        document = Document.open(fixture("images.epub"), ScreenSize(80.0, 150.0))
        view.setBackgroundColor(Color.BLACK)
        view.show(document, Place(0, 0f), twoPages)
        for (height in 380..420) {
            view.layout(0, 0, 601, height)
            settle()
            val pairs = Groups.pairs(document.pages, firstAlone = false)
            val seam = PageTurner(document.pages, pairs).apply { resize(601, height) }.area(1).left.toInt()
            val screen = screen()
            for (x in seam - 2..seam + 2) assertEquals("$height $x", Color.WHITE, screen.getPixel(x, 2))
        }
    }

    /** Holds a page that was pulled from one place to another. */
    private fun pull(fromX: Float, toX: Float) {
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, fromX, 200f, down)
        for (step in 1..10) {
            settle(20)
            touch(MotionEvent.ACTION_MOVE, fromX + (toX - fromX) * step / 10, 200f, down)
        }
    }

    @Test
    fun aSwipeMovesThePagesInsideTheirFrame() {
        view.setBackgroundColor(Color.BLACK)
        settle()
        paired()
        val before = screen()
        pull(500f, 300f)
        val during = screen()
        // The pair is 533 wide, in the middle of 600.
        for (x in listOf(2, 20, 32, 568, 580, 597)) assertEquals("$x", Color.BLACK, during.getPixel(x, 200))
        // The second page is on the left now, and the next pair is right behind.
        assertEquals(before.getPixel(500, 200), during.getPixel(300, 200))
        val next = during.getPixel(560, 200)
        assertNotEquals(Color.BLACK, next)
        assertNotEquals(before.getPixel(560, 200), next)
        for (x in 34..565) assertNotEquals("$x", Color.BLACK, during.getPixel(x, 200))
    }

    @Test
    fun theEdgesOfThePagesStayOnTheSamePixelsInATurn() {
        view.setBackgroundColor(Color.BLACK)
        settle()
        fun beside() = screen().let { screen -> (0 until screen.width).filter { screen.getPixel(it, 200) == Color.BLACK } }
        for (wide in 600..603) {
            paired()
            view.layout(0, 0, wide, 400)
            settle()
            val still = beside()
            pull(500f, 300f)
            assertEquals("$wide, swipe", still, beside())
            touch(MotionEvent.ACTION_CANCEL, 300f, 200f, SystemClock.uptimeMillis())
            settle()
            tap(590f, 200f)
            pull(500f, 200f)
            assertEquals("$wide, tap", still, beside())
            touch(MotionEvent.ACTION_CANCEL, 200f, 200f, SystemClock.uptimeMillis())
            settle()
        }
    }

    @Test
    fun onlyThePagesChangeWhenATapTurnsAPair() {
        view.setBackgroundColor(Color.BLACK)
        settle()
        paired()
        val before = screen()
        // The finger holds what the tap began.
        tap(590f, 200f)
        pull(500f, 200f)
        val during = screen()
        // The pair is 533 wide, in the middle of 600.
        for (x in listOf(2, 20, 32, 568, 580, 597)) assertEquals("$x", Color.BLACK, during.getPixel(x, 200))
        for (x in listOf(100, 290, 564)) assertNotEquals("$x", before.getPixel(x, 200), during.getPixel(x, 200))
        // Each is about half there: the first page is red and the third blue, or the other way round.
        val (red, blue) = during.getPixel(200, 200).let { Color.red(it) to Color.blue(it) }
        assertEquals("$red $blue", 255.0, (red + blue).toDouble(), 3.0)
        assertTrue("$red $blue", minOf(red, blue) > 90)
        // The next page still has some way to slide, so only the old one is here.
        assertEquals(before.getPixel(40, 200), during.getPixel(40, 200))
    }

    @Test
    fun allOfThePagesIsSharpWhenAFingerHoldsAFade() {
        document = Document.open(fixture("mixed-sizes.pdf"), ScreenSize(80.0, 160.0))
        view.show(document, Place(0, 0f), ways(turning = true), Zooms(upright = 0.5f))
        settle()
        tap(390f, 300f)
        pull(300f, 100f)
        settle()
        assertEquals(setOf(0, 1), view.sharp.map { it.page }.toSet())
        for (part in view.sharp) {
            val wide = document.pages[part.page].width * part.scale
            assertEquals("${part.page}", 0, part.x)
            assertEquals("${part.page}", wide, part.image.width.toFloat(), 1.5f)
        }
    }

    @Test
    fun whatIsNoLongerCoveredFadesOut() {
        view.setBackgroundColor(Color.BLACK)
        settle()
        // From two pages to the last one, on the left.
        paired(at = Place(1, 0f), ways = twoPages.copy(firstAlone = true))
        val before = screen().getPixel(450, 200)
        // The finger holds what the tap began.
        tap(590f, 200f)
        pull(500f, 200f)
        val during = screen().getPixel(450, 200)
        assertNotEquals(before, during)
        assertNotEquals(Color.BLACK, during)
    }
}
