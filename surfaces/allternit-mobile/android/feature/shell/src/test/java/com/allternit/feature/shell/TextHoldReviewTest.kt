package com.allternit.feature.shell

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TextHoldReviewTest {
    private val held = """{"id":"approval:a1","kind":"approval","botId":"b","botName":"Ava","summary":"A text is waiting",
      "at":"2026-12-05T10:00:00.000Z","subkind":"text_send","approveInline":false,"payloadHash":"abc123",
      "expiresAt":"2026-12-05T10:30:00.000Z","actions":["approve"],
      "detail":{"textSend":{"jobId":"pmj_1","conversationTitle":"Mom","isGroup":false,"channel":"sms","text":"On my way","payloadHash":"abc123","expiresAt":"2026-12-05T10:30:00.000Z"}}}"""

    @Test
    fun aHeldTextParsesAsReviewOnlyWithItsExactText() {
        val item = InboxItem.from(Json.parseToJsonElement(held) as JsonObject)!!
        assertTrue(item.isTextSend)
        assertTrue(item.isPhoneAction)
        assertEquals("Mom", item.textSend?.conversationTitle)
        assertEquals("On my way", item.textSend?.text)
        assertEquals("abc123", item.payloadHash)
    }

    @Test
    fun errorCodesMapToPlainPhases() {
        assertEquals(TextHoldPhase.Expired, textHoldPhaseFor("expired"))
        assertEquals(TextHoldPhase.ReviewRequired, textHoldPhaseFor("review_required"))
        assertEquals(TextHoldPhase.Changed, textHoldPhaseFor("changed"))
        assertEquals(TextHoldPhase.Changed, textHoldPhaseFor(null))
    }

    @Test
    fun countdownRunsToZeroAndFormats() {
        val now = Instant_parse("2026-12-05T10:00:00.000Z")
        assertEquals(1800L, textHoldSecondsLeft("2026-12-05T10:30:00.000Z", now))
        assertEquals(0L, textHoldSecondsLeft("2026-12-05T09:00:00.000Z", now))
        assertNull(textHoldSecondsLeft(null, now))
        assertEquals("27:41", textHoldClock(1661))
    }

    private fun Instant_parse(s: String) = java.time.Instant.parse(s).toEpochMilli()
}
