package com.allternit.feature.shell

import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.intOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Raise limit sends the right route and step per kind of limit, and stops at the cap (web WatchingStrip.limit.test, ai #1640). */
class WatchLimitsTest {
    private val limits = WakeLimits(perWatchPerDay = 20, perUserPerDay = 60, spendPerDayUsd = 1.0)

    @Test
    fun watchLimitRaisesThisWatchByTwenty() {
        val r = raiseRequest("watch", "w 1", 20, limits)
        assertEquals("PUT", r.method)
        assertEquals("mcp/watches/w%201/wake-limit", r.path)
        assertEquals(40, (r.body["perDay"] as JsonPrimitive).intOrNull)
    }

    @Test
    fun noKindReadsAsWatchAndFallsBackToTheUsersDefault() {
        val r = raiseRequest(null, "w1", null, WakeLimits(perWatchPerDay = 30))
        assertEquals("mcp/watches/w1/wake-limit", r.path)
        assertEquals(50, (r.body["perDay"] as JsonPrimitive).intOrNull)
    }

    @Test
    fun userLimitRaisesTheAccountBySixty() {
        val r = raiseRequest("user", "w1", 20, limits)
        assertEquals("mcp/wake-limits", r.path)
        assertEquals(120, (r.body["perUserPerDay"] as JsonPrimitive).intOrNull)
        assertFalse(r.body.containsKey("perDay"))
    }

    @Test
    fun spendLimitRaisesByOneDollar() {
        val r = raiseRequest("spend", "w1", 20, limits)
        assertEquals("mcp/wake-limits", r.path)
        assertEquals("2.0", (r.body["spendPerDayUsd"] as JsonPrimitive).content)
    }

    @Test
    fun limitsStopAtTheirCaps() {
        assertEquals(1000, nextWakeLimit(990))
        assertEquals(1000, nextUserLimit(980))
        assertEquals(100.0, nextSpendLimit(99.5), 0.0)
        assertTrue(raiseAtMax("watch", 1000, limits))
        assertTrue(raiseAtMax("user", null, WakeLimits(perUserPerDay = 1000)))
        assertTrue(raiseAtMax("spend", null, WakeLimits(spendPerDayUsd = 100.0)))
        assertFalse(raiseAtMax("watch", 20, limits))
    }

    @Test
    fun notesAndBatchLineReadAsOnWeb() {
        assertEquals("Daily limit reached: 20 of 20 wakes today. Events wait until tomorrow.", limitNote("watch", 20, 20))
        assertEquals("Daily limit reached. Events wait until tomorrow.", limitNote(null, null, null))
        assertEquals(" · 5 events in one wake", batchSuffix(5))
        assertEquals("", batchSuffix(1))
        assertEquals("", batchSuffix(null))
    }
}
