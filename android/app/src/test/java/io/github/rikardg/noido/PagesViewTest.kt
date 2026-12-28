package io.github.rikardg.noido

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PagesViewTest {
    private val drawn = mutableListOf<Runnable>()
    private var hold = false
    private lateinit var document: Document
    private lateinit var view: PagesView
    private var place = Place(0, 0f)

    @Before
    fun setUp() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        view = PagesView(activity) { if (hold) drawn += it else it.run() }
        activity.setContentView(view)
        view.onMoved = { moved, _ -> place = moved }
        settle()
        view.layout(0, 0, 400, 600)
    }

    @After
    fun tearDown() = document.close()

    private fun show(name: String, at: Place = Place(0, 0f)) {
        document = Document.open(fixture(name), ScreenSize(80.0, 160.0))
        view.show(document, at)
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
        .map { Bitmap.createBitmap(page, 0, it, view.width, view.height) }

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

    private fun pinch(from: Float, to: Float) {
        val down = SystemClock.uptimeMillis()
        val fingers = Array(2) { MotionEvent.PointerProperties().apply { id = it } }
        fun send(action: Int, count: Int, apart: Float) {
            val at = Array(2) {
                MotionEvent.PointerCoords().apply {
                    x = 200f + (if (it == 0) -apart else apart) / 2
                    y = 300f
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
        send(MotionEvent.ACTION_UP, 1, to)
        settle()
    }

    @Test
    fun aPinchZoomsInAndOut() {
        show("sample.md")
        val whole = screen()
        pinch(100f, 350f)
        assertTrue("in", difference(whole, screen()) > 1)
        pinch(390f, 60f)
        assertTrue("out", difference(whole, screen()) < 1)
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
}
