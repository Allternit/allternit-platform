package com.allternit.feature.bots

import java.time.LocalDate
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Test

class BotComputerSetupTest {
    private val today = LocalDate.of(2026, 12, 25)

    @Test fun copyTimesReadEveryServerFormat() {
        assertEquals("today, 3:04 PM", copyWhen("2026-12-25T15:04:05Z", today, ZoneOffset.UTC))
        assertEquals("today, 3:04 PM", copyWhen("2026-12-25 15:04:05", today, ZoneOffset.UTC))
        assertEquals("Dec 3, 9:00 AM", copyWhen("2026-12-03T10:00:00+01:00", today, ZoneOffset.UTC))
        assertEquals("not a time", copyWhen("not a time", today, ZoneOffset.UTC))
    }
}
