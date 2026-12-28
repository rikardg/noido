package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test

class TapsTest {
    private fun at(x: Float, y: Float, turning: Boolean = true) =
        tapAt(x, y, width = 400, height = 600, strip = 60f, turning)

    @Test
    fun theSidesTurnThePageAndTheRestIsTheMenu() {
        for (y in listOf(60f, 300f, 599f)) {
            assertEquals(Tap.Previous, at(0f, y))
            assertEquals(Tap.Previous, at(99f, y))
            assertEquals(Tap.Menu, at(100f, y))
            assertEquals(Tap.Menu, at(299f, y))
            assertEquals(Tap.Next, at(300f, y))
            assertEquals(Tap.Next, at(399f, y))
        }
    }

    @Test
    fun theStripAtTheTopIsTheMenu() {
        for (x in listOf(0f, 200f, 399f)) assertEquals(Tap.Menu, at(x, 59f))
    }

    @Test
    fun everyTapIsTheMenuWhenScrolling() {
        for (x in listOf(0f, 200f, 399f)) assertEquals(Tap.Menu, at(x, 300f, turning = false))
    }

    @Test
    fun theStripIsATenthOrLargeEnoughToHit() {
        assertEquals(200f, stripOf(height = 2000, cutout = 0, density = 2f))
        assertEquals(96f, stripOf(height = 800, cutout = 0, density = 2f))
        // Below the camera.
        assertEquals(246f, stripOf(height = 2000, cutout = 150, density = 2f))
    }
}
