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

    private fun item(
        id: String, ready: Boolean = true, kind: String = "ready_action", approveInline: Boolean? = true, hash: String? = "h-$id",
        answer: String? = null, threadId: String? = null, kernel: InboxItem.ReadyKernel? = null, text: String? = null,
    ) = InboxItem(
        id = id, kind = kind, botId = "b", botName = "Bot", person = null, summary = "s", at = "", primaryAction = "approve", primaryLabel = "Send",
        actions = listOf("approve"), severity = null, attentionKind = null, trust = null, sourceKind = null, text = text, contentHash = hash,
        subkind = null, phone = null, ready = ready, readySeq = 1, card = null, approveInline = approveInline,
        readyAnswer = answer, threadId = threadId, kernel = kernel,
    )

    private class Calls {
        val seen = mutableListOf<Int>()
        val approved = mutableListOf<Pair<String, String?>>()
        var glides = mutableListOf<Pair<Boolean, Int>>()
        var approveFailure: String? = null
        var approveConflict = false
        var approveClosed = false
        val denied = mutableListOf<Pair<String, String?>>()
        val replies = mutableListOf<Pair<String, String>>()
        val resolved = mutableListOf<Pair<String, Boolean>>()
    }

    private fun model(calls: Calls, inbox: ReadyInbox?, fetch: (suspend () -> ReadyInbox?)? = null) = ReadySequenceModel(
        scope = scope,
        fetch = fetch ?: { inbox },
        markSeen = { calls.seen += it },
        approve = { id, hash -> calls.approved += id to hash; ApproveOutcome(calls.approveFailure, conflict = calls.approveConflict, closed = calls.approveClosed) },
        deny = { id, hash -> calls.denied += id to hash; ApproveOutcome(null) },
        reply = { thread, text -> calls.replies += thread to text; null },
        resolve = { id, ok -> calls.resolved += id to ok; null },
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

    private fun obj(s: String) = Json.parseToJsonElement(s) as JsonObject

    @Test fun parseReadyReadsTheServersCounts() {
        val full = ReadyApi.parseReady(obj("""{"items":[{"id":"x","kind":"ready_action","readySeq":3,"card":{"version":1}}],"ready":{"count":1,"newestSeq":3,"seenSeq":2}}"""))!!
        assertEquals(ReadyCounts(1, 3, 2), full.counts)
        assertTrue(full.items.single().isReady)
    }

    @Test fun withoutReadyTheSequenceShowsNothing() {
        // D14: the client never derives counts with seenSeq = 0.
        assertNull(ReadyApi.parseReady(obj("""{"items":[{"id":"x","kind":"ready_action","readySeq":7}]}""")))
    }

    @Test fun v2AnswerReadsReadyAnswer() {
        val r = ReadyApi.parseReady(obj("""{"items":[{"id":"t","kind":"thread","threadId":"th","ready":true,"readySeq":2,"readyAnswer":"reply"}],"ready":{"count":1,"newestSeq":2,"seenSeq":0},"kinds":["thread"]}"""))!!
        assertEquals(ReadyAnswerKind.Reply, r.items.single().answerKind)
        assertEquals("th", r.items.single().threadId)
    }

    @Test fun anAnswerWithoutKindsIsV1AndKeepsTheApproveCard() {
        val r = ReadyApi.parseReady(obj("""{"items":[{"id":"a","kind":"ready_action","readySeq":1,"readyAnswer":"reply"}],"ready":{"count":1,"newestSeq":1,"seenSeq":0}}"""))!!
        assertEquals(ReadyAnswerKind.Approve, r.items.single().answerKind)
    }

    @Test fun anUnknownAnswerOpens() {
        assertEquals(ReadyAnswerKind.Open, item("x", kind = "attention", answer = "later").answerKind)
        assertEquals(ReadyAnswerKind.Open, item("x", kind = "attention").answerKind)
    }

    @Test fun approveAndDenySendTheContentHash() = runBlocking {
        val calls = Calls()
        val m = model(calls, ReadyInbox(listOf(item("a", kind = "held_send", answer = "approve"), item("b", kind = "email_draft", answer = "approve")), ReadyCounts(2, 3, 0)))
        m.load()
        m.answer()
        m.denyCurrent()
        assertEquals(listOf("a" to "h-a"), calls.approved)
        assertEquals(listOf("b" to "h-b"), calls.denied)
        assertEquals(ReadyPhase.Caught, m.phase)
    }

    @Test fun aReplyCardSendsToTheBotThread() = runBlocking {
        val calls = Calls()
        val m = model(calls, ReadyInbox(listOf(item("t", kind = "thread", answer = "reply", threadId = "th-9")), ReadyCounts(1, 2, 0)))
        m.load()
        m.sendReply("  The blue one  ")
        assertEquals(listOf("th-9" to "The blue one"), calls.replies)
        assertEquals(ReadyPhase.Caught, m.phase)
    }

    @Test fun aResolveCardUsesTheKernelRoute() = runBlocking {
        val calls = Calls()
        val k = InboxItem.ReadyKernel("rq1", "Deploy", "deploy", humanOnly = false)
        val m = model(calls, ReadyInbox(listOf(item("k", kind = "kernel_approval", answer = "resolve", kernel = k)), ReadyCounts(1, 2, 0)))
        m.load()
        m.answer()
        assertEquals(listOf("rq1" to true), calls.resolved)
        assertTrue(calls.approved.isEmpty())
    }

    @Test fun anUnclearSendKeepsItsMessageAndIsNeverSentAgain() = runBlocking {
        val calls = Calls().also { it.approveClosed = true; it.approveFailure = "This may have gone out." }
        val m = model(calls, ReadyInbox(listOf(item("a", kind = "held_send", answer = "approve")), ReadyCounts(1, 4, 0)))
        m.load()
        m.answer()
        m.answer()
        assertEquals(1, calls.approved.size)
        assertEquals("This may have gone out.", m.error)
        assertEquals("a", m.item?.id)
    }

    @Test fun aConflictReloadsTheCardInsteadOfFailing() = runBlocking {
        val calls = Calls().also { it.approveConflict = true; it.approveFailure = "That changed since it was drafted. Skip it for now." }
        var fresh = item("a", kind = "held_send", answer = "approve")
        var fetches = 0
        val m = model(calls, null) { fetches += 1; ReadyInbox(listOf(fresh), ReadyCounts(1, 4, 0)) }
        m.load()
        fresh = item("a", kind = "held_send", answer = "approve", text = "New text")
        m.answer()
        assertEquals(ReadyPhase.Feed, m.phase)
        assertEquals("New text", m.item?.text)
        assertEquals(2, fetches)
    }
}
