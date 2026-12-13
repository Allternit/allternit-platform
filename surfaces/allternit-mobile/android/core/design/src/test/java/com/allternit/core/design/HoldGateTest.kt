package com.allternit.core.design

import org.junit.Assert.*
import org.junit.Test

class HoldGateTest {
    @Test fun releaseBeforeDeadlineAndLateCoroutineNeverDelete() {
        val gate = HoldGate()
        val token = gate.begin(100)
        assertFalse(gate.complete(token, 1099))
        gate.cancel(token)
        assertFalse(gate.complete(token, 5000))
    }
    @Test fun completedHoldCommitsOnceAndCannotCommitAfterRecreation() {
        val gate = HoldGate()
        val first = gate.begin(0)
        assertTrue(gate.complete(first, 1000))
        assertFalse(gate.complete(first, 1001))
        val second = gate.begin(2000)
        gate.cancel(first)
        assertFalse(gate.complete(first, 3000))
        assertTrue(gate.complete(second, 3000))
    }
}
