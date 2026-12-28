package io.github.rikardg.noido

import android.app.Application
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import java.io.IOException
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/** What the app shows. */
sealed interface Showing {
    data object List : Showing

    data class Opening(val id: String) : Showing

    data class Pages(val id: String, val document: Document) : Showing
}

/** The open document. It stays while Android makes the screen anew. */
class Opened(app: Application, private val shelf: () -> Shelf, private val background: Executor) :
    AndroidViewModel(app) {
    // A thread for each document, so that one that was left while it was
    // laid out doesn't hold up the next.
    constructor(app: Application) : this(app, { (app as Noido).shelf }, Executors.newCachedThreadPool())

    var showing: Showing by mutableStateOf(Showing.List)
        private set

    /** Why the last document couldn't be opened. */
    var failure: Failure? by mutableStateOf(null)
        private set

    /** Where the reader is. */
    var place = Place(0, 0f)

    /** The last document. It stays open in the list, to go back to at once. */
    private var last: Showing.Pages? = null

    /** Goes up with each call, so that only the last one is shown. */
    private var calls = 0
    private val main = Handler(Looper.getMainLooper())

    /** Opens a document of the shelf, laid out for [screen]. */
    fun open(entry: Entry, screen: ScreenSize) {
        val id = entry.id
        val call = ++calls
        failure = null
        last?.takeIf { it.id == id }?.let {
            showing = it
            return
        }
        close()
        showing = Showing.Opening(id)
        background.execute {
            val result = try {
                Result.success(Document.open(shelf().file(id), screen))
            } catch (why: IOException) {
                Result.failure(why)
            }
            main.post {
                if (call != calls) {
                    result.getOrNull()?.close()
                    return@post
                }
                result.fold({ start(id, it) }) {
                    failure = Failure(entry.title, it.message.orEmpty())
                    showing = Showing.List
                }
            }
        }
    }

    /**
     * Shows a document that is open already, unless the reader has gone on
     * to another.
     */
    fun show(id: String, document: Document) {
        val same = last?.takeIf { it.id == id }
        when {
            showing != Showing.List -> document.close()
            same != null -> {
                document.close()
                showing = same
            }
            else -> {
                close()
                start(id, document)
            }
        }
    }

    private fun start(id: String, document: Document) {
        place = Place(0, 0f)
        last = Showing.Pages(id, document)
        showing = last!!
    }

    private fun close() {
        last?.document?.close()
        last = null
    }

    /** Goes to the list, or stops waiting for a document. */
    fun leave() {
        calls++
        showing = Showing.List
    }

    /** Closes the document [id], which is about to be removed. */
    fun forget(id: String) {
        if (last?.id == id) {
            leave()
            close()
        }
    }

    fun forgetFailure() {
        failure = null
    }

    /** Lets go of the document if it isn't shown: Android is short of memory. */
    fun release() {
        if (showing !is Showing.Pages) close()
    }

    override fun onCleared() {
        leave()
        close()
    }
}
