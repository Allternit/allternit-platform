package com.allternit.feature.chat.voice

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DictationLineColorsTest {
    private val light = Color(0xFFF4F4F4)
    private val dark = Color(0xFF292928)
    private val blue = Color(0xFF3B82F6)
    private val yellow = Color(0xFFEAB308)

    @Test fun aBotWithoutItsOwnColourKeepsTheLineAsItWas() {
        assertNull(dictationLineColors(RingPalette.Bot, null, light))
        assertNull(dictationLineColors(RingPalette.Bot, Color(0xFF6B6B68), light))
        assertEquals(blue, dictationLineColors(RingPalette.Bot, blue, light)!!.first())
    }

    @Test fun aPickedPaletteIsTheSameInEveryChat() {
        RingPalette.entries.filter { it != RingPalette.Bot }.forEach {
            assertEquals(it.raw, dictationLineColors(it, null, dark), dictationLineColors(it, blue, dark))
        }
    }

    @Test fun everyColourShowsInLightAndDark() {
        for (background in listOf(light, dark)) for (palette in RingPalette.entries) for (c in dictationLineColors(palette, yellow, background)!!) {
            val (a, b) = listOf(c.luminance(), background.luminance()).sorted()
            assertTrue("${palette.raw} $c on $background", (b + 0.05f) / (a + 0.05f) >= 1.99f)
        }
    }
}
