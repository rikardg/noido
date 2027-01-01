package io.github.rikardg.noido

import android.app.Application
import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.SavedStateHandle
import java.io.IOException
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/** What the shelf knows of a document that is opened. */
data class Kept(val place: Place?, val ways: Ways, val zooms: Zooms = Zooms())

/** What [shelf] knows of [document]. If it can't be read, it is as new. */
fun kept(shelf: () -> Shelf, id: String, document: Document): Kept = try {
    val place = shelf().place(id)?.let(document::find)
    val ways = Ways(
        upright = wayOf(shelf().turning(id) ?: document.isTurned()),
        onItsSide = shelf().onItsSide(id),
        firstAlone = shelf().firstAlone(id) ?: true,
    )
    Kept(place, ways, shelf().zooms(id) ?: Zooms())
} catch (_: IOException) {
    Kept(null, Ways(wayOf(document.isTurned())))
}

private fun wayOf(turning: Boolean) = if (turning) Way.Turn else Way.Scroll

/** What the app shows. */
sealed interface Showing {
    data object List : Showing

    /** [id] is null for a file from another app, which has none yet. */
    data class Opening(val id: String?) : Showing

    data class Pages(val id: String, val document: Document) : Showing
}

/**
 * The open document. It stays while Android makes the screen anew, and
 * [state] while Android closes the app in the background.
 */
