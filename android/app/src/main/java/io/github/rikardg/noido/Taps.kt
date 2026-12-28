package io.github.rikardg.noido

/** What a tap on the page does. */
enum class Tap { Previous, Next, Menu }

/**
 * What a tap at ([x], [y]) does on a screen of [width] × [height] pixels:
 * a quarter at each side turns the page, below a [strip] at the top. When
 * the pages are scrolled, every tap is for the menu.
 */
fun tapAt(x: Float, y: Float, width: Int, height: Int, strip: Float, turning: Boolean): Tap = when {
    !turning || y < strip -> Tap.Menu
    x < width / 4f -> Tap.Previous
    x >= width * 3 / 4f -> Tap.Next
    else -> Tap.Menu
}
