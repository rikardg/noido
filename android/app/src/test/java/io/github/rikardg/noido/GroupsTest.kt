package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test

class GroupsTest {
    private val tall = PageSize(100f, 200f)
    private val wide = PageSize(200f, 100f)

    /** The pages of each group, with where one without a partner is. */
    private fun pairs(vararg pages: PageSize, firstAlone: Boolean = true) =
        Groups.pairs(pages.toList(), firstAlone).run {
            for (group in 0 until size) for (page in get(group)) assertEquals(group, of(page))
            (0 until size).map { get(it) to half(it) }
        }

    private fun tall(count: Int) = Array(count) { tall }

    @Test
    fun aSinglePageIsAGroupOfOne() {
        val groups = Groups.single(3)
        assertEquals(3, groups.size)
        assertEquals(1..1, groups[1])
        assertEquals(2, groups.of(2))
        assertEquals(Half.None, groups.half(0))
    }

    @Test
    fun theFirstPageIsAloneOnTheRightAsACover() {
        assertEquals(
            listOf(0..0 to Half.Right, 1..2 to Half.None, 3..4 to Half.None),
            pairs(*tall(5)),
        )
        assertEquals(
            listOf(0..0 to Half.Right, 1..2 to Half.None, 3..3 to Half.Left),
            pairs(*tall(4)),
        )
        assertEquals(listOf(0..0 to Half.Right), pairs(tall))
    }

    @Test
    fun pairsCanStartWithTheFirstPage() {
        assertEquals(
            listOf(0..1 to Half.None, 2..3 to Half.None, 4..4 to Half.Left),
            pairs(*tall(5), firstAlone = false),
        )
        assertEquals(listOf(0..0 to Half.Left), pairs(tall, firstAlone = false))
    }

    @Test
    fun aWidePageHasTheScreenToItselfAndPairsStartAfterIt() {
        assertEquals(
            listOf(0..0 to Half.Right, 1..1 to Half.Left, 2..2 to Half.None, 3..4 to Half.None, 5..5 to Half.Left),
            pairs(tall, tall, wide, tall, tall, tall),
        )
        assertEquals(
            listOf(0..0 to Half.None, 1..2 to Half.None, 3..3 to Half.None, 4..4 to Half.None),
            pairs(wide, tall, tall, wide, wide),
        )
    }

    @Test
    fun aSquarePageIsNotAWideOne() {
        val square = PageSize(100f, 100f)
        assertEquals(listOf(0..1 to Half.None), pairs(square, square, firstAlone = false))
    }
}
