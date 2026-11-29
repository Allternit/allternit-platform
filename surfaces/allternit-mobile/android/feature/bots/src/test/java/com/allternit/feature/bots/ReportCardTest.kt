package com.allternit.feature.bots

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReportCardTest {
    private fun bot(json: String) = BotRecord(Json.parseToJsonElement(json).jsonObject)
    private fun data(opened: Int) = ReportCardData(30, opened, 0, 0, 0, null, null, 0, 0, emptyList())

    @Test fun decisionTime() {
        assertEquals("No decisions yet", ReportCard.decisionTime(null))
        assertEquals("under an hour", ReportCard.decisionTime(0.4))
        assertEquals("about 5 h", ReportCard.decisionTime(5.2))
        assertEquals("about 47 h", ReportCard.decisionTime(47.4))
        assertEquals("about 3 days", ReportCard.decisionTime(72.0))
    }

    @Test fun reviewRounds() {
        assertEquals("None yet", ReportCard.reviewRounds(null))
        assertEquals("2 on average", ReportCard.reviewRounds(2.0))
        assertEquals("1.5 on average", ReportCard.reviewRounds(1.46))
    }

    @Test fun visibility() {
        assertFalse(ReportCard.visible(false, data(0)))
        assertTrue(ReportCard.visible(false, data(2)))
        assertTrue(ReportCard.visible(true, data(0)))
        assertTrue(ReportCard.canOpenPrs(bot("""{"id":"a","config":{"allowed_tools":["mcp:github"]}}""")))
        assertFalse(ReportCard.canOpenPrs(bot("""{"id":"a","system_prompt":"uses github"}""")))
    }

    @Test fun parsesContract() {
        val d = ReportCardData.parse(Json.parseToJsonElement("""{"windowDays":30,"prs":{"opened":3,"merged":1,"closedUnmerged":1,"open":1},"medianHoursToDecision":null,"reviewRounds":1.5,"runs":{"completed":4,"failed":1},"items":[{"repo":"a/b","number":7,"url":"https://x/7","state":"merged","openedAt":"t","decidedAt":null}]}"""))
        assertEquals(3, d.opened); assertEquals(null, d.medianHoursToDecision); assertEquals(7L, d.items[0].number)
    }
}
