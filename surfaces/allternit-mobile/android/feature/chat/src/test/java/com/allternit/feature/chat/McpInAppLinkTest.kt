package com.allternit.feature.chat

import com.allternit.feature.chat.runtimes.RuntimeApproval
import com.allternit.feature.chat.runtimes.RuntimeApprovalOption
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Mirrors iOS McpInAppLinkTests. */
class McpInAppLinkTest {
    private val known: (String) -> Boolean = { it == "openai" || it == "xai" }

    @Test fun firstPartyLinksParse() {
        assertEquals(McpInAppLink.Connect("openai"), McpInAppLink.parse("allternit://connect/openai", known))
        assertEquals(McpInAppLink.RuntimeCard("rs_12-a"), McpInAppLink.parse("allternit://runtime-card/rs_12-a", known))
    }

    @Test fun unknownPackBadIdAndOtherPathsAreRejected() {
        assertNull(McpInAppLink.parse("allternit://connect/nope", known))
        assertNull(McpInAppLink.parse("allternit://runtime-card/a.b", known))
        assertNull(McpInAppLink.parse("allternit://runtime-card/a%20b", known))
        assertNull(McpInAppLink.parse("allternit://runtime-card/a/b", known))
        assertNull(McpInAppLink.parse("allternit://runtime-card/", known))
        assertNull(McpInAppLink.parse("allternit://runtime-card/a?x=1", known))
        assertNull(McpInAppLink.parse("allternit://code/terminal/t1", known))
        assertNull(McpInAppLink.parse("https://connect/openai", known))
    }

    @Test fun onlyKnownFirstPartyConnectorAndDeliveryResourceAreTrusted() {
        fun app(id: String) = AnswerAppRegion(serverId = id, resourceUri = "ui://x/y", title = "T")
        assertTrue(app("allternit-runtimes").isFirstPartyApp())
        assertTrue(app("allternit-board").isFirstPartyApp())
        assertFalse(app("linear").isFirstPartyApp())
        assertFalse(app("allternit-delivery").isFirstPartyApp())
        assertTrue(AnswerAppRegion("allternit-delivery", "ui://allternit/delivery", "Delivery").isFirstPartyApp())
        assertFalse(AnswerAppRegion("vendor", "ui://allternit/delivery", "Delivery").isFirstPartyApp())
    }

    @Test fun respondConfirmComesFromServerItem() {
        val approval = RuntimeApproval("ap_1", "allow3", "Run a script", null, "rm -rf build", listOf(RuntimeApprovalOption("allow_once", "Allow once", "approve")), "pending")
        val args = JsonObject(mapOf("optionId" to JsonPrimitive("allow_once")))
        assertEquals("Allow: Run a script?", McpRespondConfirm.ask(args, approval, "Scout")?.question)
        assertNull(McpRespondConfirm.ask(JsonObject(mapOf("optionId" to JsonPrimitive("bogus"))), approval, "Scout"))
        assertNull(McpRespondConfirm.ask(args, null, "Scout"))
    }
}
