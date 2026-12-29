package io.github.rikardg.noido

/** How the shown document is read. */
interface Reader {
    /** What is at the top of the screen. */
    val place: Place

    /** The page that has the largest part of the screen. */
    val read: Int

    /** Whether the pages are turned, one or two at a time, or scrolled. */
    val ways: Ways

    val zooms: Zooms

    /** Whether to show where a tap turns the page, once taps do. */
    val hint: Boolean

    /** The reader has seen that, for good. */
    fun hintSeen()

    /** The reader has moved to [place], which is [progress] of the way, and sees most of the page [read]. */
    fun moved(place: Place, progress: Float, read: Int = place.page)

    fun zoomed(zooms: Zooms)

    /** The reader chose another of the ways, or what is beside the first page. */
    fun choose(ways: Ways)

    /** Goes to the list, or stops waiting for a document. */
    fun leave()
}
