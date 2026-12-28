package io.github.rikardg.noido

/** A heading that isn't folded away. */
data class Row(
    /** Its place in the outline. */
    val index: Int,
    val heading: Heading,
    /** Whether there are others in it. */
    val folds: Boolean,
    val open: Boolean,
)

/** The outline of a document, each heading before those in it. */
class Outline(private val headings: List<Heading>) {
    private fun folds(index: Int) =
        index < headings.lastIndex && headings[index + 1].depth > headings[index].depth

    /** Those the document has open, and those that [current] is in. */
    fun unfolded(current: Int?): Set<Int> {
        val open = headings.indices.filter { headings[it].open && folds(it) }.toMutableSet()
        var depth = current?.let { headings[it].depth } ?: return open
        for (index in current downTo 0) {
            if (headings[index].depth >= depth) continue
            depth = headings[index].depth
            open += index
        }
        return open
    }

    /** What is shown when the headings in [open] are. */
    fun rows(open: Set<Int>): List<Row> = buildList {
        // How deep a heading may be: no deeper than one that is folded.
        var most = Int.MAX_VALUE
        for ((index, heading) in headings.withIndex()) {
            if (heading.depth > most) continue
            val folds = folds(index)
            add(Row(index, heading, folds, folds && index in open))
            most = if (folds && index !in open) heading.depth else Int.MAX_VALUE
        }
    }

    /** Those that go to a place, in the order of the pages. */
    private val places = headings.withIndex()
        .mapNotNull { (index, heading) -> (heading.goes as? Goes.To)?.let { it.place to index } }
        .sortedWith(compareBy({ (place) -> place.page }, { (place) -> place.y }))

    /**
     * The heading the reader is in, with [at] at the top of the screen: the
     * first one on that page within [reach] below, as after going to it, else
     * the last one before. Of two at one place it is the later.
     */
    fun current(at: Place, reach: Float): Int? {
        val next = places.find { (place) -> place.page == at.page && place.y in at.y..at.y + reach }?.first
        val place = next ?: at
        return places.lastOrNull { (it) -> it.page < place.page || it.page == place.page && it.y <= place.y }?.second
    }
}
