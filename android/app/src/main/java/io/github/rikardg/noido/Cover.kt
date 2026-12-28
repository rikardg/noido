package io.github.rikardg.noido

import android.graphics.Bitmap
import android.graphics.Color
import kotlin.math.min
import kotlin.math.roundToInt

/** In pixels. The list shows it at 48 dp, sharp on most screens. */
const val COVER_WIDTH = 192

/** The most the list has room for. */
private const val COVER_HEIGHT = 3 * COVER_WIDTH / 2

/**
 * The top of the first page. The margin above the cover picture of a book is
 * left out, but not that above text.
 */
fun coverOf(document: Document): Bitmap {
    val size = document.pages[0]
    val scale = COVER_WIDTH / size.width
    // A comic strip can be very long, and a margin is less than this.
    val height = (size.height * scale).roundToInt().coerceIn(1, 2 * COVER_HEIGHT)
    val page = document.drawPart(0, scale, 0, 0, COVER_WIDTH, height)
    val pixels = IntArray(page.width * page.height)
    page.getPixels(pixels, 0, page.width, 0, 0, page.width, page.height)
    val rows = pictureRows(pixels, page.width) ?: (0 until page.height)
    return Bitmap.createBitmap(page, 0, rows.first, page.width, min(rows.count(), COVER_HEIGHT))
}

/**
 * The rows of a picture as wide as the page, if the page starts with one.
 * [pixels] has [width] in each row, on white paper.
 */
fun pictureRows(pixels: IntArray, width: Int): IntRange? {
    val ink = IntArray(pixels.size / width) { row ->
        (row * width until (row + 1) * width).count { !isWhite(pixels[it]) }
    }
    val first = ink.indexOfFirst { it > 0 }
    if (first < 0) return null
    // Higher than a line. The first row may be half paper.
    val next = first + 1..first + maxOf(2, width / 8)
    if (next.last >= ink.size || next.any { ink[it] < width * 9 / 10 }) return null
    return first..ink.indexOfLast { it > 0 }
}

/** Or nearly so: the edge of a picture is blurred. */
private fun isWhite(pixel: Int) = minOf(Color.red(pixel), Color.green(pixel), Color.blue(pixel)) > 245
