package com.allternit.core.design

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** CONTRACT.md Amendment A1 test vectors ("NEEDS YOU": cols 50, S 2.2, viewW 390, barCenter 71). */
class DockLeadTest {
    private val eps = 1e-4f

    @Test
    fun dockXRootAndBack() {
        assertEquals(16f, dockX(0f), eps)
        assertEquals(54f, dockX(42f), eps)
        assertEquals(32f, dockX(0f, 32f), eps)
    }

    @Test
    fun rtlOrigin() {
        val (x, _) = dockSmallOrigin(390f, 16f, 50, 0, 0, 71f, 0f, rtl = true)
        assertEquals(264f, x, eps)
        assertEquals(374f, x + 50 * 2.2f, eps) // subtitle end-aligned at viewW - dockX
        assertEquals(16f, dockSmallOrigin(390f, 16f, 50, 0, 0, 71f, 0f, rtl = false).first, eps)
    }

    @Test
    fun subtitleFrame() {
        val a = barSubtitleFrame(0.82f, false, false)
        assertEquals(0f, a.opacity, eps)
        assertEquals(3f, a.blur, eps)
        assertEquals(4f, a.rise, eps)
        val b = barSubtitleFrame(0.91f, false, false)
        assertEquals(0.5f, b.opacity, eps)
        assertEquals(1.5f, b.blur, eps)
        assertEquals(2f, b.rise, eps)
        val c = barSubtitleFrame(1f, false, false)
        assertEquals(1f, c.opacity, eps)
        assertEquals(0f, c.blur, eps)
        assertEquals(0f, c.rise, eps)
        assertEquals(1f, barSubtitleFrame(0f, true, true).opacity, 0f)
        assertEquals(0f, barSubtitleFrame(1f, true, false).opacity, 0f)
    }

    @Test
    fun originY() {
        assertEquals(65.5f, dockSmallOriginY(71f, 0f), eps)
        assertEquals(58.5f, dockSmallOriginY(71f, DockSpec.DOCK_SUB_RAISE), eps)
    }

    @Test
    fun subtitleAllowed() {
        assertTrue(barSubtitleAllowed("4 waiting"))
        assertTrue(barSubtitleAllowed("a".repeat(24)))
        assertFalse(barSubtitleAllowed("a".repeat(25)))
        assertFalse(barSubtitleAllowed("two\nlines"))
        assertFalse(barSubtitleAllowed(""))
        assertFalse(barSubtitleAllowed(null))
    }
}
