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
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.animation.DecelerateInterpolator
import android.widget.OverScroller
import androidx.core.graphics.withClip
import java.io.IOException
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * The pages of a document, to turn or scroll, and to zoom.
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

    /** Is told when the reader zooms. */
    var onZoomed: (Zooms) -> Unit = {}
    private var zooms = Zooms()

    /** Whether the screen was on its side when the pages were fitted to it. */
    private var onItsSide = false

    /** Is told when a tap asks for the menu, or to close it. */
    var onMenu: () -> Unit = {}

    /** Is told where the link goes that the reader tapped. */
    var onFollow: (Goes) -> Unit = {}

    /** Whether the menu is over the pages. Every tap closes it then. */
    var menuShown = false

    /** What the camera takes of a side of the screen. Pages are fitted between the two. */
    var side = 0
        set(value) {
            if (field == value) return
            field = value
            if (width > 0) fit(wider = true)
        }

    private var ways = Ways()

    /** Whether two pages are shown side by side unless the reader chooses otherwise. */
    private val tablet get() = resources.configuration.smallestScreenWidthDp >= Ways.TABLET_DP

    /** The page that has the largest part of the screen: the one that is read. */
    var read = 0
        private set

    /** Which layout the pages have. It is only for good when the screen has a size. */
    private data class Look(val way: Way, val firstAlone: Boolean, val sized: Boolean) {
        val paired get() = way == Way.TwoPages
    }

    private data class Shown(
        val document: Document,
        val column: PageLayout,
        val images: PageImages<Bitmap>,
        val look: Look,
    ) {
        /** Of the pages that were on the screen for a while. */
        val links = mutableMapOf<Int, List<Link>>()
    }

    /** A part of a page, drawn for the zoom at that time. */
    internal class Sharp(val page: Int, val scale: Float, val x: Int, val y: Int, val image: Bitmap)

    private var shown: Shown? = null
    internal var sharp = emptyList<Sharp>()
        private set

    /** Goes up with each move, so that parts for an earlier one are let go. */
    @Volatile
    private var move = 0
    private val main = Handler(Looper.getMainLooper())
    private val sharpen = Runnable { sharpen() }
    private val scroller = OverScroller(context)
    private var zooming: ValueAnimator? = null
    private var turning: ValueAnimator? = null
    private var stepping: ValueAnimator? = null
    private val smooth = Paint(Paint.FILTER_BITMAP_FLAG)
    private val paper = Paint().apply { color = Color.WHITE }
    private val area = RectF()

    /** Pages that wait to be drawn aren't any more, as nobody can see them. */
    @Volatile
    private var hidden = false

    /** Shows [place]. When the pages are turned, that with the page that was [read] is shown. */
    fun show(
        document: Document,
        place: Place,
        ways: Ways = Ways(),
        zooms: Zooms = Zooms(),
        read: Int = place.page,
    ) {
        stop()
        this.ways = ways
        this.zooms = zooms
        this.read = read
        layOut(document, place)
    }

    /** What the pages should look like on this screen. */
    private fun look(): Look {
        val way = ways.on(itsSide = width > height, tablet)
        // It only makes a difference to pairs.
        return Look(way, way == Way.TwoPages && ways.firstAlone, width > 0)
    }

    private fun layOut(document: Document, place: Place) {
        val look = look()
        val pages = document.pages
        val column = when (look.way) {
            Way.Turn -> PageTurner(pages)
            Way.TwoPages -> PageTurner(pages, Groups.pairs(pages, look.firstAlone))
            Way.Scroll -> PageColumn(pages, GAP_DP * resources.displayMetrics.density)
        }
        val keep = column is PageColumn || read == place.page || !look.sized
        column.goTo(if (keep) place else Place(read, 0f))
        onItsSide = width > height
        if (width > 0) column.resize(width, height, side, zooms.on(onItsSide, look.paired))
        val images = PageImages<Bitmap>(pages.size, memoryLimit(), if (look.paired) 2 else 1) { it.allocationByteCount.toLong() }
        shown = Shown(document, column, images, look)
        sharp = emptyList()
        moved()
    }

    /** How far a page that is zoomed in is moved sideways, from 0 to 1. */
    val across get() = shown?.column?.run { if (maxX > 0) x / maxX else 0f } ?: 0f

    internal val zoom get() = shown?.column?.zoom ?: 1f

    /** Where the pages are on the screen, for the tests. */
    internal val layout: PageLayout? get() = shown?.column

    /** Whether the pages in view are there, and not just a small image of one. For the tests. */
    internal val isDrawn get() = shown?.run { column.visible.all { images.full(it) != null } } == true

    /** What is at the top of the screen. */
    val place get() = shown?.column?.place()

    /**
     * Goes to [place] at once, with [room] a little below the top of the
     * screen. A page that is zoomed in is moved [across], if that is given;
     * 0 is its left edge.
     * Gives whether the reader sees much of a difference.
     */
    fun goTo(place: Place, room: Boolean = false, across: Float? = null): Boolean {
        val column = shown?.column ?: return false
        stop()
        val was = (column as? PageTurner)?.group
        val page = column.visible.first
        val before = column.area(page)
        val least = ROOM_DP * resources.displayMetrics.density
        val above = if (room) (cutout() + least) / column.scale(place.page) else 0f
        column.goTo(if (room) place.copy(y = maxOf(0f, place.y - above)) else place)
        // One on the right of a pair is at its left edge already.
        val there = across == null || (across == 0f && column is PageTurner)
        if (!there && column.zoom > 1f) column.scrollTo(across * column.maxX, column.y)
        moved()
        // A page that is turned to can be right where the other one was.
        if (column is PageTurner && column.group != was) return true
        val after = column.area(page)
        return hypot(after.left - before.left, after.top - before.top) >= least
    }

    /** Turns the pages from now on, or scrolls them, at the same place. */
    fun read(ways: Ways) {
        this.ways = ways
        val (document, column, _, look) = shown ?: return
        if (look == look()) return
        stop()
        layOut(document, column.place())
    }

    private fun mostShown(column: PageLayout) = column.visible.maxBy {
        val area = column.area(it)
        minOf(height.toFloat(), area.top + area.height) - maxOf(0f, area.top)
    }

    /** An eighth of the memory of the device, and at most 256 MB. */
    private fun memoryLimit(): Long {
        val memory = ActivityManager.MemoryInfo()
        context.getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
        return minOf(memory.totalMem / 8, 256L shl 20)
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) =
        fit(wider = width != oldWidth)

    /** Fits the pages to the screen, which may be [wider] or less wide than before. */
    private fun fit(wider: Boolean) {
        val shown = shown ?: return
        stop()
        if (shown.look != look()) return layOut(shown.document, shown.column.place())
        onItsSide = width > height
        shown.column.resize(width, height, side, zooms.on(onItsSide, shown.look.paired))
        // A page that is turned is fitted to the height as well.
        if (wider || shown.column is PageTurner) {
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
        (shown.column as? PageTurner)?.settle()
        main.removeCallbacks(sharpen)
        move++
        shown.images.forget()
        sharp = emptyList()
        shown.document.releaseMemory()
    }

    private fun moved() {
        val shown = shown ?: return
        if (width > 0) read = if (shown.column is PageTurner) shown.column.place().page else mostShown(shown.column)
        onMoved(shown.column.place(), shown.column.progress())
        move++
        main.removeCallbacks(sharpen)
        main.postDelayed(sharpen, REST_MS)
        drawPages()
        invalidate()
    }

    /** The reader has zoomed. The screen may have another shape already. */
    private fun zoomed(column: PageLayout) {
        zooms = zooms.with(column.kept, onItsSide, shown?.look?.paired == true)
        onZoomed(zooms)
        moved()
    }

    private fun drawPages() {
        val (document, column, images) = shown ?: return
        if (width == 0 || windowVisibility != VISIBLE) return
        images.look(column.visible)
        while (true) {
            val draw = images.next() ?: break
            val (width, height) = sizeOf(draw.page, draw.small)
            inBackground({ if (hidden) null else document.drawPage(draw.page, width, height) }) {
                images.done(draw, it)
                drawPages()
                invalidate()
            }
        }
    }

    /** The size to draw an image of a page in, which is the same however it is zoomed. */
    private fun sizeOf(page: Int, small: Boolean): Pair<Int, Int> {
        val (document, column) = shown!!
        val (size, fit) = document.pages[page] to column.fit(page)
        return imageSize(size.width * fit, size.height * fit, small)
    }

    /** Draws what is on the screen as sharp as the screen is. */
    private fun sharpen() {
        val (document, column, images) = shown ?: return
        if (width == 0 || windowVisibility != VISIBLE) return
        val round = move
        val visible = column.visible
        askForLinks(shown ?: return)
        sharp = sharp.filter { it.page in visible }
        for (page in visible) {
            val area = (column as? PageTurner)?.drawn(page) ?: column.area(page)
            val scale = column.scale(page)
            val (full, _) = sizeOf(page, small = false)
            // An image that is made much smaller isn't sharp either.
            if (abs(full - area.width) <= 1) {
                sharp = sharp.filter { it.page != page }
                continue
            }
            val x = maxOf(0f, -area.left).toInt()
            val y = maxOf(0f, -area.top).toInt()
            // One more, as the page may start between two pixels.
            val wide = minOf(ceil(area.width).toInt() - x, ceil(width - maxOf(0f, area.left)).toInt() + 1)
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

    private fun askForLinks(shown: Shown) {
        for (page in shown.column.visible) {
            if (page in shown.links) continue
            // None until they are there, or if the page is damaged.
            shown.links[page] = emptyList()
            inBackground({ shown.document.links(page) }) { shown.links[page] = it.orEmpty() }
        }
    }

    /** Gives [then] the result on the main thread, or null if there is none. */
    private fun <T> inBackground(work: () -> T?, then: (T?) -> Unit) = drawing.execute {
        val result = try {
            work()
        } catch (_: IOException) {
            // A damaged page, or the document was closed meanwhile.
            null
        } catch (_: OutOfMemoryError) {
            null
        }
        main.post { then(result) }
    }

    override fun onDraw(canvas: Canvas) {
        val shown = shown ?: return
        val column = shown.column
        val turner = column as? PageTurner
        val fade = turner?.fade
        if (fade != null) return canvas.drawFade(shown, turner, fade)
        if (turner?.frame == null) return canvas.drawPages(shown, column.visible, column::area)
        val frame = around(column.visible, turner)
        canvas.withClip(frame.left, 0f, frame.right, height.toFloat()) {
            drawPages(shown, column.visible, column::area)
        }
    }

    /** Only the pages change, and what is beside them stays as it is. */
    private fun Canvas.drawFade(shown: Shown, turner: PageTurner, fade: Fade) {
        val (below, above) = around(fade.below, turner) to around(fade.above, turner)
        if (!above.contains(below)) {
            // What won't be covered has to go.
            withLayer(below, 1 - fade.progress) { drawPages(shown, fade.below, turner::placed) }
        }
        withClip(above) {
            drawPages(shown, fade.below, turner::placed)
            withLayer(above, fade.progress) {
                translate((1 - fade.progress) * SLIDE * above.width(), 0f)
                drawPages(shown, fade.above, turner::placed)
            }
        }
    }

    /** The pixels that these pages are on when they aren't being turned. */
    private fun around(pages: IntRange, turner: PageTurner): RectF {
        val all = RectF()
        var end = Float.NaN
        for (page in pages) {
            fit(turner.placed(page), sizeOf(page, small = false), end)
            end = area.right
            all.union(area)
        }
        return all.apply { set(floor(left), floor(top), ceil(right), ceil(bottom)) }
    }

    private inline fun Canvas.withLayer(area: RectF, there: Float, draw: () -> Unit) {
        val saved = saveLayerAlpha(area, (there * 255).roundToInt().coerceIn(0, 255))
        draw()
        restoreToCount(saved)
    }

    private fun Canvas.drawPages(shown: Shown, pages: IntRange, place: (Int) -> Area) {
        var end = Float.NaN
        for (page in pages) {
            val at = place(page)
            val image = shown.images.full(page) ?: shown.images.small(page)
            // Also a small image, so that the edges stay when the other one comes.
            fit(at, sizeOf(page, small = false), end)
            end = area.right
            if (image == null) drawRect(area, paper) else drawBitmap(image, null, area, smooth)
            for (part in sharp) {
                if (part.page != page) continue
                val scale = shown.column.scale(page) / part.scale
                val left = at.left + part.x * scale
                val top = at.top + part.y * scale
                fit(Area(left, top, part.image.width * scale, part.image.height * scale), part.image.run { width to height })
                drawBitmap(part.image, null, area, smooth)
            }
        }
    }

    /**
     * Makes [area] the part of the screen for an image that belongs [at] a
     * place, where the page before it ends at [end]. If the image is shown in
     * its own [size], it goes on whole pixels: between them, text would be
     * blurred.
     */
    private fun fit(at: Area, size: Pair<Int, Int>, end: Float = Float.NaN) {
        area.set(at.left, at.top, at.left + at.width, at.top + at.height)
        // Whole pixels could leave a line between the pages of a pair.
        if (abs(area.left - end) < 2) area.left = end
        val (wide, high) = size
        if (abs(area.width() - wide) >= 1 || abs(area.height() - high) >= 1) return
        val (left, top) = area.left.roundToInt().toFloat() to area.top.roundToInt().toFloat()
        area.set(left, top, left + wide, top + high)
    }

    private fun stop() {
        scroller.forceFinished(true)
        turning?.cancel()
        turning = null
        // Halfway, the page would look whole and not be, or not be as it was
        // asked for. The next tap goes on from where the last one was going.
        zooming?.takeIf { it.isRunning }?.end()
        zooming = null
        stepping?.takeIf { it.isRunning }?.end()
        stepping = null
    }

    private fun cutout() = rootWindowInsets?.displayCutout?.safeInsetTop ?: 0

    /** The link at a point of the screen. */
    private fun linkAt(x: Float, y: Float): Link? {
        val (_, column) = shown ?: return null
        val reach = REACH_DP * resources.displayMetrics.density
        return column.visible.mapNotNull { page ->
            val (area, scale) = column.area(page) to column.scale(page)
            val near = shown?.links?.get(page)?.nearest((x - area.left) / scale, (y - area.top) / scale, reach / scale)
            near?.let { it.link to it.distance * scale }
        }.minByOrNull { (_, distance) -> distance }?.first
    }

    internal fun tapAt(x: Float, y: Float): Tap {
        val strip = stripOf(height, cutout(), resources.displayMetrics.density)
        return tapAt(x, y, width, height, strip, shown?.column is PageTurner)
    }

    /** Does what a tap on a link, at the side or with the menu open does, if it is one. */
    private fun tapAtOnce(event: MotionEvent): Boolean {
        val tap = tapAt(event.x, event.y)
        // Nobody can aim at a link while its page comes in or moves on.
        val link = if (movingOn) null else linkAt(event.x, event.y)
        when {
            menuShown -> onMenu()
            link != null -> {
                followed = true
                onFollow(link.goes)
            }
            tap == Tap.Menu -> return false
            else -> readOn(if (tap == Tap.Next) 1 else -1)
        }
        return true
    }

    /** Shows more of the page, or turns it if there is no more. */
    private fun readOn(by: Int) {
        val turner = shown?.column as? PageTurner ?: return
        val to = turner.step(by)
        if (to == null) {
            turner.turn(by, atEnd = by < 0)
            return slideIn()
        }
        stepping = ValueAnimator.ofFloat(turner.y, to).apply {
            duration = TURN_MS
            interpolator = DecelerateInterpolator()
            addUpdateListener {
                turner.scrollTo(turner.x, it.animatedValue as Float)
                moved()
            }
            start()
        }
    }

    /** Moves the page from where it is to its place. */
    private fun slideIn() {
        val turner = shown?.column as? PageTurner ?: return
        moved()
        if (turner.shift == 0f) return
        turning = ValueAnimator.ofFloat(turner.shift, 0f).apply {
            duration = TURN_MS
            interpolator = DecelerateInterpolator()
            addUpdateListener {
                turner.shiftBy(it.animatedValue as Float - turner.shift)
                moved()
            }
            start()
        }
    }

    /** The finger was lifted, or Android [took] the swipe, as for Back. */
    private fun lifted(took: Boolean) {
        val turner = shown?.column as? PageTurner ?: return
        // A tap has started it already.
        if (turning != null) return
        if (pulling == true && !took) {
            speeds.computeCurrentVelocity(1000)
            val fast = FAST_DP * resources.displayMetrics.density
            turner.letGo(-speeds.xVelocity, fast)
        }
        if (turner.shift != 0f) slideIn()
    }

    /** Scrolls the pages, or pulls the page aside. */
    private fun drag(byX: Float, byY: Float) {
        val column = shown?.column ?: return
        if (pulling == null) pulling = column is PageTurner && column.zoom <= 1f && abs(byX) > abs(byY)
        if (pulling == true) (column as PageTurner).shiftBy(byX) else column.scrollBy(byX, byY)
        moved()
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

    /** Whether the drag turns the page; null until it has a direction. */
    private var pulling: Boolean? = null
    private val speeds = VelocityTracker.obtain()

    /** Whether the last tap has done something already. */
    private var tapped = false

    /** Whether the finger came down on pages that were moving on. */
    private var stopping = false

    /** Whether it came down on a page that was still moving on. */
    private var movingOn = false

    /** Whether the last tap was on a link. */
    private var followed = false

    /** Whether the last tap closed the menu. A second one may still zoom. */
    private var closedMenu = false
    private var lastX = 0f
    private var lastY = 0f

    private val drags = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onDown(event: MotionEvent): Boolean {
            stopping = !scroller.isFinished
            movingOn = turning?.isRunning == true || stepping?.isRunning == true
            stop()
            (shown?.column as? PageTurner)?.grab()
            return true
        }

        override fun onSingleTapUp(event: MotionEvent): Boolean {
            followed = false
            closedMenu = menuShown
            // Such a tap only stops the pages, unless it closes the menu.
            tapped = (stopping && !menuShown) || tapAtOnce(event)
            return true
        }

        /** It was no double tap. */
        override fun onSingleTapConfirmed(event: MotionEvent): Boolean {
            if (!tapped) onMenu()
            return true
        }

        override fun onScroll(start: MotionEvent?, now: MotionEvent, byX: Float, byY: Float): Boolean {
            drag(byX, byY)
            return true
        }

        override fun onFling(start: MotionEvent?, end: MotionEvent, speedX: Float, speedY: Float): Boolean {
            val column = shown?.column ?: return false
            // A fling counts from the start of the document, which a zoom moves.
            if (pulling == true || zooming?.isRunning == true) return true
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
                    drag(lastX - event.x, lastY - event.y)
                    lastX = event.x
                    lastY = event.y
                }
                MotionEvent.ACTION_UP -> when {
                    // The first one was on a link, and this is another place.
                    swiping || followed || tapAtOnce(event) -> {}
                    // The first one was a tap of its own, and so is this.
                    tapped && !closedMenu -> onMenu()
                    else -> zoomTo(if (abs(column.zoom - 1) > 0.01f) 1f else DOUBLE_TAP_ZOOM, event.x, event.y)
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
            private val pinch = Pinch()

            override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
                pinch.start()
                return true
            }

            override fun onScale(detector: ScaleGestureDetector): Boolean {
                // No page is pulled aside until the next touch.
                pulling = false
                val column = shown?.column ?: return true
                val by = pinch.by(column.zoom, detector.scaleFactor)
                column.zoomBy(by.factor, detector.focusX, detector.focusY)
                if (by.caught) performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                zoomed(column)
                return true
            }

            override fun onScaleEnd(detector: ScaleGestureDetector) {
                val column = shown?.column ?: return
                // It looks whole, or as wide as the screen, but isn't quite.
                val near = listOf(1f, column.least).minBy { abs(column.zoom - it) }
                val off = abs(column.zoom / near - 1)
                if (off > 0 && off < NEAR) zoomTo(near, detector.focusX, detector.focusY)
            }
        }).apply { isQuickScaleEnabled = false }

    private fun zoomTo(zoom: Float, x: Float, y: Float) {
        val column = shown?.column ?: return
        // Else it could be the page on its way out that is kept in place.
        (column as? PageTurner)?.settle()
        // A step that ends at an edge would lose what is at the focus.
        val page = column.visible.lastOrNull { column.area(it).top <= y } ?: column.visible.first
        val (left, top) = column.area(page)
        val across = (x - left) / column.scale(page)
        val down = (y - top) / column.scale(page)
        zooming = ValueAnimator.ofFloat(column.zoom, zoom).apply {
            addUpdateListener {
                column.zoomBy(it.animatedValue as Float / column.zoom, x, y)
                val (atX, atY) = column.area(page)
                val scale = column.scale(page)
                column.scrollBy(atX + across * scale - x, atY + down * scale - y)
                zoomed(column)
            }
            start()
        }
    }

    // TalkBack turns pages in another way, which is still to come.
    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            pulling = null
            speeds.clear()
        }
        speeds.addMovement(event)
        pinches.onTouchEvent(event)
        drags.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_UP -> lifted(took = false)
            MotionEvent.ACTION_CANCEL -> lifted(took = true)
        }
        return true
    }

    companion object {
        const val DOUBLE_TAP_ZOOM = 2.5f
        private const val GAP_DP = 8

        /** How far beside a link a tap still follows it. */
        private const val REACH_DP = 8

        /** Between the top of the screen and the place a link goes to. */
        private const val ROOM_DP = 16

        /** A pinch that ends this near the whole page, or its width, goes all the way. */
        private const val NEAR = 0.05f

        /** A swipe that is faster than this in a second turns the page. */
        private const val FAST_DP = 200
        private const val TURN_MS = 200L

        /** How far a page slides while it fades in, as a part of its width. */
        private const val SLIDE = 0.1f

        /** How long the pages have to rest before the sharp parts are drawn. */
        private const val REST_MS = 80L
        internal val twoThreads: Executor by lazy { Executors.newFixedThreadPool(2) }
    }
}
