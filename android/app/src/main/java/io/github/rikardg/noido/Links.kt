package io.github.rikardg.noido

import kotlin.math.hypot

/** A link, and how far it is from a point. */
class Near(val link: Link, val distance: Float)

/**
 * The link nearest to ([x], [y]), if it is within [reach]: a line of text is
 * lower than a fingertip. Where two overlap, the later one is on top.
 */
fun List<Link>.nearest(x: Float, y: Float, reach: Float): Near? =
    asReversed().map { Near(it, it.areas.minOf { area -> area.distance(x, y) }) }
        .minByOrNull { it.distance }
        ?.takeIf { it.distance <= reach }

private fun Area.distance(x: Float, y: Float) =
    hypot(maxOf(left - x, 0f, x - left - width), maxOf(top - y, 0f, y - top - height))
