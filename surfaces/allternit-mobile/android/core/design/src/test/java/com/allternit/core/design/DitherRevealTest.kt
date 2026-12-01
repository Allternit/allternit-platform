package com.allternit.core.design

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The H1-SPEC shared vectors (identical on every surface). */
class DitherRevealTest {
    @Test fun levelFromRealFraction() {
        assertEquals(0, h1Level(null))
        assertEquals(0, h1Level(Double.NaN))
        assertEquals(0, h1Level(0.0))
        assertEquals(0, h1Level(0.1499))
        assertEquals(1, h1Level(0.15))
        assertEquals(2, h1Level(0.32))
        assertEquals(3, h1Level(0.5))
        assertEquals(4, h1Level(0.66))
        assertEquals(5, h1Level(0.8))
        assertEquals(5, h1Level(0.9299))
        assertEquals(6, h1Level(0.93))
        assertEquals(6, h1Level(1.4))
        assertEquals(6, h1Level(0.1, DitherStage.Saving))
    }

    @Test fun downloadingFollowsRealBytes() {
        assertEquals(2, h1Level(0.9, DitherStage.Downloading, bytes = 40, totalBytes = 100))
        assertEquals(3, h1Level(0.9, DitherStage.Downloading, bytes = 55, totalBytes = 100))
        assertEquals(6, h1Level(0.1, DitherStage.Downloading, bytes = 40, totalBytes = null))
    }

    @Test fun levelsNeverGoDown() {
        assertEquals(4, nextLevel(4, 2))
        assertEquals(5, nextLevel(4, 5))
    }

    @Test fun bayerThresholds() {
        assertEquals(0.03125, bayer(0, 0), 1e-9)
        assertEquals(0.53125, bayer(1, 0), 1e-9)
        assertEquals(0.78125, bayer(0, 1), 1e-9)
        assertEquals(0.34375, bayer(3, 3), 1e-9)
    }

    @Test fun oneBitFollowsInkPolarity() {
        assertFalse(bitOn(0.5, 0.03125, inkIsLight = false))
        assertTrue(bitOn(0.5, 0.78125, inkIsLight = false))
        assertFalse(bitOn(0.9, 0.78125, inkIsLight = false))
        assertTrue(bitOn(0.9, 0.78125, inkIsLight = true))
    }

    @Test fun fourGrays() {
        assertEquals(20, grayValue(0.0, 0.03125))
        assertEquals(245, grayValue(1.0, 0.03125))
        assertEquals(170, grayValue(0.5, 0.53125))
        assertEquals(95, grayValue(0.5, 0.03125))
    }

    @Test fun dotRadii() {
        assertEquals(6.2, dotRadius(0.0, 10.0), 1e-9)
        assertEquals(1.55, dotRadius(1.0, 10.0), 1e-9)
        assertEquals(0.5425, dotRadius(1.0, 3.5), 1e-9)
    }

    @Test fun wipeAndPop() {
        assertEquals(0, wipeY(0.0, 400))
        assertEquals(200, wipeY(300.0, 400))
        assertEquals(400, wipeY(600.0, 400))
        assertEquals(400, wipeY(900.0, 400))
        assertEquals(0.15, popShare(0.0), 1e-9)
        assertEquals(0.575, popShare(450.0), 1e-9)
        assertEquals(1.0, popShare(900.0), 1e-9)
    }

    @Test fun barEdgeRows() {
        fun row(j: Int) = (0 until 12).joinToString("") { if (pixelEdge(it, j)) "1" else "0" }
        assertEquals("110101010000", row(0))
        assertEquals("111110101010", row(1))
    }
}
