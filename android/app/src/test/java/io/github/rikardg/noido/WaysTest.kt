package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test

class WaysTest {
    @Test
    fun aTabletOnItsSideShowsTwoPagesUntilTheReaderChooses() {
        for (upright in listOf(Way.Turn, Way.Scroll)) {
            val ways = Ways(upright)
            assertEquals(upright, ways.on(itsSide = false, tablet = true))
            assertEquals(Way.TwoPages, ways.on(itsSide = true, tablet = true))
        }
        val chosen = Ways(Way.Turn).with(Way.Scroll, itsSide = true)
        assertEquals(Way.Scroll, chosen.on(itsSide = true, tablet = true))
        assertEquals(Way.Turn, chosen.on(itsSide = false, tablet = true))
    }

    @Test
    fun aPhoneOnItsSideIsReadAsUprightUntilTheReaderChooses() {
        for (upright in listOf(Way.Turn, Way.Scroll)) {
            assertEquals(upright, Ways(upright).on(itsSide = true, tablet = false))
        }
        val chosen = Ways(Way.Scroll).with(Way.TwoPages, itsSide = true)
        assertEquals(Way.TwoPages, chosen.on(itsSide = true, tablet = false))
        assertEquals(Way.Scroll, chosen.on(itsSide = false, tablet = false))
        assertEquals(Way.Turn, chosen.with(Way.Turn, itsSide = false).on(itsSide = false, tablet = false))
    }
}
