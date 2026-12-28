package io.github.rikardg.noido

import android.app.Application
import android.content.Intent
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
import androidx.core.net.toUri
import androidx.lifecycle.AndroidViewModel
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/**
 * A file on its way into the list. [name] is null until it is known, and
 * [renews] is the document that it is a new version of.
 */
class Adding internal constructor(internal val renews: String? = null) {
    var name: String? by mutableStateOf(null)
        internal set

    @Volatile
    internal var stopped = false
}

/** Why a file couldn't be opened or removed. [name] is null if it has none. */
data class Failure(val name: String?, val why: String, val removing: Boolean = false)

/** A document whose file has another version, from [changed]. */
data class Newer(val id: String, val changed: Long)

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

    /** The document whose file has changed, until the reader has chosen. */
    var newer: Newer? by mutableStateOf(null)
        private set
    private var looking: String? = null

    private val covers = LruCache<String, Bitmap>(60)
    private val main = Handler(Looper.getMainLooper())

    /** One file is laid out at a time: several long ones would fill the memory. */
    private val opening = Any()

    /** Held so that access to a file isn't given back while it is being added. */
    private val accesses = Any()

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
        val files = uris.map { it to Adding() }
        adding += files.map { it.second }
        // Several at once, as a file from the network may never arrive.
        for (lane in files.indices.groupBy { it % LANES }.values) {
            background.execute {
                for (at in lane) {
                    val (uri, file) = files[at]
                    add(uri, file, screen, fromOtherApp, if (single) failed else ({})) { id, document, kept ->
                        if (single) ready(id, document, kept) else document.close()
                    }
                }
            }
        }
    }

    private fun add(
        uri: Uri,
        file: Adding,
        screen: ScreenSize,
        fromOtherApp: Boolean,
        failed: () -> Unit,
        ready: (String, Document, Kept) -> Unit,
    ) {
        val name = name(uri)
        main.post { file.name = name }
        // A change from here on may be missing in the copy.
        val changed = changed(uri)
        bring(uri, file, name, screen, failed, finish = { copy, document ->
            val id = synchronized(accesses) {
                if (!fromOtherApp) keepAccess(uri)
                copy.finish(document.title(), Origin(name, uri.toString(), fromOtherApp, changed))
            }
            id to kept(shelf, id, document)
        }) { (id, kept), document -> ready(id, document, kept) }
    }

    /**
     * Copies the file at [uri] and opens it. [finish] gives the copy its
     * place, and [done] gets what that gives and the document.
     */
    private fun <T> bring(
        uri: Uri,
        file: Adding,
        name: String?,
        screen: ScreenSize,
        failed: () -> Unit,
        finish: (Shelf.Copy, Document) -> T,
        done: (T, Document) -> Unit,
    ) {
        try {
            val (result, document) = copy(uri, file, screen, finish)
            main.post {
                val wanted = !file.stopped
                adding -= file
                if (wanted) done(result, document) else document.close()
            }
        } catch (why: Exception) {
            // The other app may throw anything.
            val failure = Failure(name, reason(why))
            main.post {
                if (!file.stopped) {
                    failures += failure
                    failed()
                }
                adding -= file
            }
        }
        refresh()
    }

    private fun <T> copy(
        uri: Uri,
        file: Adding,
        screen: ScreenSize,
        finish: (Shelf.Copy, Document) -> T,
    ): Pair<T, Document> {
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
                    if (file.stopped) throw IOException("stopped")
                    return finish(copy, document) to document
                } catch (why: Exception) {
                    document.close()
                    throw why
                }
            }
        } finally {
            copy.giveUp()
        }
    }

    /** Asks Android to let the app read the file later too, for new versions. */
    private fun keepAccess(uri: Uri) = try {
        getApplication<Application>().contentResolver
            .takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
    } catch (_: SecurityException) {
        // Not every app for files gives that.
    }

    /** Gives back the access to files whose documents are gone. */
    private fun giveBackAccess() = synchronized(accesses) {
        val resolver = getApplication<Application>().contentResolver
        try {
            val links = shelf().entries().mapNotNull { shelf().original(it.id)?.link }.toSet()
            for (access in resolver.persistedUriPermissions.toList()) {
                if (access.uri.toString() in links) continue
                try {
                    resolver.releasePersistableUriPermission(access.uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                } catch (_: SecurityException) {
                    // Android took it back itself.
                }
            }
        } catch (_: IOException) {
            // The next time a document is removed.
        }
    }

    /** Looks whether the file of the document [id] has changed. */
    fun look(id: String) {
        newer = null
        looking = id
        // It is on its way already.
        if (adding.any { it.renews == id }) return
        background.execute {
            val changed = try {
                shelf().original(id)?.let { known -> changed(known.link.toUri()).takeIf { it > known.changed } }
            } catch (_: IOException) {
                null
            } ?: return@execute
            main.post { if (looking == id) newer = Newer(id, changed) }
        }
    }

    /** The reader doesn't want the version that was found. */
    fun passOver() {
        val (id, changed) = newer ?: return
        newer = null
        background.execute {
            try {
                shelf().passOver(id, changed)
            } catch (_: IOException) {
                // It is offered again.
            }
        }
    }

    /**
     * Puts the version that was found in the place of the old one. [ready]
     * gets it, already open, and whether it has the same contents.
     */
    fun renew(screen: ScreenSize, failed: () -> Unit, ready: (Document, Boolean) -> Unit) {
        val (id, changed) = newer ?: return
        newer = null
        val file = Adding(renews = id)
        file.name = entries?.find { it.id == id }?.title
        adding += file
        background.execute {
            try {
                val link = shelf().original(id)?.link ?: throw IOException()
                bring(link.toUri(), file, file.name, screen, failed, { copy, _ ->
                    copy.replace(id, changed).also { covers.remove(id) }
                }) { new, document -> ready(document, !new) }
            } catch (_: IOException) {
                // The document was removed meanwhile.
                main.post {
                    if (!file.stopped) failed()
                    adding -= file
                }
            }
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
    fun remove(entries: List<Entry>) {
        adding.filter { file -> entries.any { it.id == file.renews } }.forEach(::stop)
        background.execute {
            for (entry in entries) {
                try {
                    shelf().remove(entry.id)
                } catch (why: IOException) {
                    main.post { failures += Failure(entry.title, reason(why), removing = true) }
                }
            }
            giveBackAccess()
            refresh()
        }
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
        /** How many files are copied at once. */
        const val LANES = 8

        val WEBP = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Bitmap.CompressFormat.WEBP_LOSSY
        } else {
            @Suppress("DEPRECATION")
            Bitmap.CompressFormat.WEBP
        }
    }
}
