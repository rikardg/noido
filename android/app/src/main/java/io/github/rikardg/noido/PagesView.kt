package io.github.rikardg.noido

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.os.Handler
import android.os.Looper
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.view.ViewConfiguration
import android.widget.OverScroller
import java.io.IOException
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * The pages of a document, to scroll and zoom.
 *
 * [drawing] runs what takes long. It should have two threads, as many as
 * a [Document] draws pages at once.
 */
@SuppressLint("ViewConstructor") // Only made in code.
class PagesView(context: Context, private val drawing: Executor = twoThreads) : View(context) {
    /**
     * Is told the place at the top of the screen whenever it changes, and how
     * far that is, from 0 to 1.
     */
    var onMoved: (Place, Float) -> Unit = { _, _ -> }

    private data class Shown(val document: Document, val column: PageColumn, val images: PageImages<Bitmap>)

    /** A part of a page, drawn for the zoom at that time. */
    private class Sharp(val page: Int, val scale: Float, val x: Int, val y: Int, val image: Bitmap)

    private var shown: Shown? = null
    private var sharp = emptyList<Sharp>()

    /** Goes up with each move, so that parts for an earlier one are let go. */
    @Volatile
    private var move = 0
    private val main = Handler(Looper.getMainLooper())
    private val sharpen = Runnable { sharpen() }
    private val scroller = OverScroller(context)
    private var zooming: ValueAnimator? = null
    private val smooth = Paint(Paint.FILTER_BITMAP_FLAG)
    private val paper = Paint().apply { color = Color.WHITE }
    private val area = RectF()

    /** Pages that wait to be drawn aren't any more, as nobody can see them. */
    @Volatile
    private var hidden = false

    fun show(document: Document, place: Place) {
        stop()
        val gap = GAP_DP * resources.displayMetrics.density
        val column = PageColumn(document.pages, gap)
        column.goTo(place)
        if (width > 0) column.resize(width, height)
        shown = Shown(document, column, PageImages(document.pages.size, memoryLimit()) {
            it.allocationByteCount.toLong()
        })
        sharp = emptyList()
        moved()
    }

    /** An eighth of the memory of the device, and at most 256 MB. */
    private fun memoryLimit(): Long {
        val memory = ActivityManager.MemoryInfo()
        context.getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
        return minOf(memory.totalMem / 8, 256L shl 20)
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        val shown = shown ?: return
        stop()
        shown.column.resize(width, height)
        if (width != oldWidth) {
            shown.images.forget()
            sharp = emptyList()
        }
        moved()
    }

