package com.allternit.feature.phones

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MessagesOnIphoneTest {
    @Test
    fun grantCountsChatsAndNeverNeedsNames() {
        val g = grantFrom(Json.parseToJsonElement("""{"principal":"bot:7","can_read":true,"can_send":true,"conversation_ids":["a","b"],"revoked":false}""") as JsonObject)!!
        assertEquals(2, g.chats)
        assertTrue(g.canSend)
        assertEquals("Bot 7", principalLabel(g.principal))
    }

    @Test
    fun aTaskShowsItsNameNeverItsId() {
        val names = taskNamesFrom(Json.parseToJsonElement("""{"automations":[{"definition":{"id":"atm_1","name":"Chase invoices"}}]}"""))
        assertEquals("Chase invoices", principalLabel("workflow:atm_1", names))
        assertEquals("Automation task", principalLabel("workflow:atm_2", names))
    }

    @Test
    fun activityUsesPlainWords() {
        assertEquals("A text was not sent", activityWords("send.denied"))
        assertEquals("Activity", activityWords("something.new"))
    }
}
