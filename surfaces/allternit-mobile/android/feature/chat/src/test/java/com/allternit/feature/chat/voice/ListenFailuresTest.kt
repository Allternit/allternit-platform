package com.allternit.feature.chat.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ListenFailuresTest {
    /** A recognizer that fails every time (a rejected key, a missing language) used to be started again for ever. */
    @Test fun aRecognizerThatAlwaysFailsIsLeftAlone() {
        val failures = ListenFailures()
        var starts = 1
        while (failures.next() != null) { starts++; check(starts < 100) }
        assertEquals(3, starts)
        assertNull(failures.next())
    }

    @Test fun aGoodListenGivesTheNextErrorItsRetriesBack() {
        val failures = ListenFailures()
        val first = failures.next()
        failures.next()
        failures.reset()
        assertEquals(first, failures.next())
    }
}
