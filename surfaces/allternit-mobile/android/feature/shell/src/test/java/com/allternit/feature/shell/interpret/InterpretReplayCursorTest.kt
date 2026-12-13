package com.allternit.feature.shell.interpret

import org.junit.Assert.assertEquals
import org.junit.Test

class InterpretReplayCursorTest {
    @Test fun newSnapshotSequenceDoesNotSuppressOlderUnseenReplay() {
        val cursor = InterpretReplayCursor(40)
        assertEquals(InterpretReplayCursor.Decision.SNAPSHOT, cursor.accept("session.updated", 100))
        assertEquals(40L, cursor.lastSeq)
        assertEquals(InterpretReplayCursor.Decision.EVENT, cursor.accept("transcript.final", 41))
        assertEquals(InterpretReplayCursor.Decision.EVENT, cursor.accept("turn.updated", 43))
        assertEquals(InterpretReplayCursor.Decision.IGNORE, cursor.accept("turn.updated", 43))
        assertEquals(43L, cursor.lastSeq)
        assertEquals(InterpretReplayCursor.Decision.EVENT, cursor.accept("session.updated", 101))
        assertEquals(101L, cursor.lastSeq)
    }
    @Test fun replayAtOrBeforeRequestedCursorIsIgnoredAfterHandshake() {
        val cursor = InterpretReplayCursor(50)
        assertEquals(InterpretReplayCursor.Decision.SNAPSHOT, cursor.accept("session.updated", 80))
        assertEquals(InterpretReplayCursor.Decision.IGNORE, cursor.accept("turn.updated", 49))
        assertEquals(InterpretReplayCursor.Decision.IGNORE, cursor.accept("turn.updated", 50))
        assertEquals(InterpretReplayCursor.Decision.EVENT, cursor.accept("turn.updated", 51))
    }
}
