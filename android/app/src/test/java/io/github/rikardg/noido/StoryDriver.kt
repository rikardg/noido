package io.github.rikardg.noido

import android.app.Activity
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import android.os.Parcel
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.lifecycle.ViewModelProvider
import java.io.File
import java.io.IOException
import java.time.Duration
import java.util.concurrent.CountDownLatch
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.roundToInt
import org.robolectric.Robolectric
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController

/** A step went wrong, and why. */
class StepFailed(message: String) : Exception(message)

/** What the app for files knows of the file of a story. */
class StoryFiles : ContentProvider() {
    lateinit var file: File

    override fun onCreate() = true

    override fun query(uri: Uri, asked: Array<String>?, w: String?, a: Array<String>?, o: String?): Cursor {
        val known = mapOf<String, Any>("_display_name" to file.name, "last_modified" to file.lastModified())
        val columns = asked!!.filter { it in known }
        return MatrixCursor(columns.toTypedArray()).apply { addRow(columns.map { known[it] }) }
    }

    override fun getType(uri: Uri) = null

    override fun insert(uri: Uri, values: ContentValues?) = null

    override fun delete(uri: Uri, w: String?, a: Array<String>?) = 0

    override fun update(uri: Uri, values: ContentValues?, w: String?, a: Array<String>?) = 0
}

/**
 * Carries out the steps of a story in the real app: it presses the buttons,
 * moves the pages with a finger and looks at what is drawn. [document] is a
 * file in `fixtures/`, which gets a copy in [folder].
 */
class StoryDriver(private val compose: ComposeTestRule, folder: File, document: String) {
    private val file = fixture(document).copyTo(File(folder, document))
    private val app get() = RuntimeEnvironment.getApplication() as Noido

    /** Null while noido is closed. */
    private var controller: ActivityController<MainActivity>? = null

    /** What Android has kept of the app that it closed. */
    private var kept: Bundle? = null
    private var away = false

    internal val activity get() = (controller ?: throw StepFailed("noido is closed")).get()
    private val opened get() = ViewModelProvider(activity)[Opened::class.java]
    private val library get() = ViewModelProvider(activity)[Library::class.java]
    internal val view get() = pagesIn(activity.window.decorView)
    private val documents get() = File(app.filesDir, "documents")

    init {
        setUpBitmaps()
        Robolectric.setupContentProvider(StoryFiles::class.java, "story").file = file
        start()
        addDocument()
    }

    fun carryOut(shape: String, texts: List<String>) {
        if (away && shape !in listOf("come back", "Android closes the app") && !shape.startsWith("add paragraph")) {
            throw StepFailed("another app is in front: `come back` first")
        }
        when (shape) {
            "add paragraph at top: \"…\"" -> addParagraph(texts.single())
            "quit" -> quit()
            "open again" -> openAgain()
            "leave app" -> leave()
            "Android closes the app" -> close()
            "come back" -> comeBack()
            "turn device" -> turn()
            "take new version" -> takeNewVersion()
            "read on to \"…\"" -> readOnTo(texts.single())
            "see \"…\"" -> see(texts.single())
            "expect reading at \"…\"" -> expectReadingAt(texts.single())
            else -> throw StepFailed("the Android driver can't do this step yet")
        }
    }

    /** A new app, which knows only what is in the files. */
    private fun start(state: Bundle? = null) {
        app.javaClass.getDeclaredField("shelf\$delegate").apply { isAccessible = true }
            .set(app, lazy { Shelf(documents) })
        // AndroidX keeps the app that it was given first.
        val factory = ViewModelProvider.AndroidViewModelFactory::class.java
        factory.declaredFields.single { it.type == factory }.apply { isAccessible = true }.set(null, null)
        controller = Robolectric.buildActivity(MainActivity::class.java).run { if (state == null) setup() else setup(state) }
    }

