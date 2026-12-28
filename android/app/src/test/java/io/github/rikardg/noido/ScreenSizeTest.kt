package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test

class ScreenSizeTest {
    private fun assertNear(expected: ScreenSize, size: ScreenSize) {
        assertEquals(expected.width, size.width, 0.01)
        assertEquals(expected.height, size.height, 0.01)
        assertEquals(expected.insetTop, size.insetTop, 0.01)
        assertEquals(expected.insetBottom, size.insetBottom, 0.01)
    }

    @Test
    fun pixelsBecomeMillimetres() = assertNear(
        ScreenSize(63.5, 127.0, insetTop = 6.35),
        screenSize(1000, 2000, 400f, 420, Cutout(top = 100)),
    )

    @Test
    fun aScreenOnItsSideIsMeasuredUpright() {
        val upright = ScreenSize(63.5, 127.0, insetTop = 6.35)
        assertNear(upright, screenSize(2000, 1000, 400f, 420, Cutout(left = 100)))
        assertNear(upright, screenSize(2000, 1000, 400f, 420, Cutout(right = 100)))
    }

    @Test
    fun aMeasurementThatCannotBeRightIsNotUsed() {
        val nominal = ScreenSize(63.5, 127.0)
        assertNear(nominal, screenSize(1000, 2000, 72f, 400, Cutout()))
        assertNear(nominal, screenSize(1000, 2000, 0f, 400, Cutout()))
        assertNear(nominal, screenSize(1000, 2000, Float.NaN, 400, Cutout()))
    }
}
