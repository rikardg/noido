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
}