    /** As a reader does who presses the button and picks the file. */
    private fun addDocument() {
        val uri = Uri.parse("content://story/document")
        shadowOf(app.contentResolver).registerInputStreamSupplier(uri) { file.inputStream() }
        waitUntil("the list") { library.entries != null }
        compose.onNodeWithContentDescription(app.getString(R.string.add)).performClick()
        waitUntil("the app for files") { shadowOf(activity).peekNextStartedActivityForResult() != null }
        val asked = shadowOf(activity).nextStartedActivityForResult
        shadowOf(activity).receiveResult(asked.intent, Activity.RESULT_OK, Intent().setData(uri))
        waitUntil("the document in the list") { library.adding.isEmpty() && library.entries?.size == 1 }
        waitUntilOpen()
        // What a tap does where is shown once, until there is one.
        if (shows(R.string.next_page)) tapMiddle()
    }

    private fun waitUntilOpen() = waitUntil("the document") {
        library.failures.firstOrNull()?.let { throw StepFailed("the document can't be added: ${it.why}") }
        opened.failure?.let { throw StepFailed("the document can't be opened: ${it.why}") }
        opened.showing is Showing.Pages && view?.isDrawn == true
    }

    private fun addParagraph(words: String) {
        val new = File(file.path + ".new")
        new.writeText("$words\n\n${file.readText()}")
        // Files only know the time to a second or so.
        val later = file.lastModified() + 60_000
        if (!new.renameTo(file) || !file.setLastModified(later)) throw StepFailed("the file can't be changed")
    }

    /** Another app is in front, and what the reader did is written. */
    private fun leave() {
        (controller ?: throw StepFailed("noido is closed")).pause().stop()
        away = true
        // Android hides the window too, and the pages let go of their images.
        activity.window.decorView.visibility = View.GONE
        val written = CountDownLatch(1)
        Opened.oneThread.execute(written::countDown)
        waitUntil("the end of the saving") { written.count == 0L }
    }

    /** Android tells nobody that it ends an app, so nothing may be saved then. */
    private fun end() {
        val before = written()
        destroy()
        if (written() != before) throw StepFailed("something was only saved after noido had left the screen")
    }

    private fun destroy() {
        controller!!.destroy()
        controller = null
        away = false
        // Each of the two threads that draw gets one, once it has nothing else.
        val last = CountDownLatch(3)
        Opened.oneThread.execute(last::countDown)
        repeat(2) {
            PagesView.twoThreads.execute {
                last.countDown()
                last.await()
            }
        }
        waitUntil("the end of the app") { last.count == 0L }
    }

    /** After the story, so that nothing of it goes on during the next. */
    fun finish() {
        if (controller == null) return
        if (!away) controller!!.pause().stop()
        destroy()
    }

    /** All that is saved of the documents, but not the documents. */
    private fun written() = documents.walk().filter { it.extension == "toml" }.associate { it.path to it.readText() }

    private fun quit() {
        activity
        leave()
        end()
        kept = null
    }

    private fun close() {
        if (!away) throw StepFailed("noido is in front: `leave app` first")
        val state = Bundle()
        controller!!.saveInstanceState(state)
        end()
        // As in another process, where only what can be written is left.
        val parcel = Parcel.obtain()
        parcel.writeBundle(state)
        val bytes = parcel.marshall()
        parcel.recycle()
        val again = Parcel.obtain()
        again.unmarshall(bytes, 0, bytes.size)
        again.setDataPosition(0)
        kept = again.readBundle(javaClass.classLoader)
        again.recycle()
    }

    private fun comeBack() {
        val state = kept
        when {
            away -> {
                activity.window.decorView.visibility = View.VISIBLE
                controller!!.start().resume()
            }
            state != null -> start(state)
            else -> throw StepFailed("noido is in front already, or was quit")
        }
        away = false
        kept = null
        waitUntilOpen()
    }

    private fun openAgain() {
        if (controller != null) throw StepFailed("noido is still open")
        start()
        waitUntil("the list") { library.entries != null }
        if (opened.showing != Showing.List) throw StepFailed("noido doesn't start with the list")
        val entry = library.entries!!.single()
        compose.onNodeWithText(entry.title).performClick()
        waitUntilOpen()
        // That it was read now is written in the background.
        waitUntil("the time of reading") { library.entries!!.single().lastRead != entry.lastRead }
    }

