package io.github.rikardg.noido

import android.graphics.Bitmap
import java.io.Closeable
import java.io.File
import java.nio.ByteBuffer

/** In points. */
data class PageSize(val width: Float, val height: Float)

/**
 * An open document, for any thread. Two pages are drawn at once; more
 * callers wait. What goes wrong is an [java.io.IOException] with a message
 * for the reader.
 */
class Document private constructor(private val handle: Long, val pages: List<PageSize>) :
    Closeable {
    /**
     * All of a page, on [width] × [height] pixels. A page that is an image
     * may give a smaller one.
     */
    fun drawPage(page: Int, width: Int, height: Int): Bitmap =
        draw(width, height) { Native.drawPage(handle, page, width, height, it) }

    /** The part of a page at ([x], [y]) in pixels, at [scale] pixels per point. */
    fun drawPart(page: Int, scale: Float, x: Int, y: Int, width: Int, height: Int): Bitmap =
        draw(width, height) { Native.drawPart(handle, page, scale, x, y, width, height, it) }

    private fun draw(width: Int, height: Int, native: (ByteBuffer) -> Long): Bitmap {
        val room = 4L * width * height
        require(width > 0 && height > 0 && room <= MOST_BYTES) { "$width × $height pixels" }
        val buffer = takeBuffer(room.toInt())
        try {
            val size = native(buffer)
            val bitmap = Bitmap.createBitmap((size shr 32).toInt(), size.toInt(), Bitmap.Config.ARGB_8888)
            buffer.rewind()
            bitmap.copyPixelsFromBuffer(buffer)
            return bitmap
        } finally {
            giveBack(buffer)
        }
    }

    /** The title the document gives itself. Slow for a long PDF. */
    fun title(): String? = Native.title(handle)

    /** Whether the reader turns the pages, until they choose. */
    fun isTurned(): Boolean = Native.isTurned(handle)

    /** A place as text to save. */
    fun save(place: Place): String = Native.placeAt(handle, place.page, place.y)

    /**
     * A place from [save], also from before the text was laid out anew. Null
     * if [saved] is no place.
     */
    fun find(saved: String): Place? = Native.findPlace(handle, saved)?.let { (page, y) -> Place(page.toInt(), y) }

    /** Lets go of what can be made again quickly. */
    fun releaseMemory() {
        synchronized(buffers) { buffers.clear() }
        Native.releaseMemory(handle)
    }

    /** Doesn't wait. Whoever waits for a page gets an exception. */
    override fun close() = Native.close(handle)

    companion object {
        /** Far more than a screen has. */
        private const val MOST_BYTES = 256L shl 20
        private const val MOST_KEPT = 40 shl 20

        /**
         * Buffers that no thread draws into now. Making one for each page
         * would keep the garbage collector busy.
         */
        private val buffers = ArrayList<ByteBuffer>()

        internal fun keptBytes() = synchronized(buffers) { buffers.sumOf { it.capacity() } }

        /** Only the caller has it, until it is given back. */
        private fun takeBuffer(room: Int): ByteBuffer = synchronized(buffers) {
            val fitting = buffers.indexOfFirst { it.capacity() >= room }
            if (fitting >= 0) return buffers.removeAt(fitting)
            // Lets go of one that is too small before a larger one is made.
            buffers.removeFirstOrNull()
            null
        } ?: ByteBuffer.allocateDirect(room)

        private fun giveBack(buffer: ByteBuffer) {
            // A very large one was for a page out of the ordinary.
            if (buffer.capacity() > MOST_KEPT) return
            synchronized(buffers) { if (buffers.size < 2) buffers += buffer }
        }

        /**
         * Opens the app's own copy of a file, which is never written to.
         * Text is laid out for [screen], which can take seconds.
         */
        fun open(file: File, screen: ScreenSize): Document {
            val handle = with(screen) {
                Native.open(file.path, width, height, insetTop, insetBottom)
            }
            val sides = Native.pageSizes(handle)
            return Document(handle, List(sides.size / 2) { PageSize(sides[2 * it], sides[2 * it + 1]) })
        }
    }
}
