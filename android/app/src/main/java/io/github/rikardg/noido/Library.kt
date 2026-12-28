package io.github.rikardg.noido

import android.app.Application
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.OsConstants
import android.util.LruCache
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

/** A file on its way into the list. [name] is null until it is known. */
class Adding internal constructor() {
    var name: String? by mutableStateOf(null)
        internal set

    @Volatile
    internal var stopped = false
}

/** Why a file couldn't be opened or removed. [name] is null if it has none. */
data class Failure(val name: String?, val why: String, val removing: Boolean = false)

/** The documents in the app, and those that are being added. */
class Library(app: Application, private val shelf: () -> Shelf, private val background: Executor) :
    AndroidViewModel(app) {
    constructor(app: Application) : this(app, { (app as Noido).shelf }, Executors.newCachedThreadPool())

    /** The last read first; null until the list was read. */
    var entries: List<Entry>? by mutableStateOf(null)
        private set
    var adding: List<Adding> by mutableStateOf(emptyList())
        private set
    var failures: List<Failure> by mutableStateOf(emptyList())
        private set

    private val covers = LruCache<String, Bitmap>(60)
    private val main = Handler(Looper.getMainLooper())

    /** One file is laid out at a time: several long ones would fill the memory. */
    private val opening = Any()

    init {
        background.execute { refresh() }
    }

    /**
     * Copies the files at [uris] into the app. If it is one, [ready] gets
     * it, already open: laying out a long text again would take seconds.
     * [failed] is told if that one can't be opened.
     */
    fun add(
        uris: List<Uri>,
        screen: ScreenSize,
        fromOtherApp: Boolean = false,
        failed: () -> Unit = {},
        ready: (String, Document, Kept) -> Unit,
    ) {
        val single = uris.size == 1
        for (uri in uris) {
            val file = Adding()
            adding += file
            // Each on its own: a file from the network may never arrive.
            background.execute { add(uri, file, screen, fromOtherApp, failed.takeIf { single }, ready.takeIf { single }) }
        }
    }

    private fun add(
        uri: Uri,
        file: Adding,
        screen: ScreenSize,
        fromOtherApp: Boolean,
        failed: (() -> Unit)?,
        ready: ((String, Document, Kept) -> Unit)?,
    ) {
        val name = name(uri)
        main.post { file.name = name }
        try {
            val (id, document) = keep(uri, file, name, screen, fromOtherApp)
            val kept = kept(shelf, id, document)
            main.post {
                val wanted = !file.stopped
                adding -= file
                if (wanted && ready != null) ready(id, document, kept) else document.close()
            }
        } catch (why: Exception) {
            // The other app may throw anything.
            val failure = Failure(name, reason(why))
            main.post {
                if (!file.stopped) {
                    failures += failure
                    failed?.invoke()
                }
                adding -= file
            }
        }
        refresh()
    }

    private fun keep(
        uri: Uri,
        file: Adding,
        name: String?,
        screen: ScreenSize,
        fromOtherApp: Boolean,
    ): Pair<String, Document> {
        val copy = shelf().begin()
        try {
            val from = getApplication<Application>().contentResolver.openInputStream(uri)
                ?: throw IOException(getApplication<Application>().getString(R.string.no_file))
            from.use { copy.file.outputStream().use { to -> copyWhile({ !file.stopped }, from, to) } }
            synchronized(opening) {
                if (file.stopped) throw IOException("stopped")
                val document = Document.open(copy.file, screen)
                try {
                    drawCover(document, copy.cover)
                    val title = document.title()
                    if (file.stopped) throw IOException("stopped")
                    val origin = Origin(name, uri.toString(), fromOtherApp, changed(uri))
                    return copy.finish(title, origin) to document
                } catch (why: Exception) {
                    document.close()
                    throw why
                }
            }
        } finally {
            copy.giveUp()
        }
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

    /** The list does without if it can't be drawn. */
    private fun drawCover(document: Document, to: File) {
        try {
            val image = coverOf(document)
            to.outputStream().use { image.compress(WEBP, 80, it) }
        } catch (_: Exception) {
            to.delete()
        }
    }

    private fun reason(why: Exception): String {
        val full = generateSequence<Throwable>(why) { it.cause }
            .any { it is ErrnoException && it.errno == OsConstants.ENOSPC }
        return when {
            full -> getApplication<Application>().getString(R.string.no_room)
            else -> why.message ?: why.javaClass.simpleName
        }
    }

    private fun name(uri: Uri): String? = ask(uri, OpenableColumns.DISPLAY_NAME) { it.getString(0) }

    /** Asked for by itself: some apps refuse if they don't know a column. */
    private fun changed(uri: Uri): Long =
        ask(uri, DocumentsContract.Document.COLUMN_LAST_MODIFIED) { it.getLong(0) } ?: 0

    private fun <T> ask(uri: Uri, column: String, answer: (Cursor) -> T?): T? = try {
        getApplication<Application>().contentResolver.query(uri, arrayOf(column), null, null, null)?.use {
            if (it.moveToFirst()) answer(it) else null
        }
    } catch (_: Exception) {
        null
    }

    /** Reads the list again. */
    fun update() = background.execute { refresh() }

    private fun refresh() {
        try {
            synchronized(this) {
                val now = shelf().entries()
                main.post { entries = now }
            }
        } catch (why: IOException) {
            main.post { failures += Failure(null, reason(why)) }
        }
    }

    /** The small image of a document. Slow the first time. */
    fun cover(id: String): Bitmap? = covers[id] ?: try {
        BitmapFactory.decodeFile(shelf().cover(id).path)?.also { covers.put(id, it) }
    } catch (_: IOException) {
        null
    }

    fun stop(file: Adding) {
        file.stopped = true
        adding -= file
    }

    /** Another app sent something that is no file. */
    fun addNothing() {
        failures += Failure(null, getApplication<Application>().getString(R.string.no_file))
    }

    fun forgetFailures() {
        failures = emptyList()
    }

    /** The document [id] was opened. */
    fun read(id: String) = background.execute {
        try {
            shelf().readNow(id)
        } catch (_: IOException) {
            // Only the order of the list suffers.
        }
        refresh()
    }

    /** The documents must be closed. */
    fun remove(entries: List<Entry>) = background.execute {
        for (entry in entries) {
            try {
                shelf().remove(entry.id)
            } catch (why: IOException) {
                main.post { failures += Failure(entry.title, reason(why), removing = true) }
            }
        }
        refresh()
    }

    /** Moves the document [id] from another app to the others. */
    fun keep(id: String) = background.execute {
        try {
            shelf().keep(id)
        } catch (_: IOException) {
            // It stays where it is, as the list shows.
        }
        refresh()
    }

    override fun onCleared() = adding.forEach(::stop)

    private companion object {
        val WEBP = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Bitmap.CompressFormat.WEBP_LOSSY
        } else {
            @Suppress("DEPRECATION")
            Bitmap.CompressFormat.WEBP
        }
    }
}
