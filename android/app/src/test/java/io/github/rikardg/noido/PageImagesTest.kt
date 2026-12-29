package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageImagesTest {
    /** An image is its size here: a full one has 10 bytes, a small one 1. */
    private fun images(count: Int = 100, limit: Long = 1000) = PageImages<Long>(count, limit) { it }

    private fun PageImages<Long>.finish(draw: Draw) = done(draw, if (draw.small) 1L else 10L)

    /** Draws one at a time until there is nothing to draw. */
    private fun PageImages<Long>.drawAll(): List<Pair<Int, Boolean>> = buildList {
        while (true) {
            val draw = next() ?: break
            add(draw.page to draw.small)
            finish(draw)
            check(size < 1000)
        }
    }

    @Test
    fun visiblePagesComeFirstAndSmallOnesBeforeThem() {
        val images = images()
        images.look(5..6)
        val drawn = images.drawAll()
        assertEquals(listOf(5 to true, 6 to true, 5 to false, 6 to false), drawn.take(4))
    }

    @Test
    fun thenTheNextTwoPagesInFullAndTheOneBefore() {
        val images = images()
        images.look(5..5)
        val full = images.drawAll().filter { !it.second }.map { it.first }
        assertEquals(listOf(5, 6, 7, 4), full)
    }

    @Test
    fun goingBackThePagesBeforeAreNext() {
        val images = images()
        images.look(9..9)
        images.look(8..8)
        val full = images.drawAll().filter { !it.second }.map { it.first }
        assertEquals(listOf(8, 7, 6, 9), full)
    }

    @Test
    fun aPageOnTheScreenIsShownBlurryUntilItIsDrawn() {
        val images = images()
        images.look(5..5)
        images.finish(images.next()!!)
        assertNotNull(images.small(5))
        assertNull(images.full(5))
    }

    @Test
    fun onlyTwoAreDrawnAtOnce() {
        val images = images()
        images.look(5..5)
        val first = images.next()!!
        val second = images.next()!!
        assertTrue(first != second)
        assertNull(images.next())
        images.finish(first)
        assertNotNull(images.next())
    }

    @Test
    fun pagesThatWereFlungPastAreNotDrawn() {
        val images = images()
        images.look(5..5)
        images.look(60..60)
        assertTrue(images.drawAll().all { it.first in 50..70 })
    }

    @Test
    fun thereAreNoPagesBeyondTheEnds() {
        val images = images(count = 2)
        images.look(0..1)
        assertEquals(setOf(0, 1), images.drawAll().map { it.first }.toSet())
    }

    @Test
    fun theFarthestImagesGoWhenThereIsNoRoom() {
        val images = images(limit = 60)
        for (page in 0..20) {
            images.look(page..page)
            images.drawAll()
        }
        assertNotNull(images.full(20))
        assertNotNull(images.full(19))
        assertNull(images.full(0))
        assertNull(images.full(10))
    }

    @Test
    fun visiblePagesStayWhateverTheirSize() {
        val images = images(limit = 5)
        images.look(3..4)
        images.drawAll()
        assertNotNull(images.full(3))
        assertNotNull(images.full(4))
        assertNull("it would only be drawn again", images.next())
    }

    @Test
    fun aPageThatCannotBeDrawnIsNotTriedForever() {
        val images = images(count = 1)
        images.look(0..0)
        var tries = 0
        while (true) {
            images.done(images.next() ?: break, null)
            check(++tries < 10)
        }
        assertEquals(2, tries)
    }

    @Test
    fun imagesFromBeforeTheyWereForgottenAreNotShown() {
        val images = images()
        images.look(5..5)
        images.drawAll()
        images.forget()
        assertNull(images.full(5))
        val old = images.next()!!
        images.forget()
        images.finish(old)
        assertNull(images.small(5))
        assertEquals(5, images.next()!!.page)
        assertNotNull("the old one no longer counts", images.next())
    }

    @Test
    fun aPageIsDrawnInItsSizeAndSmallInAFifth() {
        assertEquals(1000 to 1500, imageSize(1000f, 1500f, small = false))
        assertEquals(200 to 300, imageSize(1000f, 1500f, small = true))
        assertEquals(1 to 1, imageSize(2f, 0.1f, small = true))
    }

    @Test
    fun aVeryLongPageIsDrawnSmallerThanItIs() {
        // Android refuses to show an image of 100 MB.
        val (width, height) = imageSize(1000f, 30_000f, small = false)
        assertTrue("$height", height <= 8192)
        assertEquals(30f, height.toFloat() / width, 0.2f)
        val (wide, high) = imageSize(8000f, 8000f, small = false)
        assertTrue("$wide", 4L * wide * high <= 64L shl 20)
    }

    @Test
    fun aPageThatCouldNotBeDrawnIsTriedAgainLater() {
        // Memory may have been short for a moment.
        val images = images(count = 10)
        images.look(5..5)
        while (true) images.done(images.next() ?: break, null)
        images.look(6..6)
        images.look(5..5)
        assertTrue(images.drawAll().any { it.first == 5 })
    }

    @Test
    fun aPairHasAPairOnBothSides() {
        val images = PageImages<Long>(100, 1000, together = 2) { it }
        images.look(5..6)
        val full = images.drawAll().filter { !it.second }.map { it.first }
        assertEquals(listOf(5, 6, 7, 8, 4, 3), full)
    }
}
