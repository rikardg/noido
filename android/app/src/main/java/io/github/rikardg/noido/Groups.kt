package io.github.rikardg.noido

/** Where a page without a partner is on the screen. */
enum class Half { None, Left, Right }

/** Which pages are on the screen together when pages are turned. */
class Groups private constructor(
    /** The first page of each group, and the number of pages. */
    private val starts: IntArray,
    private val halves: List<Half>?,
) {
    val size get() = starts.size - 1

    operator fun get(group: Int) = starts[group]..<starts[group + 1]

    /** The group that [page] is in. */
    fun of(page: Int): Int = starts.binarySearch(page).let { if (it >= 0) it else -it - 2 }

    /** The half that a page has when the other one is empty. */
    fun half(group: Int) = halves?.get(group) ?: Half.None

    /** Whether the reader sees pages two by two. */
    val paired get() = halves != null

    companion object {
        fun single(count: Int) = Groups(IntArray(count + 1) { it }, null)

        /**
         * Pages two by two, after the first if that is alone as a cover. One
         * that is wider than tall has the screen to itself, and the pairs
         * start afresh after it.
         */
        fun pairs(pages: List<PageSize>, firstAlone: Boolean): Groups {
            val starts = mutableListOf(0)
            val halves = mutableListOf<Half>()
            fun wide(page: Int) = pages[page].width > pages[page].height
            while (starts.last() < pages.size) {
                val page = starts.last()
                val cover = page == 0 && firstAlone
                val partner = !wide(page) && !cover && page < pages.lastIndex && !wide(page + 1)
                starts += if (partner) page + 2 else page + 1
                halves += when {
                    partner || wide(page) -> Half.None
                    cover -> Half.Right
                    else -> Half.Left
                }
            }
            return Groups(starts.toIntArray(), halves)
        }
    }
}
