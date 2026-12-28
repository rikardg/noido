package io.github.rikardg.noido

import android.app.Application
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/** What the app shows. */
sealed interface Showing {
    data object Nothing : Showing

    data object Opening : Showing

    /** [name] is null if the other app didn't give one. */
    data class Failed(val name: String?, val why: String) : Showing

    data class Pages(val document: Document) : Showing
}

/** The open document. It stays while Android makes the screen anew. */
class Opened(app: Application, private val background: Executor) : AndroidViewModel(app) {
    // A thread for each document: a file from the network may never arrive,
    // and must not hold up the next one.
    constructor(app: Application) : this(app, Executors.newCachedThreadPool())

    var showing: Showing by mutableStateOf(Showing.Nothing)
        private set

    /** Where the reader is. */
    var place = Place(0, 0f)

    /** Goes up with each call, so that only the last one is shown. */
    @Volatile
    private var calls = 0
    private val copies = File(app.cacheDir, "open")
    private val main = Handler(Looper.getMainLooper())

    init {
        // Left when the app was closed during a copy.
        copies.deleteRecursively()
        copies.mkdirs()
    }

    /** Copies the file at [uri] and opens the copy, laid out for [screen]. */
    fun open(uri: Uri, screen: ScreenSize) {
        leave()
        showing = Showing.Opening
        val call = calls
        background.execute {
            val result = load(uri, screen) { call == calls }
            main.post {
                if (call == calls) {
                    place = Place(0, 0f)
                    showing = result
                } else {
                    (result as? Showing.Pages)?.document?.close()
                }
            }
        }
    }

    private fun load(uri: Uri, screen: ScreenSize, wanted: () -> Boolean): Showing = try {
        val file = getApplication<Application>().contentResolver.openInputStream(uri)
            ?: throw IOException("the other app gave no file")
        copies.mkdirs()
        val copy = File.createTempFile("copy", null, copies)
        try {
            file.use { from -> copy.outputStream().use { copyWhile(wanted, from, it) } }
            Showing.Pages(Document.open(copy, screen))
        } finally {
            // An open document keeps it for as long as it needs it.
            copy.delete()
        }
    } catch (why: Exception) {
        // The other app may throw anything.
        Showing.Failed(name(uri), why.message ?: why.javaClass.simpleName)
    }

    private fun copyWhile(wanted: () -> Boolean, from: InputStream, to: OutputStream) {
        val buffer = ByteArray(1 shl 16)
        while (true) {
            val length = from.read(buffer)
            if (length < 0) return
            if (!wanted()) throw IOException("stopped")
            to.write(buffer, 0, length)
        }
    }

    private fun name(uri: Uri): String? = try {
        val column = arrayOf(OpenableColumns.DISPLAY_NAME)
        getApplication<Application>().contentResolver.query(uri, column, null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    } catch (_: Exception) {
        null
    }

    /** Closes the document, or stops waiting for one. */
    fun leave() {
        calls++
        (showing as? Showing.Pages)?.document?.close()
        showing = Showing.Nothing
    }

    override fun onCleared() = leave()
}
