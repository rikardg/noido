package io.github.rikardg.noido

import java.io.File

/** A line of some words: its page, and where it is on that in points. */
data class WordLine(val page: Int, val area: Area)

/** Finds words in a file by itself, whatever the app makes of the file. */
internal object Words {
    init {
        // Loads the library, which is the same.
        check(Native.javaClass.classLoader != null)
    }

    @JvmStatic
    private external fun find(
        path: String,
        width: Double,
        height: Double,
        insetTop: Double,
        insetBottom: Double,
        words: String,
    ): FloatArray

    /** The lines of [words], which are to be in [file] once, as it is laid out for [screen]. */
    fun find(file: File, screen: ScreenSize, words: String): List<WordLine> =
        find(file.path, screen.width, screen.height, screen.insetTop, screen.insetBottom, words)
            .toList().chunked(5) { (page, x, y, width, height) -> WordLine(page.toInt(), Area(x, y, width, height)) }
}
