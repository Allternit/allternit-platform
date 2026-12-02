package com.allternit.feature.shell

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Ready for you (OpenUI channels step 23), mirroring iOS ReadySequenceTests: show rule, queue, seen on finish. Not run here. */
class ReadySequenceTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
    @After fun stop() = scope.cancel()

    private fun item(id: String, ready: Boolean = true, kind: String = "ready_action", approveInline: Boolean? = null, hash: String? = "h-$id") = InboxItem(
        id = id, kind = kind, botId = "b", botName = "Bot", person = null, summary = "s", at = "", primaryAction = "approve", primaryLabel = "Send",
        actions = listOf("approve"), severity = null, attentionKind = null, trust = null, sourceKind = null, text = null, contentHash = hash,
        subkind = null, phone = null, ready = ready, readySeq = 1, card = null, approveInline = approveInline,
    )

    private class Calls {
        val seen = mutableListOf<Int>()
        val approved = mutableListOf<Pair<String, String?>>()
        var glides = mutableListOf<Pair<Boolean, Int>>()
        var approveFailure: String? = null
    }

    private fun model(calls: Calls, inbox: ReadyInbox?) = ReadySequenceModel(
        scope = scope,
        fetch = { inbox },
        markSeen = { calls.seen += it },
        approve = { id, hash -> calls.approved += id to hash; ApproveOutcome(calls.approveFailure) },
        snooze = { null },
        dismiss = { null },
        onGlide = { a, s -> calls.glides += a to s },
    )

    private fun inbox(vararg ids: String, count: Int = ids.size, newest: Int = 5, seen: Int = 0) =
        ReadyInbox(ids.map { item(it) }, ReadyCounts(count, newest, seen))

    @Test fun showRuleNeedsCountAndANewerSeq() {
        assertTrue(ReadyCounts(1, 5, 4).shouldShow)
        assertFalse(ReadyCounts(0, 5, 4).shouldShow)
        assertFalse(ReadyCounts(2, 5, 5).shouldShow)
        assertFalse(ReadySequenceModel.shouldShow(null))
    }

    @Test fun queueKeepsReadyItemsOnly() {
        val q = ReadySequenceModel.queueFrom(listOf(item("a"), item("b", ready = false, kind = "approval"), item("c", ready = false, kind = "ready_action")))
        assertEquals(listOf("a", "c"), q.map { it.id })
    }

    @Test fun seenIsPostedWithNewestSeqWhenTheLastCardIsSkipped() = runBlocking {
        val calls = Calls()
        val m = model(calls, inbox("a", "b"))
        m.load()
        assertEquals(ReadyPhase.Feed, m.phase)
        m.skip()
        assertTrue(calls.seen.isEmpty())
        m.skip()
        assertEquals(listOf(5), calls.seen)
        assertEquals(ReadyPhase.Caught, m.phase)
        assertEquals(2, m.skipped)
    }

    @Test fun answerApprovesWithTheItemHashAndPostsSeenAtTheEnd() = runBlocking {
        val calls = Calls()
        val m = model(calls, inbox("a"))
        m.load()
        m.answer()
        assertEquals(listOf("a" to "h-a"), calls.approved)
        assertEquals(listOf(5), calls.seen)
        assertEquals(1, m.answered)
        assertEquals(0, m.skipped)
    }

    @Test fun aConflictShowsTheReasonAndLeavesTheCardForSkip() = runBlocking {
        val calls = Calls().also { it.approveFailure = "That changed since it was drafted. Skip it for now." }
        val m = model(calls, inbox("a"))
        m.load()
        m.answer()
        assertEquals("That changed since it was drafted. Skip it for now.", m.error)
        assertEquals(ReadyPhase.Feed, m.phase)
        assertTrue(calls.seen.isEmpty())
        m.skip()
        assertNull(m.error)
        assertEquals(listOf(5), calls.seen)
    }

    @Test fun goHomeSkipsTheRestPostsSeenAndGlidesAtOnce() = runBlocking {
        val calls = Calls()
        val m = model(calls, inbox("a", "b", "c"))
        m.load()
        m.skip()
        m.goHome()
        assertEquals(listOf(5), calls.seen)
        assertEquals(ReadyPhase.Home, m.phase)
        assertEquals(listOf(false to 3), calls.glides)
    }

    @Test fun inlineApproveOffBlocksAnswer() = runBlocking {
        val calls = Calls()
        val m = model(calls, ReadyInbox(listOf(item("a", approveInline = false)), ReadyCounts(1, 5, 0)))
        m.load()
        m.answer()
        assertTrue(calls.approved.isEmpty())
    }

    @Test fun anAlreadyShownSeqNeverReturns() = runBlocking {
        val calls = Calls()
        val m = model(calls, inbox("a"))
        m.load()
        m.goHome()
        m.load()
        assertEquals(ReadyPhase.Home, m.phase)
    }

    @Test fun parseReadyReadsCountsAndDerivesMissingOnes() {
        fun obj(s: String) = Json.parseToJsonElement(s) as JsonObject
        val full = ReadyApi.parseReady(obj("""{"items":[{"id":"x","kind":"ready_action","readySeq":3,"card":{"version":1}}],"ready":{"count":1,"newestSeq":3,"seenSeq":2}}"""))!!
        assertEquals(ReadyCounts(1, 3, 2), full.counts)
        assertTrue(full.items.single().isReady)
        val derived = ReadyApi.parseReady(obj("""{"items":[{"id":"x","kind":"ready_action","readySeq":7}]}"""))!!
        assertEquals(ReadyCounts(1, 7, 0), derived.counts)
    }
}