    private fun turn() {
        activity
        val upright = app.resources.configuration.run { screenWidthDp < screenHeightDp }
        RuntimeEnvironment.setQualifiers(if (upright) "+land" else "+port")
        controller!!.configurationChange()
        // Robolectric makes the screen anew, but doesn't show it.
        controller!!.visible()
        waitUntil("the turned screen") {
            view?.run { (width > height) == upright && isDrawn } == true
        }
    }

    private fun takeNewVersion() {
        waitUntil("the question about the new version") { shows(R.string.open_new_version) }
        compose.onNodeWithText(app.getString(R.string.open_new_version)).performClick()
        waitUntil("the new version") { isCurrent() }
        waitUntilOpen()
    }

    /** Whether the open document is the file as it is now. */
    private fun isCurrent(): Boolean {
        val id = (opened.showing as? Showing.Pages)?.id ?: return false
        return try {
            app.shelf.file(id).readBytes().contentEquals(file.readBytes())
        } catch (_: IOException) {
            false
        }
    }

    private fun linesOf(words: String): List<WordLine> {
        if (!isCurrent()) throw StepFailed("the file has changed: `see` what is new in it first")
        val lines = try {
            Words.find(file, activity.screen(), words)
        } catch (why: IOException) {
            throw StepFailed(why.message.orEmpty())
        }
        return lines
    }

    private fun see(words: String) {
        waitUntil("the file as it is now") { isCurrent() }
        linesOf(words)
        waitUntilOpen()
        val layout = view!!.layout!!
        val drawn = layout.visible.map { page -> page to compare(page, layout.area(page)) }
        // One with only its margin in view has nothing to compare.
        if (drawn.all { (_, seen) -> seen.ink == 0L }) throw StepFailed("there is nothing on the pages in view")
        val (wrong, _) = drawn.find { (_, seen) -> !seen.isSame } ?: return
        throw StepFailed("page ${wrong + 1} isn't drawn as it is in the file")
    }

