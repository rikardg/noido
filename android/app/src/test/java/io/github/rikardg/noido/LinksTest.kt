package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LinksTest {
    private fun link(name: String, vararg areas: Area) = Link(areas.toList(), Goes.Web("https:$name"))

    private val first = link("first", Area(10f, 10f, 50f, 10f))
    private val second = link("second", Area(10f, 26f, 50f, 10f), Area(0f, 40f, 20f, 10f))
    private val links = listOf(first, second)

    @Test
    fun aPointInAnAreaIsOnItsLink() {
        assertEquals(first, links.nearest(30f, 15f, 0f)?.link)
        assertEquals(second, links.nearest(30f, 30f, 0f)?.link)
        assertEquals("its second line", second, links.nearest(5f, 45f, 0f)?.link)
    }

    @Test
    fun aPointBesideALinkIsOnTheNearest() {
        assertEquals(first, links.nearest(30f, 22f, 4f)?.link)
        assertEquals(second, links.nearest(30f, 24f, 4f)?.link)
        assertEquals(first, links.nearest(6f, 15f, 4f)?.link)
    }

    @Test
    fun aPointFurtherAwayIsOnNone() {
        assertNull(links.nearest(5f, 15f, 4f))
        assertNull("across the corner", links.nearest(63f, 7f, 4f))
        assertNull(emptyList<Link>().nearest(5f, 5f, 4f))
    }

    @Test
    fun theLaterOfTwoIsOnTop() {
        val over = link("over", Area(0f, 0f, 100f, 100f))
        assertEquals(over, (links + over).nearest(30f, 15f, 4f)?.link)
        assertEquals(first, (listOf(over) + links).nearest(30f, 15f, 4f)?.link)
    }
}
