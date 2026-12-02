package com.allternit.feature.shell

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The deck band must tuck at least 1.5 card radii under the card so no corner notch shows (TestFlight 2026-11-29). */
class DeckTuckTest {
    @Test
    fun tuckCoversTheCardCornerAtRestAndExpanded() {
        for (rest in listOf(true, false)) {
            val corner = composerCardCornerDp(rest)
            assertEquals(if (rest) 28 else 18, corner)
            assertTrue("rest=$rest", deckTuckDp(corner) >= corner * 1.5)
        }
        assertEquals(27, deckTuckDp(18))
        assertEquals(42, deckTuckDp(28))
    }

    @Test
    fun bandHasNoHorizontalInset() {
        assertEquals(0, deckBandHorizontalInsetDp)
    }
}
