package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OutlineTest {
    private fun heading(depth: Int, title: String, page: Int?, y: Float = 0f, open: Boolean = false) =
        Heading(depth, title, open, page?.let { Goes.To(Place(it, y)) })

    private val outline = Outline(
        listOf(
            heading(0, "One", 0, open = true),
            heading(1, "One A", 1),
            heading(2, "Deep", 2),
            heading(1, "One B", 2, 300f),
            heading(0, "Two", 5),
            heading(1, "Two A", 5),
            heading(0, "Part", null),
            heading(0, "Web", null).copy(goes = Goes.Web("https://example.org/")),
        ),
    )

    private fun titles(open: Set<Int>) = outline.rows(open).map { it.heading.title }

    @Test
    fun itOpensAsTheDocumentHasIt() {
        val open = outline.unfolded(null)
        assertEquals(listOf("One", "One A", "One B", "Two", "Part", "Web"), titles(open))
        val rows = outline.rows(open)
        assertEquals(listOf(true, true, false, true, false, false), rows.map { it.folds })
        assertEquals(listOf(true, false, false, false, false, false), rows.map { it.open })
        assertEquals(listOf(0, 1, 3, 4, 6, 7), rows.map { it.index })
    }

    @Test
    fun whatTheReaderIsInIsUnfolded() {
        assertEquals(listOf("One", "One A", "Deep", "One B", "Two", "Part", "Web"), titles(outline.unfolded(2)))
        // Only what it is in, not the heading itself.
        assertEquals(titles(outline.unfolded(null)), titles(outline.unfolded(4)))
        assertEquals("Two A", titles(outline.unfolded(5))[4])
    }

    @Test
    fun aFoldedHeadingHidesAllThatIsInIt() {
        assertEquals(listOf("One", "Two", "Part", "Web"), titles(emptySet()))
        // One that is open in a folded one stays hidden.
        assertEquals(listOf("One", "Two", "Part", "Web"), titles(setOf(1)))
    }

    @Test
    fun theReaderIsInTheLastHeadingBeforeThem() {
        assertEquals(0, at(Place(0, 0f)))
        assertEquals(1, at(Place(1, 700f)))
        assertEquals(2, at(Place(2, 299f)))
        assertEquals(3, at(Place(2, 300f)))
        assertEquals(3, at(Place(4, 0f)))
        assertEquals("the later of two at one place", 5, at(Place(9, 0f)))
    }

    @Test
    fun beforeTheFirstHeadingTheReaderIsInNone() {
        assertNull(Outline(listOf(heading(0, "Late", 3))).current(reach = 0f, at = Place(2, 0f)))
        assertNull(Outline(emptyList()).current(reach = 0f, at = Place(2, 0f)))
    }

    @Test
    fun headingsNeedNotBeInTheOrderOfThePages() {
        val mixed = Outline(listOf(heading(0, "Index", 9), heading(0, "Start", 0), heading(0, "Middle", 4)))
        assertEquals(1, mixed.current(reach = 0f, at = Place(3, 0f)))
        assertEquals(2, mixed.current(reach = 0f, at = Place(5, 0f)))
        assertEquals(0, mixed.current(reach = 0f, at = Place(9, 0f)))
    }

    private fun at(place: Place) = outline.current(place, 0f)

    @Test
    fun aHeadingJustBelowIsTheOneTheReaderIsIn() {
        val near = Outline(listOf(heading(0, "A", 1, 100f), heading(0, "B", 1, 250f), heading(0, "C", 1, 250f)))
        assertEquals("the first of two in reach", 0, near.current(Place(1, 90f), 200f))
        assertEquals(0, near.current(Place(1, 100f), 200f))
        assertEquals("the later of two at one place", 2, near.current(Place(1, 101f), 200f))
        assertEquals("out of reach", 0, near.current(Place(1, 101f), 100f))
        assertNull("not on this page", near.current(Place(0, 700f), 200f))
    }
}
