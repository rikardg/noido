package io.github.rikardg.noido

/** How the shown document is read. */
interface Reader {
    /** What is at the top of the screen. */
    val place: Place

    /** Whether the pages are turned, and not scrolled. */
    val turning: Boolean

    val zooms: Zooms

    /** Whether to show where a tap turns the page. */
    val hint: Boolean

    /** The reader has seen that, for good. */
    fun hintSeen()

    /** The reader has moved to [place], which is [progress] of the way. */
    fun moved(place: Place, progress: Float)

    fun zoomed(zooms: Zooms)

    /** The reader chose between turning and scrolling. */
    fun turnPages(turning: Boolean)

    /** Goes to the list, or stops waiting for a document. */
    fun leave()
}
