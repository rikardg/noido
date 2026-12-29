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
    /** Whether another app sent it, and the reader hasn't kept it since. */
    val fromOtherApp: Boolean = false,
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

/** The file a document was copied from, and the date of its last known version. */
data class Original(val link: String, val changed: Long)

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

        /**
         * Puts it in the place of the document [id], as the file is since
         * [changed]. Gives whether the contents are others.
         */
        fun replace(id: String, changed: Long): Boolean = Native.replace(handle, id, folder.path, changed)

        /** Does nothing once it is in the list. */
        fun giveUp() = Native.giveUpCopy(handle, folder.path)
    }

    fun begin() = Copy(File(Native.beginCopy(handle, now())))

    /** The last read first. */
    fun entries(): List<Entry> = Native.entries(handle).toList().chunked(6) { row ->
        val (id, title, bytes, read, progress) = row
        Entry(id, title, bytes.toLong(), read.toLong(), progress.toFloatOrNull(), row[5].toBoolean())
    }

    fun file(id: String) = File(Native.folder(handle, id), DOCUMENT)

    fun cover(id: String) = File(Native.folder(handle, id), COVER)

    /** Moves a document from another app to the others. */
    fun keep(id: String) = Native.keep(handle, id)

    /** Null if the file or its date isn't known, or if the document is gone. */
    fun original(id: String): Original? =
        Native.original(handle, id)?.let { (link, changed) -> Original(link, changed.toLong()) }

    /** The reader doesn't want the version of the file from [changed]. */
    fun passOver(id: String, changed: Long) = Native.passOver(handle, id, changed)

    fun readNow(id: String) = Native.readNow(handle, id, now())

    /** [place] is from [Document.save]. */
    fun setPlace(id: String, place: String, progress: Float) = Native.setPlace(handle, id, place, progress)

    /** Null before the first is saved, or if the document is gone. */
    fun place(id: String): String? = Native.place(handle, id)

    /** Saves whether the reader turns the pages or scrolls. */
    fun setTurning(id: String, turning: Boolean) = Native.setTurning(handle, id, turning)

    /** Null before the reader chose, or if the document is gone. */
    fun turning(id: String): Boolean? = Native.turning(handle, id).takeIf { it >= 0 }?.let { it == 1 }

    /** Saves how the document is read on a screen on its side. */
    fun setOnItsSide(id: String, way: Way) = Native.setOnItsSide(handle, id, way.saved)

    /** Null before the reader chose, or if the document is gone. */
    fun onItsSide(id: String): Way? = Native.onItsSide(handle, id)?.let { saved -> Way.entries.find { it.saved == saved } }

    /** Saves whether the first page has no other beside it. */
    fun setFirstAlone(id: String, alone: Boolean) = Native.setFirstAlone(handle, id, alone)

    /** Null before the reader chose, or if the document is gone. */
    fun firstAlone(id: String): Boolean? = Native.firstAlone(handle, id).takeIf { it >= 0 }?.let { it == 1 }

    fun setZooms(id: String, zooms: Zooms) =
        Native.setZooms(handle, id, zooms.upright, zooms.onItsSide, zooms.twoPages)

    /** Null before the reader zoomed, or if the document is gone. */
    fun zooms(id: String): Zooms? = Native.zooms(handle, id)?.let { (upright, onItsSide, twoPages) ->
        Zooms(upright, onItsSide, twoPages)
    }

    fun remove(id: String) = Native.remove(handle, id)

    private companion object {
        const val DOCUMENT = "document"
        const val COVER = "cover.webp"
    }
}