class Opened(
    app: Application,
    private val state: SavedStateHandle,
    private val shelf: () -> Shelf,
    private val background: Executor,
    /** One thread, so that places are written in the order they were read. */
    private val saving: Executor,
) : AndroidViewModel(app), Reader {
    // A thread for each document, so that one that was left while it was
    // laid out doesn't hold up the next.
    constructor(app: Application, state: SavedStateHandle) : this(
        app, state, { (app as Noido).shelf }, Executors.newCachedThreadPool(), oneThread,
    )

    var showing: Showing by mutableStateOf(Showing.List)
        private set

    /** Why the last document couldn't be opened. */
    var failure: Failure? by mutableStateOf(null)
        private set

    override var place = Place(0, 0f)
        private set
    private var progress = 0f
    override var read = 0
        private set
    override var ways by mutableStateOf(Ways())
        private set

    override var zooms = Zooms()
        private set

    // Android reads it from now on, in the background.
    private val seen = app.getSharedPreferences("seen", Context.MODE_PRIVATE)
    private var unseen by mutableStateOf(true)
    override val hint get() = unseen

    override fun hintSeen() {
        unseen = false
        seen.edit { putBoolean(TAP_AREAS, true) }
    }

    /** The screen as it was last, also after Android closed the app. */
    var screen: ScreenSize?
        get() = state.get<DoubleArray>(SCREEN)?.let { (width, height, top, bottom) ->
            ScreenSize(width, height, top, bottom)
        }
        set(size) {
            state[SCREEN] = size?.run { doubleArrayOf(width, height, insetTop, insetBottom) }
        }

    /** Is told once the reader went to the list and the place is saved. */
    var onLeft: () -> Unit = {}

    /** The last document. It stays open in the list, to go back to at once. */
    private var last: Showing.Pages? = null

    /** The place of [last] as it was saved, or found when it was opened. */
    private var saved: String? = null

    /** The same for the zoom. */
    private var savedZooms: Zooms? = null

    /** Goes up with each call, so that only the last one is shown. */
    private var calls = 0
    private val main = Handler(Looper.getMainLooper())
    private val saveSoon = Runnable { save() }

    /** Whether a file from another app was on its way when Android closed the app. */
    val wasExpecting get() = state[EXPECTING] ?: false && showing == Showing.List

    /** Whether another app has sent what is shown, and the reader came from there. */
    var fromOtherApp: Boolean
        get() = state[FROM_OTHER_APP] ?: false
        private set(from) {
            state[FROM_OTHER_APP] = from
        }

    /** The reader came to noido by itself. */
    fun forgetOtherApp() {
        fromOtherApp = false
    }

    /** Opens what was shown when Android closed the app, if it was a document. */
    fun restore(screen: ScreenSize) {
        val id: String = state[ID] ?: return
        if (showing == Showing.List) load(Entry(id, state[TITLE] ?: "", 0, 0), screen)
    }

    /** Opens a document of the shelf, laid out for [screen]. */
    fun open(entry: Entry, screen: ScreenSize) {
        fromOtherApp = false
        load(entry, screen)
    }

    private fun load(entry: Entry, screen: ScreenSize) {
        val id = entry.id
        val call = ++calls
        failure = null
        last?.takeIf { it.id == id }?.let { return show(it, entry.title) }
        close()
        show(Showing.Opening(id), entry.title)
        background.execute {
            val result = try {
                Result.success(Document.open(shelf().file(id), screen))
            } catch (why: IOException) {
                Result.failure(why)
            }
            // After the places that are still being written.
            saving.execute {
                val opening = result.map { it to kept(shelf, id, it) }
                main.post { opened(call, entry, opening) }
            }
        }
    }

    private fun opened(call: Int, entry: Entry, result: Result<Pair<Document, Kept>>) {
        if (call != calls) {
            result.getOrNull()?.first?.close()
            return
        }
        result.fold({ (document, kept) -> start(entry.id, entry.title, document, kept) }) {
            failure = Failure(entry.title.ifEmpty { null }, it.message.orEmpty())
            showList()
        }
    }

    /**
     * Shows a document that is open already, unless the reader has gone on to
     * another.
     */
    fun show(id: String, document: Document, kept: Kept) {
        if (showing == Showing.List) showNow(id, document, kept) else document.close()
    }

    private fun showNow(id: String, document: Document, kept: Kept) {
        val same = last?.takeIf { it.id == id }
        if (same != null) {
            document.close()
            show(same, "")
        } else {
            close()
            start(id, "", document, kept)
        }
    }

    /** A file from another app that is on its way. */
    inner class Arriving internal constructor(private val call: Int) {
        /** Shows it, unless the reader has gone on to something else. */
        fun show(id: String, document: Document, kept: Kept) {
            if (call == calls) showNow(id, document, kept) else document.close()
        }

        fun fail() {
            if (call == calls) showList()
        }
    }

    /** Waits for a file, in the place of what is shown. */
    fun expect(): Arriving {
        save()
        fromOtherApp = true
        show(Showing.Opening(null), "")
        return Arriving(++calls)
    }

    /** A new version of the open document that is on its way. */
    inner class Renewing internal constructor(private val call: Int, private val old: Showing.Pages) {
        private val place = textOf(old.document)
        private val chosen = ways
        private val zoomed = zooms

        /** Shows it where the reader is in the old one, also if they left and came back. */
        fun show(document: Document) {
            val id = old.id
            val open = last?.takeIf { it.id == id }
            val at = if (open != null) textOf(open.document) else place
            val found = at?.let(document::find)
            val kept = if (open != null) Kept(found, ways, zooms) else Kept(found, chosen, zoomed)
            // It isn't the document any more.
            if (open != null) close()
            if (idOf(showing) == id) {
                calls++
                start(id, "", document, kept)
            } else {
                document.close()
            }
        }

        fun fail() {
            if (call == calls) show(old, "")
        }
    }

    /** Waits for a new version of the document that is shown. */
    fun renew(): Renewing? {
        val old = showing as? Showing.Pages ?: return null
        save()
        show(Showing.Opening(old.id), "")
        return Renewing(++calls, old)
    }

    private fun start(id: String, title: String, document: Document, kept: Kept) {
        place = kept.place ?: Place(0, 0f)
        read = place.page
        ways = kept.ways
        zooms = kept.zooms
        savedZooms = zooms
        unseen = !seen.getBoolean(TAP_AREAS, false)
        progress = 0f
        saved = textOf(document)
        val pages = Showing.Pages(id, document)
        last = pages
        show(pages, title)
    }

    private fun show(what: Showing, title: String) {
        showing = what
        state[ID] = idOf(what)
        state[TITLE] = title
        state[EXPECTING] = what is Showing.Opening && what.id == null
    }

    private fun idOf(what: Showing) = when (what) {
        Showing.List -> null
        is Showing.Opening -> what.id
        is Showing.Pages -> what.id
    }

    private fun showList() {
        fromOtherApp = false
        show(Showing.List, "")
    }

    override fun moved(place: Place, progress: Float, read: Int) {
        this.place = place
        this.read = read
        this.progress = progress
        saveOnceStill()
    }

    override fun zoomed(zooms: Zooms) {
        this.zooms = zooms
        saveOnceStill()
    }

    private fun saveOnceStill() {
        main.removeCallbacks(saveSoon)
        main.postDelayed(saveSoon, REST_MS)
    }

    override fun choose(ways: Ways) {
        val id = last?.id ?: return
        val before = this.ways
        this.ways = ways
        saving.execute {
            try {
                if (ways.upright != before.upright) shelf().setTurning(id, ways.upright == Way.Turn)
                if (ways.onItsSide != before.onItsSide) ways.onItsSide?.let { shelf().setOnItsSide(id, it) }
                if (ways.firstAlone != before.firstAlone) shelf().setFirstAlone(id, ways.firstAlone)
            } catch (_: IOException) {
                // It holds until the document is closed.
            }
        }
    }

    /** Saves the place and the zoom now, if they are others than the last time. */
    fun save() {
        main.removeCallbacks(saveSoon)
        val (id, document) = last ?: return
        saveZooms(id)
        val text = textOf(document) ?: return
        if (text == saved) return
        saved = text
        val progress = progress
        saving.execute {
            try {
                shelf().setPlace(id, text, progress)
            } catch (_: IOException) {
                // Tried again at the next chance.
                main.post { if (saved == text) saved = null }
            }
        }
    }

    private fun saveZooms(id: String) {
        val zooms = zooms
        if (zooms == savedZooms) return
        savedZooms = zooms
        saving.execute {
            try {
                shelf().setZooms(id, zooms)
            } catch (_: IOException) {
                main.post { if (savedZooms == zooms) savedZooms = null }
            }
        }
    }

    private fun textOf(document: Document) = try {
        document.save(place)
    } catch (_: IOException) {
        null
    }

    private fun close() {
        save()
        last?.document?.close()
        last = null
    }

    /** Goes to the list, or stops waiting for a document. */
    override fun leave() {
        calls++
        save()
        showList()
        saving.execute { main.post { onLeft() } }
    }

    /** Closes the document [id], which is about to be removed. */
    fun forget(id: String) {
        val removed = last?.takeIf { it.id == id } ?: return
        // Its place goes with it.
        last = null
        main.removeCallbacks(saveSoon)
        removed.document.close()
        leave()
    }

    fun forgetFailure() {
        failure = null
    }

    /**
     * Lets go of the document if it isn't shown, and isn't about to be again:
     * Android is short of memory.
     */
    fun release() {
        if (last?.id != idOf(showing)) close()
    }

    /** The state stays: Android may only have closed the app for now. */
    override fun onCleared() {
        calls++
        close()
    }

    internal companion object {
        private const val ID = "shown"
        private const val TITLE = "title"
        private const val EXPECTING = "expecting"
        private const val FROM_OTHER_APP = "from other app"
        private const val SCREEN = "screen"
        private const val TAP_AREAS = "tap areas"

        /** How long the reader has to rest before the place and the zoom are saved. */
        private const val REST_MS = 1000L

        /** For the whole app: a new screen must not overtake the last one. */
        val oneThread: Executor by lazy { Executors.newSingleThreadExecutor() }
    }
}
