package com.allternit.feature.delivery

import org.junit.Assert.*
import org.junit.Test
import org.json.JSONObject

class DeliverySenderTest {
    @Test fun serviceHandoffPreservesOnlyCrewScope() {
        val url = requireNotNull(DeliveryLinks.appUrl("dlw_a", "dlo_42"))
        assertEquals("https://ai.allternit.com/app/vendor/delivery?workspace=dlw_a&order=dlo_42", url)
        assertEquals(DeliveryOpenTarget("dlo_42", "dlw_a"), DeliveryLinks.parse(url))
        assertNull(DeliveryLinks.appUrl("dlw_a", "dlo_42#fragment"))
        assertNull(DeliveryLinks.appUrl("dlw_a&role=owner", null))
        assertNull(DeliveryLinks.parse("allternit://delivery?order=dlo_42&workspace=dlw_a%26x"))
    }

    @Test fun onlyExactOptoutKeywordsClassifyWithoutUploadingContent() {
        listOf("STOP", " stopall\n", "Unsubscribe", "cancel", "END", "quit").forEach { assertEquals("stop", classifyDeliveryReply(it)) }
        listOf("START", " unstop ").forEach { assertEquals("start", classifyDeliveryReply(it)) }
        listOf("please stop tomorrow", "STOP now", "", "start route").forEach { assertEquals("other", classifyDeliveryReply(it)) }
    }
    @Test fun lostClaimOrRestartNeverReservesTheJobAgain() {
        val journal = JSONObject()
        assertTrue(DeliveryJournal.reserve(journal, "dlm_1"))
        val restarted = JSONObject(journal.toString())
        assertEquals("unknown", DeliveryJournal.outcome(restarted, "dlm_1"))
        assertFalse(DeliveryJournal.reserve(restarted, "dlm_1"))
        restarted.put("dlm_1", "submitted")
        assertFalse(DeliveryJournal.reserve(restarted, "dlm_1"))
        restarted.put("dlm_1", "done")
        assertFalse(DeliveryJournal.reserve(restarted, "dlm_1"))
        assertEquals(setOf("dlm_1"), restarted.keys().asSequence().toSet())
    }
    @Test fun journalRetiresOnlyAcknowledgedTerminalEntries() {
        val journal = JSONObject().put("pending", "unknown").put("old", "done:1").put("recent", "done:99999999")
        DeliveryJournal.retireAcknowledged(journal, 100000000)
        assertTrue(journal.has("pending"))
        assertFalse(journal.has("old"))
        assertTrue(journal.has("recent"))
    }
    @Test fun removedSimNeverFallsBackToAnotherSubscription() {
        assertTrue(selectedSimExists(2, listOf(1,2)))
        assertFalse(selectedSimExists(2, listOf(1)))
        assertFalse(selectedSimExists(-1, listOf(-1)))
        assertFalse(selectedSimExists(2, emptyList()))
    }
    @Test fun sharedDraftLinkPreservesIntakeInsteadOfOpeningHome() {
        assertEquals("allternit://delivery?intake=dlo_42", deliveryDraftLink("dlo_42"))
        assertEquals(DeliveryOpenTarget("dlo_42", "dlw_a"), DeliveryLinks.parse("allternit://delivery?intake=dlo_42&workspace=dlw_a"))
        assertEquals(DeliveryOpenTarget("dlo_42", null), DeliveryLinks.parse("https://ai.allternit.com/delivery/order/dlo_42"))
        assertEquals(DeliveryOpenTarget("dlo_42", null), DeliveryLinks.parse("allternit://delivery/order/dlo_42"))
        assertNull(DeliveryLinks.parse("https://evil.example/delivery?intake=dlo_42"))
    }
    @Test fun workspacesKeepAllMembershipsForExplicitSelection() {
        val all = DeliveryApi.parseWorkspaces(kotlinx.serialization.json.Json.parseToJsonElement("""{"workspaces":[{"id":"a","role":"owner"},{"id":"b","role":"driver"}]}"""))
        assertEquals(listOf("a", "b"), all.map { it.id })
        assertNull(all.singleOrNull())
        assertTrue(all[0].canAddOrders)
        assertFalse(all[1].canAddOrders)
    }
}
