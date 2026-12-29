package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test

class PinchTest {
    private var zoom = 1f
    private var catches = 0
    private val pinch = Pinch()

    /** The fingers move by [factor], in small steps. */
    private fun move(factor: Double) = repeat(100) {
        val by = pinch.by(zoom, Math.pow(factor, 0.01).toFloat())
        if (by.caught) catches++
        zoom *= by.factor
    }

    @Test
    fun aPinchFromTheFullWidthStartsAtOnce() {
        move(0.8)
        assertEquals(0.8f, zoom, 0.001f)
        assertEquals(0, catches)
    }

    @Test
    fun aPinchStopsAtTheFullWidthForAWhile() {
        for (start in listOf(2f, 0.5f)) {
            zoom = start
            catches = 0
            pinch.start()
            move(1.0 / start)
            // A little further, and nothing happens yet.
            val on = if (start > 1) 1 / 1.1 else 1.1
            move(on)
            assertEquals(1f, zoom, 0.0001f)
            assertEquals(1, catches)
            // Then it goes on from there, without a jump.
            move(on)
            assertEquals((on * on * if (start > 1) Pinch.HOLD else 1 / Pinch.HOLD).toFloat(), zoom, 0.01f)
            assertEquals(1, catches)
        }
    }

    @Test
    fun theWayBackIsFree() {
        zoom = 2f
        move(0.5 / 1.1)
        assertEquals(1f, zoom, 0.0001f)
        move(1.1 * 1.3)
        assertEquals(1.3f, zoom, 0.01f)
    }

    @Test
    fun theNextPinchIsNotHeld() {
        zoom = 2f
        move(0.5 / 1.1)
        pinch.start()
        move(0.9)
        assertEquals(0.9f, zoom, 0.001f)
    }

    @Test
    fun fingersThatRestAtTheFullWidthFeelItOnce() {
        zoom = 2f
        move(0.499)
        repeat(20) { move(if (it % 2 == 0) 1.003 else 1 / 1.003) }
        assertEquals(1, catches)
        // On the way back from somewhere else they feel it again.
        move(1.2)
        move(1 / 1.25)
        assertEquals(2, catches)
    }

    @Test
    fun aQuickPinchStopsToo() {
        zoom = 1.2f
        zoom *= pinch.by(zoom, 0.8f).factor
        assertEquals(1f, zoom, 0.0001f)
        // Far beyond, it only loses what the stop takes.
        zoom = 2f
        pinch.start()
        zoom *= pinch.by(zoom, 0.25f).factor
        assertEquals(0.5f * Pinch.HOLD, zoom, 0.0001f)
    }
}
