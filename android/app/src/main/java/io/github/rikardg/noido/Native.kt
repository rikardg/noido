package io.github.rikardg.noido

import java.nio.ByteBuffer

/**
 * The Rust side: `crates/frontends/android/src/bridge.rs`. A document is a
 * number here; [Document] is what the rest of the app uses. What goes wrong
 * is an [java.io.IOException].
 */
internal object Native {
    init {
        System.loadLibrary("noido_android")
    }

    /** The screen is upright and in mm; the insets are for the camera cutout. */
    @JvmStatic
    external fun open(
        path: String,
        width: Double,
        height: Double,
        insetTop: Double,
        insetBottom: Double,
    ): Long

    @JvmStatic
    external fun close(handle: Long)

    /** The width and height of each page in turn, in points. */
    @JvmStatic
    external fun pageSizes(handle: Long): FloatArray

    /**
     * Draws a page into [to], a direct buffer. Gives the size of the image:
     * the width in the upper half, the height in the lower.
     */
    @JvmStatic
    external fun drawPage(handle: Long, page: Int, width: Int, height: Int, to: ByteBuffer): Long

    /** Draws a part of a page, as [drawPage]. [scale] is in pixels per point. */
    @JvmStatic
    external fun drawPart(
        handle: Long,
        page: Int,
        scale: Float,
        x: Int,
        y: Int,
        width: Int,
        height: Int,
        to: ByteBuffer,
    ): Long

    @JvmStatic
    external fun releaseMemory(handle: Long)

    /**
     * The depth, whether it is unfolded, the title, and where it goes, for
     * each heading in turn. The last is empty if it goes nowhere.
     */
    @JvmStatic
    external fun outline(handle: Long): Array<String>

    /**
     * Where each link of a page is and where it goes, in turn. An area is its
     * left, top, width and height, in points; a link has one for each line.
     */
    @JvmStatic
    external fun links(handle: Long, page: Int): Array<String>

    /** The title in the document, or null. Slow for a long PDF. */
    @JvmStatic
    external fun title(handle: Long): String?

    /** A number for the shelf in the folder [path], which is never closed. */
    @JvmStatic
    external fun openShelf(path: String): Long

    /** The folder for a new copy. Times are in milliseconds since 1970. */
    @JvmStatic
    external fun beginCopy(shelf: Long, now: Long): String

    /** Gives the id of the document. [changed] is 0 if it isn't known. */
    @JvmStatic
    external fun finishCopy(
        shelf: Long,
        begun: String,
        title: String?,
        name: String?,
        link: String?,
        fromOtherApp: Boolean,
        changed: Long,
        now: Long,
    ): String

    @JvmStatic
    external fun giveUpCopy(shelf: Long, begun: String)

    /**
     * The id, title, size, time of last reading, progress and whether another
     * app sent it, of each document in turn. The progress is empty before a
     * place was saved.
     */
    @JvmStatic
    external fun entries(shelf: Long): Array<String>

    @JvmStatic
    external fun folder(shelf: Long, id: String): String

    @JvmStatic
    external fun readNow(shelf: Long, id: String, now: Long)

    @JvmStatic
    external fun remove(shelf: Long, id: String)

    /** A place in the document [handle] as text to save. */
    @JvmStatic
    external fun placeAt(handle: Long, page: Int, y: Float): String

    /** The page of a saved place and the height on it, or null if it is none. */
    @JvmStatic
    external fun findPlace(handle: Long, saved: String): FloatArray?

    @JvmStatic
    external fun setPlace(shelf: Long, id: String, place: String, progress: Float)

    /** The place that was saved last, or null. */
    @JvmStatic
    external fun place(shelf: Long, id: String): String?

    @JvmStatic
    external fun isTurned(handle: Long): Boolean

    @JvmStatic
    external fun setTurning(shelf: Long, id: String, turning: Boolean)

    @JvmStatic
    external fun setZooms(shelf: Long, id: String, upright: Float, onItsSide: Float, twoPages: Float)

    /** The zooms that were saved last, upright, on its side and for two pages, or null. */
    @JvmStatic
    external fun zooms(shelf: Long, id: String): FloatArray?

    @JvmStatic
    external fun setOnItsSide(shelf: Long, id: String, way: String)

    /** What the reader chose for a screen on its side, or null. */
    @JvmStatic
    external fun onItsSide(shelf: Long, id: String): String?

    @JvmStatic
    external fun setFirstAlone(shelf: Long, id: String, alone: Boolean)

    /** 1 if the first page has no other beside it, 0 if it has, and -1 before the reader chose. */
    @JvmStatic
    external fun firstAlone(shelf: Long, id: String): Int

    /** 1 for turning pages, 0 for scrolling, and -1 before the reader chose. */
    @JvmStatic
    external fun turning(shelf: Long, id: String): Int

    /** Moves a document from another app to the others. */
    @JvmStatic
    external fun keep(shelf: Long, id: String)

    /** The link to the file and the date of its last known version, or null. */
    @JvmStatic
    external fun original(shelf: Long, id: String): Array<String>?

    @JvmStatic
    external fun passOver(shelf: Long, id: String, changed: Long)

    /** Whether the contents of [begun] are others than those of the document. */
    @JvmStatic
    external fun replace(shelf: Long, id: String, begun: String, changed: Long): Boolean
}
