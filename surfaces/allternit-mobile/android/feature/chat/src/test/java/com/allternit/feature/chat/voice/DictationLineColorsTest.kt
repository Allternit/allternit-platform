package com.allternit.feature.chat.voice

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The expected colours are what the web's dictationStops returns (allternit-ai src/lib/voice/speaker-style.ts). */
class DictationLineColorsTest {
    private val blue = Color(0xFF3B82F6)

    private fun line(palette: RingPalette, bot: Color?, dark: Boolean) =
        dictationLineColors(palette, bot, dark)?.joinToString(" ") { "%06X".format(it.toArgb() and 0xFFFFFF) }

    @Test fun noBotColourKeepsTheLineAsItWas() {
        for (dark in listOf(false, true)) assertNull(line(RingPalette.Bot, null, dark))
    }

    @Test fun aColouredBotGivesItsShadesAndStaysVisible() {
        assertEquals("3B82F6 50B0FF 295BAC 3B82F6", line(RingPalette.Bot, blue, false))
        assertEquals("D7A507 B8AE08 A47D06 D7A507", line(RingPalette.Bot, Color(0xFFEAB308), false))
        assertEquals("395298 294EBA 445481 395298", line(RingPalette.Bot, Color(0xFF1E3A8A), true))
    }

    @Test fun aPickedPaletteIgnoresTheBotAndStaysVisible() {
        assertEquals("D4A93C C4B280 9C7A22 D4A93C", line(RingPalette.Gold, blue, false))
        assertEquals("5A5A5E 8C8E94 5D5E60 5A5A5E", line(RingPalette.Graphite, blue, true))
        assertEquals("2F80ED 56CCF2 2454B4 2F80ED", line(RingPalette.Ocean, null, true))
    }

    @Test fun spectrumIsExactlyItsSwatch() {
        for (dark in listOf(false, true)) assertEquals(RingPalette.spectrumColors, dictationLineColors(RingPalette.Spectrum, blue, dark))
    }
}
