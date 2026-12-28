package io.github.rikardg.noido

/** What a tap on the page does. */
enum class Tap { Previous, Next, Menu }

/** The least height of the strip for the menu below the cutout, in dp. */
private const val STRIP_DP = 48

/** The part of the width at each side that turns the page. */
const val SIDE = 0.25f

/** The height of the strip for the menu, below a [cutout] of that height. */
fun stripOf(height: Int, cutout: Int, density: Float) = maxOf(height / 10f, cutout + STRIP_DP * density)

/**
 * What a tap at ([x], [y]) does on a screen of [width] × [height] pixels:
 * a quarter at each side turns the page, below a [strip] at the top. When
 * the pages are scrolled, every tap is for the menu.
 */
fun tapAt(x: Float, y: Float, width: Int, height: Int, strip: Float, turning: Boolean): Tap = when {
    !turning || y < strip -> Tap.Menu
    x < width * SIDE -> Tap.Previous
    x >= width * (1 - SIDE) -> Tap.Next
    else -> Tap.Menu
}