    private fun readOnTo(words: String) {
        val first = linesOf(words).first()
        if (isWellInView(placeOf(first))) return
        openMenu()
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress)).run {
            if (view!!.layout!!.visible.first != first.page) {
                performSemanticsAction(SemanticsActions.SetProgress) { go -> go(first.page.toFloat()).let {} }
            }
        }
        settle()
        tapMiddle()
        if (shows(R.string.scroll)) throw StepFailed("the menu doesn't close")
        // The button that goes back is over the page for a while.
        compose.mainClock.advanceTimeBy(7000)
        // In steps, as a finger has no more room than the screen.
        repeat(20) {
            if (isWellInView(placeOf(first))) return waitUntilOpen()
            val before = view!!.place
            drag(placeOf(first).top - view!!.height / 4f)
            // As near as the page or the ends of the document allow.
            if (view!!.place == before && isInView(placeOf(first))) return waitUntilOpen()
        }
        throw StepFailed("couldn't move the pages to the words: $words")
    }

    private fun expectReadingAt(words: String) {
        val lines = linesOf(words)
        waitUntilOpen()
        val there = lines.filter { isInView(placeOf(it)) }
        if (there.isEmpty()) throw StepFailed("no whole line of the words is on the part that is shown")
        if (there.none { compare(it.page, placeOf(it)).run { ink > 0 && isSame } }) throw StepFailed("the words aren't drawn where they belong")
    }

    /** Where [line] is in the view of the pages, in pixels. */
    private fun placeOf(line: WordLine): Area {
        val layout = view!!.layout!!
        val (page, scale) = layout.area(line.page) to layout.scale(line.page)
        return line.area.run { Area(page.left + left * scale, page.top + top * scale, width * scale, height * scale) }
    }

    private fun isInView(area: Area) = area.run {
        left >= 0 && top >= 0 && left + width <= view!!.width && top + height <= view!!.height
    }

    /** Whether the words stay in view if the screen gets less high, or the text moves a little. */
    private fun isWellInView(area: Area) =
        isInView(area) && area.top >= view!!.height * 0.1f && area.top + area.height <= view!!.height * 0.5f

    /** How dark a part of a page is in all, and how far the screen is from that. */
    private class Seen(val ink: Long, off: Long) {
        // The images may be a part of a pixel apart.
        val isSame = off <= ink / 2
    }

    /**
     * Compares the part of the window in [area] of the pages with what is there
     * on [page] of the file, drawn by the driver itself. Something that lies
     * over the page counts too.
     */
    private fun compare(page: Int, area: Area): Seen {
        val view = view!!
        val window = activity.window.decorView
        val seen = Bitmap.createBitmap(window.width, window.height, Bitmap.Config.ARGB_8888)
        window.draw(Canvas(seen))
        val at = IntArray(2).also(view::getLocationInWindow)
        val (whole, size) = view.layout!!.area(page) to view.layout!!.scale(page)
        val (left, top) = whole.left.roundToInt() to whole.top.roundToInt()
        val document = Document.open(file, activity.screen())
        val own = document.use {
            val (width, height) = it.pages[page]
            it.drawPage(page, (width * size).roundToInt(), (height * size).roundToInt())
        }
        val across = maxOf(0, floor(area.left).toInt())..<minOf(view.width, ceil(area.left + area.width).toInt())
        val down = maxOf(0, floor(area.top).toInt())..<minOf(view.height, ceil(area.top + area.height).toInt())
        var ink = 0L
        var off = 0L
        for (y in down) for (x in across) {
            if (x - left !in 0..<own.width || y - top !in 0..<own.height) continue
            val drawn = light(own.getPixel(x - left, y - top))
            ink += 255 - drawn
            off += abs(drawn - light(seen.getPixel(at[0] + x, at[1] + y)))
        }
        return Seen(ink, off)
    }

    private fun light(color: Int) = ((color shr 16 and 255) + (color shr 8 and 255) + (color and 255)) / 3

    private fun openMenu() {
        compose.runOnUiThread { activity.onBackPressedDispatcher.onBackPressed() }
        waitUntil("the menu") { shows(R.string.scroll) }
    }

    private fun tapMiddle() {
        touch(view!!.width / 2f, view!!.height / 2f, listOf(0f))
        // Until it can't be the first of two.
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        settle()
    }

    /** Moves the pages up by [distance], or as far as the screen has room. */
    private fun drag(distance: Float) {
        val most = view!!.height * 0.7f
        val by = distance.coerceIn(-most, most)
        val from = view!!.height * if (by > 0) 0.85f else 0.15f
        touch(view!!.width / 2f, from, (0..10).map { -by * it / 10 })
        settle()
    }

    /** A finger that comes down at a point, moves [by] so far in turn and rests before it is lifted. */
    private fun touch(x: Float, y: Float, by: List<Float>) = compose.runOnUiThread {
        val at = IntArray(2).also(view!!::getLocationInWindow)
        val down = SystemClock.uptimeMillis()
        fun send(action: Int, moved: Float) {
            val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, at[0] + x, at[1] + y + moved, 0)
            activity.dispatchTouchEvent(event)
            event.recycle()
        }
        send(MotionEvent.ACTION_DOWN, by.first())
        for (moved in by.drop(1)) {
            SystemClock.sleep(20)
            send(MotionEvent.ACTION_MOVE, moved)
        }
        // Else the pages would go on by themselves.
        if (by.size > 1) repeat(3) {
            SystemClock.sleep(100)
            send(MotionEvent.ACTION_MOVE, by.last())
        }
        send(MotionEvent.ACTION_UP, by.last())
    }

    private fun shows(text: Int) = compose.onAllNodesWithText(app.getString(text)).fetchSemanticsNodes().isNotEmpty()

    private fun settle() {
        shadowOf(Looper.getMainLooper()).idle()
        // Without a screen it would wait for one.
        if (controller != null && !away) compose.waitForIdle()
    }

    /** Waits for other threads; the time only guards against a hang. */
    private fun waitUntil(what: String, met: () -> Boolean) {
        val end = System.nanoTime() + 30_000_000_000
        while (true) {
            settle()
            if (met()) return
            if (System.nanoTime() > end) throw StepFailed("it never came: $what")
            Thread.sleep(5)
        }
    }

    private fun pagesIn(view: View): PagesView? = when (view) {
        is PagesView -> view
        is ViewGroup -> (0..<view.childCount).firstNotNullOfOrNull { pagesIn(view.getChildAt(it)) }
        else -> null
    }
}
