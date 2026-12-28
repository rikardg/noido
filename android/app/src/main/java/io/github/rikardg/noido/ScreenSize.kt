package io.github.rikardg.noido

/** A screen held upright, in mm, and what the camera cutout takes of it. */
data class ScreenSize(
    val width: Double,
    val height: Double,
    val insetTop: Double = 0.0,
    val insetBottom: Double = 0.0,
)

/** The camera cutout on each side of the screen, in pixels. */
data class Cutout(val left: Int = 0, val top: Int = 0, val right: Int = 0, val bottom: Int = 0)

/**
 * The size of a screen of [width] × [height] pixels as it is held now.
 * Some devices give a wrong measured density; then the nominal one counts,
 * which is a rounded one.
 */
fun screenSize(
    width: Int,
    height: Int,
    measuredDpi: Float,
    nominalDpi: Int,
    cutout: Cutout,
): ScreenSize {
    val dpi = if (measuredDpi / nominalDpi in 0.7f..1.4f) measuredDpi.toDouble() else nominalDpi.toDouble()
    fun mm(pixels: Int) = pixels / dpi * 25.4
    // On its side, the top of the device is on the left or the right.
    val (top, bottom) = when {
        width <= height -> cutout.top to cutout.bottom
        else -> maxOf(cutout.left, cutout.right) to 0
    }
    return ScreenSize(mm(minOf(width, height)), mm(maxOf(width, height)), mm(top), mm(bottom))
}
