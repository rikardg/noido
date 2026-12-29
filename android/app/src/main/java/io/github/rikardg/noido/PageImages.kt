package io.github.rikardg.noido

import kotlin.math.roundToInt
import kotlin.math.sqrt

/** An image to draw: a page, small or in full. */
data class Draw(val page: Int, val small: Boolean, internal val round: Int)

/**
 * The images of the pages, and which to draw next. For one thread.
 *
 * No more than two are drawn at once: the document answers in order, so a
 * long queue would keep the page on the screen waiting for pages that were
 * flung past.
 *
 * @param limit the bytes that all images may have together. Only the pages
 *   on the screen may go over it.
 */
class PageImages<I>(
    private val count: Int,
    private val limit: Long,
    /** How many pages are turned together: 1 or 2. */
    private val together: Int = 1,
    private val bytes: (I) -> Long,
) {
    private val full = HashMap<Int, I>()
    private val small = HashMap<Int, I>()
    private val busy = HashSet<Draw>()

    /**
     * Those that gave no image, or that there was no room for. They are
     * tried again when other pages are visible.
     */
    private val skipped = HashSet<Draw>()
    private var visible = 0..0
    private var back = false
    private var round = 0

    /** Says which pages are on the screen now. */
    fun look(at: IntRange) {
        if (at == visible) return
        back = at.first < visible.first || (at.first == visible.first && at.last < visible.last)
        visible = at
        skipped.clear()
    }

    /** What to draw now, if anything. [done] has to follow. */
    fun next(): Draw? {
        if (busy.size >= AT_ONCE) return null
        val ahead = listOf(visible.last + 1, visible.last + 2)
        val behind = listOf(visible.first - 1, visible.first - 2)
        val near = (if (back) behind + ahead.take(together) else ahead + behind.take(together))
            .filter { it in 0 until count }
        for (pages in listOf(visible.toList(), near)) {
            for (isSmall in listOf(true, false)) {
                for (page in pages) {
                    val draw = Draw(page, isSmall, round)
                    val there = page in full || (isSmall && page in small)
                    if (there || draw in busy || draw in skipped) continue
                    busy += draw
                    return draw
                }
            }
        }
        return null
    }

    /** Takes a finished image, or null if the page can't be drawn. */
    fun done(draw: Draw, image: I?) {
        if (!busy.remove(draw)) return
        if (image == null) {
            skipped += draw
            return
        }
        (if (draw.small) small else full)[draw.page] = image
        while (full.values.sumOf(bytes) + small.values.sumOf(bytes) > limit) {
            val farthest = (full.keys + small.keys)
                .filter { it !in visible }
                .maxByOrNull { maxOf(visible.first - it, it - visible.last) } ?: break
            if (full.remove(farthest) != null) skipped += Draw(farthest, false, round)
            if (small.remove(farthest) != null) skipped += Draw(farthest, true, round)
        }
    }

    fun full(page: Int): I? = full[page]

    fun small(page: Int): I? = small[page]

    /** Drops all images, as for another width. Those being drawn don't count. */
    fun forget() {
        round++
        full.clear()
        small.clear()
        busy.clear()
        skipped.clear()
    }

    private companion object {
        /** As many as the document draws at once. */
        const val AT_ONCE = 2
    }
}

/**
 * The size to draw an image in, for a page of [width] × [height] pixels.
 * It is less for a very long or large page, as Android can't show images
 * of any size.
 */
fun imageSize(width: Float, height: Float, small: Boolean): Pair<Int, Int> {
    val wanted = if (small) 0.2f else 1f
    val scale = minOf(wanted, MOST_SIDE / maxOf(width, height), sqrt(MOST_PIXELS / width / height))
    return maxOf(1, (width * scale).roundToInt()) to maxOf(1, (height * scale).roundToInt())
}

private const val MOST_SIDE = 8000f

/** 60 MB. */
private const val MOST_PIXELS = 15e6f
