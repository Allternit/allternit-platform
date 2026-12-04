package com.allternit.feature.shell

import com.allternit.feature.artifacts.parseEventTemplates
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** MCP Events 4.12, M8 = A: the two choices and what the sheet sends. */
class WatchEventSheetTest {
    @Test fun noChatGreysOutTheFirstChoiceAndExplainsWhy() {
        val c = watchChoices(hasChat = false)
        assertEquals(listOf("While this chat is open", "Even when the chat is closed"), c.map { it.label })
        assertFalse(c[0].enabled)
        assertTrue(c[0].reason.startsWith("No chat is open"))
        assertTrue(c[1].enabled)
        assertEquals("webhook", defaultDelivery(false))
    }

    @Test fun withAChatBothAreOnAndTheChatIsTheDefault() {
        assertTrue(watchChoices(true).all { it.enabled })
        assertEquals("poll", defaultDelivery(true))
    }

    @Test fun whenItFiresOffersNotifyThenOneWakePerBot() {
        assertEquals(listOf<Pair<String?, String>>(null to "Just notify me", "b1" to "Wake Gizzi"), fireOptions(listOf(Pick("b1", "Gizzi"))))
    }

    @Test fun webhookWatchCarriesTheBotAndTemplateFilter() {
        val t = parseEventTemplates(Json.parseToJsonElement("""{"templates":[{"id":"t","origin":"allternit","title":"T","source":{"kind":"connector","connector":"github"},"event":"pr.opened","mode":"wake","when":[{"path":"a","op":"eq","value":"b"}],"instruction":"Review","digestWindowSeconds":60}]}""")).single()
        val body = watchBody("github", "pr.opened", null, "webhook", "b1", t)
        assertEquals("b1", body["bot_id"]!!.jsonPrimitive.content)
        assertEquals("", body["session_id"]!!.jsonPrimitive.content)
        assertEquals(1, body["when"]!!.jsonArray.size)
        assertEquals("Review", body["instruction"]!!.jsonPrimitive.content)
        assertEquals("60", body["digestWindowSeconds"]!!.jsonPrimitive.content)
    }

    @Test fun pollWatchAndJustNotifySendNoBot() {
        assertNull(watchBody("linear", "e", "s1", "poll", "b1", null)["bot_id"])
        assertNull(watchBody("linear", "e", null, "webhook", null, null)["bot_id"])
        assertEquals("s1", watchBody("linear", "e", "s1", "poll", null, null)["session_id"]!!.jsonPrimitive.content)
    }
}
