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

class MailSendTest {
    @Test
    fun agentMailIsReviewOrDeclineOnly() {
        val item = InboxItem.from(Json.parseToJsonElement("""{"id":"mail:ask_1","kind":"approval","botId":"b","botName":"Ava",
          "summary":"Ava needs your OK in Gmail. Open it to review.","at":"2026-12-25T10:00:00Z","subkind":"mail_send","approveInline":false,
          "primary":{"action":"open","label":"Review"},"actions":["dismiss","snooze"]}""") as JsonObject)!!
        assertTrue(item.isMailSend)
        assertTrue(item.needsReviewScreen)
        assertTrue(!item.isDenyOnly)
        assertTrue(!item.approvesInline)
    }
}

class MessagesAccessTest {
    private val ask = """{"id":"messages_access:m1","kind":"messages_access","botId":"","botName":"","summary":"Grant messages access",
      "at":"2026-12-05T10:00:00.000Z","subkind":"messages_access","approveInline":false,"actions":["dismiss"],
      "expiresAt":"2026-12-05T10:30:00.000Z",
      "detail":{"messagesAccess":{"principal":"mcp:abc","client":"Acme Notes","phoneId":"p1","scopes":["messages:read","messages:send"],"expiresAt":"2026-12-05T10:30:00.000Z"}}}"""

    @Test
    fun anAccessAskIsReviewOnlyAndCannotApprove() {
        val item = InboxItem.from(Json.parseToJsonElement(ask) as JsonObject)!!
        assertTrue(item.isMessagesAccess)
        assertTrue(item.isPhoneAction)
        assertTrue(!item.canApprove)
        assertEquals("Acme Notes", item.messagesAccess?.client)
        assertEquals(listOf("messages:read", "messages:send"), item.messagesAccess?.scopes)
        assertEquals("Send texts (asks you every time)", accessScopeWords("messages:send"))
    }

    @Test
    fun widenOnPhoneIsRecognisedFromCodeOrMessage() {
        assertTrue(isWidenOnPhone("widen_on_phone", null))
        assertTrue(isWidenOnPhone(null, "409 widen_on_phone"))
        assertTrue(!isWidenOnPhone("changed", "changed"))
        assertEquals("Open Allternit on your iPhone to choose chats and allow.", WIDEN_ON_PHONE_TEXT)
    }
}
