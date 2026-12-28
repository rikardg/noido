package io.github.rikardg.noido

import java.io.File

/**
 * A document in the list. [lastRead] is in milliseconds since 1970, and
 * [progress] from 0 to 1, or null if the reader hasn't moved in it yet.
 */
data class Entry(
    val id: String,
    val title: String,
    val bytes: Long,
    val lastRead: Long,
    val progress: Float? = null,
)

/**
 * Where a document came from. [changed] is when the file was, in milliseconds
 * since 1970, or 0 if it isn't known.
 */
data class Origin(
    val name: String?,
    val link: String? = null,
    val fromOtherApp: Boolean = false,
    val changed: Long = 0,
)

/**
 * The documents that are kept in the app, in [dir]. For any thread, but none
 * of it for the main one. What goes wrong is an [java.io.IOException] with a
 * message for the reader. There may be only one for a folder.
 */
class Shelf(dir: File, private val now: () -> Long = System::currentTimeMillis) {
    private val handle = Native.openShelf(dir.path)

    /** A document that is being added, and isn't in the list yet. */
    inner class Copy internal constructor(private val folder: File) {
        /** To be written before [finish]. */
        val file = File(folder, DOCUMENT)

        /** The small image for the list. It may be left out. */
        val cover = File(folder, COVER)

        /**
         * Puts it in the list and gives its id. If the same contents are
         * there already, it is the id of that document.
         */
        fun finish(title: String?, origin: Origin): String = Native.finishCopy(
            handle, folder.path, title, origin.name, origin.link, origin.fromOtherApp,
            origin.changed, now(),
        )

        /** Does nothing once it is in the list. */
        fun giveUp() = Native.giveUpCopy(handle, folder.path)
    }

    fun begin() = Copy(File(Native.beginCopy(handle, now())))

    /** The last read first. */
    fun entries(): List<Entry> = Native.entries(handle).toList().chunked(5) { (id, title, bytes, read, progress) ->
        Entry(id, title, bytes.toLong(), read.toLong(), progress.toFloatOrNull())
    }

    fun file(id: String) = File(Native.folder(handle, id), DOCUMENT)

    fun cover(id: String) = File(Native.folder(handle, id), COVER)

    fun readNow(id: String) = Native.readNow(handle, id, now())

    /** [place] is from [Document.save]. */
    fun setPlace(id: String, place: String, progress: Float) = Native.setPlace(handle, id, place, progress)

    /** Null before the first is saved, or if the document is gone. */
    fun place(id: String): String? = Native.place(handle, id)

    /** Saves whether the reader turns the pages or scrolls. */
    fun setTurning(id: String, turning: Boolean) = Native.setTurning(handle, id, turning)

    /** Null before the reader chose, or if the document is gone. */
    fun turning(id: String): Boolean? = Native.turning(handle, id).takeIf { it >= 0 }?.let { it == 1 }

    fun remove(id: String) = Native.remove(handle, id)

    private companion object {
        const val DOCUMENT = "document"
        const val COVER = "cover.webp"
    }
}
