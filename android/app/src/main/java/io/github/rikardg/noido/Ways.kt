package io.github.rikardg.noido

/** How a document is read. [saved] is the word for it on the shelf. */
enum class Way(val saved: String) {
    Turn("turn"),

    /** Turns pages too, two at a time. Only on a screen on its side. */
    TwoPages("two-pages"),
    Scroll("scroll"),
}

/** How a document is read with the screen upright, and with it on its side. */
data class Ways(
    val upright: Way = Way.Scroll,
    /** Null until the reader chooses. */
    val onItsSide: Way? = null,
    /** Whether the first page has no other beside it, as a cover. */
    val firstAlone: Boolean = true,
) {
    /** A phone is too small for two pages, unless the reader wants them. */
    fun on(itsSide: Boolean, tablet: Boolean): Way = when {
        !itsSide -> upright
        else -> onItsSide ?: if (tablet) Way.TwoPages else upright
    }

    fun with(way: Way, itsSide: Boolean) = if (itsSide) copy(onItsSide = way) else copy(upright = way)

    companion object {
        /** The least width of a tablet that is held upright, in dp. */
        const val TABLET_DP = 600
    }
}
