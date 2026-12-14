package com.allternit.feature.shell.interpret

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class InterpretDirectionTest {
    @Test fun somaliSpeakerHearsPeerSomaliRatherThanOwnEnglish() {
        val a = InterpretDirection("a", "so", "en", true)
        assertTrue(a.receives("b", "so", 4, 4))
        assertFalse(a.receives("a", "en", 4, 4))
        assertFalse(a.receives("b", "en", 4, 4))
    }
    @Test fun englishInviteeHearsPeerEnglishRatherThanOwnSomali() {
        val b = InterpretDirection("b", "en", "so", true)
        assertTrue(b.receives("a", "en", 2, 2))
        assertFalse(b.receives("b", "so", 2, 2))
        assertFalse(b.receives("a", "en", 1, 2))
    }
    @Test fun singlePersonReceivesOwnTargetAndRejectsDifferentTrackOrEpoch() {
        val single = InterpretDirection("a", "so", "so", false)
        assertTrue(single.receives("a", "so", 0, 0))
        assertFalse(single.receives("b", "so", 0, 0))
        assertFalse(single.receives("a", "en", 0, 0))
        assertFalse(single.receives("a", "so", 0, 1))
    }
}