    /** Lets go of the images while nobody can see them. */
    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        val shown = shown ?: return
        hidden = visibility != VISIBLE
        if (!hidden) return moved()
        stop()
        main.removeCallbacks(sharpen)
        move++
        shown.images.forget()
        sharp = emptyList()
        shown.document.releaseMemory()
    }

    private fun moved() {
        val shown = shown ?: return
        onMoved(shown.column.place(), shown.column.progress())
        move++
        main.removeCallbacks(sharpen)
        main.postDelayed(sharpen, REST_MS)
        drawPages()
        invalidate()
    }

    private fun drawPages() {
        val (document, column, images) = shown ?: return
        if (width == 0 || windowVisibility != VISIBLE) return
        images.look(column.visible)
        while (true) {
            val draw = images.next() ?: break
            val area = column.area(draw.page)
            val (width, height) =
                imageSize(area.width / column.zoom, area.height / column.zoom, draw.small)
            inBackground({ if (hidden) null else document.drawPage(draw.page, width, height) }) {
                images.done(draw, it)
                drawPages()
                invalidate()
            }
        }
    }

    /** Draws what is on the screen as sharp as the screen is. */
    private fun sharpen() {
        val (document, column, images) = shown ?: return
        if (width == 0 || windowVisibility != VISIBLE) return
        val round = move
        val visible = column.visible
        sharp = sharp.filter { it.page in visible }
        for (page in visible) {
            val area = column.area(page)
            val scale = column.scale(page)
            val (full, _) = imageSize(area.width / column.zoom, area.height / column.zoom, small = false)
            if (full >= area.width - 1) {
                sharp = sharp.filter { it.page != page }
                continue
            }
            val x = maxOf(0f, -area.left).toInt()
            val y = maxOf(0f, -area.top).toInt()
            // One more, as the page may start between two pixels.
            val wide = minOf(ceil(area.width).toInt() - x, width + 1)
            val high = minOf(ceil(area.height).toInt() - y, ceil(height - maxOf(0f, area.top)).toInt() + 1)
            if (wide <= 0 || high <= 0) continue
            inBackground({
                if (move == round) document.drawPart(page, scale, x, y, wide, high) else null
            }) { image ->
                if (move != round || image == null) return@inBackground
                sharp = sharp.filter { it.page != page } + Sharp(page, scale, x, y, image)
                invalidate()
            }
        }
    }

    /** Gives [then] the image on the main thread, or null if there is none. */
    private fun inBackground(draw: () -> Bitmap?, then: (Bitmap?) -> Unit) = drawing.execute {
        val image = try {
            draw()
        } catch (_: IOException) {
            // A damaged page, or the document was closed meanwhile.
            null
        } catch (_: OutOfMemoryError) {
            null
        }
        main.post { then(image) }
    }

    override fun onDraw(canvas: Canvas) {
        val shown = shown ?: return
        for (page in shown.column.visible) {
            val at = shown.column.area(page)
            val image = shown.images.full(page) ?: shown.images.small(page)
            area.set(at.left, at.top, at.left + at.width, at.top + at.height)
            if (image == null) canvas.drawRect(area, paper) else canvas.drawImage(image)
            for (part in sharp) {
                if (part.page != page) continue
                val scale = shown.column.scale(page) / part.scale
                val left = at.left + part.x * scale
                val top = at.top + part.y * scale
                area.set(left, top, left + part.image.width * scale, top + part.image.height * scale)
                canvas.drawImage(part.image)
            }
        }
    }

    /**
     * Draws [image] over [area]. One that has the size of the area goes on
     * whole pixels: between them, text would be blurred.
     */
    private fun Canvas.drawImage(image: Bitmap) {
        if (abs(area.width() - image.width) < 1 && abs(area.height() - image.height) < 1) {
            drawBitmap(image, area.left.roundToInt().toFloat(), area.top.roundToInt().toFloat(), null)
        } else {
            drawBitmap(image, null, area, smooth)
        }
    }

    private fun stop() {
        scroller.forceFinished(true)
        zooming?.cancel()
        zooming = null
    }

    override fun computeScroll() {
        val shown = shown ?: return
        if (scroller.computeScrollOffset()) {
            shown.column.scrollTo(scroller.currX.toFloat(), scroller.currY.toFloat())
            moved()
        }
    }

    // The second touch of a double tap, which may turn out to be a swipe.
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private var swiping = false
    private var lastX = 0f
    private var lastY = 0f

    private val drags = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onDown(event: MotionEvent): Boolean {
            stop()
            return true
        }

        override fun onScroll(start: MotionEvent?, now: MotionEvent, byX: Float, byY: Float): Boolean {
            val column = shown?.column ?: return false
            column.scrollBy(byX, byY)
            moved()
            return true
        }

        override fun onFling(start: MotionEvent?, end: MotionEvent, speedX: Float, speedY: Float): Boolean {
            val column = shown?.column ?: return false
            scroller.fling(
                column.x.toInt(), column.y.toInt(), -speedX.toInt(), -speedY.toInt(),
                0, column.maxX.toInt(), 0, column.maxY.toInt(),
            )
            postInvalidateOnAnimation()
            return true
        }

        // Not `onDoubleTap`: `onDown` comes after it and would stop the zoom.
        // A swipe soon after a tap also comes here, instead of to `onScroll`.
        override fun onDoubleTapEvent(event: MotionEvent): Boolean {
            val column = shown?.column ?: return false
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    swiping = false
                    lastX = event.x
                    lastY = event.y
                }
                MotionEvent.ACTION_MOVE -> {
                    if (hypot(lastX - event.x, lastY - event.y) > slop) swiping = true
                    if (!swiping || pinches.isInProgress) return true
                    column.scrollBy(lastX - event.x, lastY - event.y)
                    lastX = event.x
                    lastY = event.y
                    moved()
                }
                MotionEvent.ACTION_UP -> if (!swiping) {
                    zoomTo(if (column.zoom > 1.01f) 1f else DOUBLE_TAP_ZOOM, event.x, event.y)
                }
            }
            return true
        }
    }).apply {
        // After a long press it would ignore the finger until it is lifted.
        setIsLongpressEnabled(false)
    }

    private val pinches =
        ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScale(detector: ScaleGestureDetector): Boolean {
                shown?.column?.zoomBy(detector.scaleFactor, detector.focusX, detector.focusY)
                moved()
                return true
            }
        }).apply { isQuickScaleEnabled = false }

    private fun zoomTo(zoom: Float, x: Float, y: Float) {
        val column = shown?.column ?: return
        zooming = ValueAnimator.ofFloat(column.zoom, zoom).apply {
            addUpdateListener {
                column.zoomBy(it.animatedValue as Float / column.zoom, x, y)
                moved()
            }
            start()
        }
    }

    // Taps do nothing yet that a click would have to do as well.
    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        pinches.onTouchEvent(event)
        drags.onTouchEvent(event)
        return true
    }

    companion object {
        const val DOUBLE_TAP_ZOOM = 2.5f
        private const val GAP_DP = 8

        /** How long the pages have to rest before the sharp parts are drawn. */
        private const val REST_MS = 80L
        private val twoThreads: Executor by lazy { Executors.newFixedThreadPool(2) }
    }
}
