package com.allternit.core.design

import org.junit.Assert.*
import org.junit.Test

class LocalDeleteGateTest {
    @Test fun cancellationBeforeDeadlineNeverCommitsEvenAfterLateWake() {
        val gate = LocalDeleteGate()
        val ticket = gate.schedule(100)
        assertFalse(gate.complete(ticket, 10_099))
        gate.cancel()
        assertFalse(gate.complete(ticket, 50_000))
    }
    @Test fun dueCallbackCommitsExactlyOnce() {
        val gate = LocalDeleteGate()
        val ticket = gate.schedule(0)
        assertTrue(gate.complete(ticket, 10_000))
        assertFalse(gate.complete(ticket, 10_001))
    }
    @Test fun oldTargetCannotCommitTheNewTargetsRemoval() {
        val gate = LocalDeleteGate()
        val old = gate.schedule(0)
        gate.cancel()
        val current = gate.schedule(1000)
        assertFalse(gate.complete(old, 20_000))
        assertTrue(gate.complete(current, 20_000))
    }
}
