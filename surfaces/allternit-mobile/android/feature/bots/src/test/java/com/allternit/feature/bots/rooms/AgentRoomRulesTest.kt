package com.allternit.feature.bots.rooms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which posts a poll reads again, and the words for a receipt and a sent message (iOS: AgentRoomRulesTests). */
class AgentRoomRulesTest {
    private val at = "2026-12-25T12:00:00Z"

    private fun post(seq: Int, state: String = "read") = RoomPost(
        "post_$seq", seq.toLong(), "person", "user_1", "Sam", null, "hi", emptyList(), null, at,
        listOf(Receipt("mem_1", state, "cloud", "", at, emptyList())),
    )

    private fun member(online: Boolean, old: Boolean) = RoomMember("mem_1", "user_1", "sam/api-codex", "rt_1", "api-codex", online, old, null, null)

    @Test fun aPollReadsTheLastThirtyPosts() {
        assertEquals(0L, readFrom(emptyList()))
        assertEquals(0L, readFrom((1..10).map { post(it) }))
        assertEquals(50L, readFrom((1..80).map { post(it) }))
    }

    @Test fun aPollGoesBackToTheOldestUnfinishedReceipt() {
        assertEquals(11L, readFrom((1..80).map { post(it, if (it == 12) "queued" else "read") }))
        assertEquals(19L, readFrom((1..80).map { post(it, if (it == 20) "pushed" else "read") }))
        // Not further back than 100 posts.
        assertEquals(270L, readFrom((1..300).map { post(it, if (it == 5) "queued" else "read") }))
    }

    @Test fun anOldComputerNeedsAnUpdateInsteadOfSending() {
        val p = post(1, "queued")
        fun state(m: RoomMember) = receiptState(p.receipts[0], p, m, answered = false, working = false)
        assertEquals(ReceiptState.NeedsUpdate, state(member(online = true, old = true)))
        assertEquals(ReceiptState.NeedsUpdate, state(member(online = false, old = true)))
        assertEquals(ReceiptState.Sending, state(member(online = true, old = false)))
        assertEquals(ReceiptState.Kept, state(member(online = false, old = false)))
    }

    @Test fun aSentMessageSaysHowItEnded() {
        fun message(state: String, stage: String) = SentMessage("msg_1", "sam/api-codex", state, stage, "", at)
        assertTrue(message("queued", "cloud").kept)
        assertFalse(message("queued", "computer").kept)
        assertEquals("Expired, so not delivered", message("expired", "cloud").title)
        assertEquals("Refused, so not delivered", message("refused", "computer").title)
        assertEquals("Not delivered", message("failed", "cloud").title)
    }
}
