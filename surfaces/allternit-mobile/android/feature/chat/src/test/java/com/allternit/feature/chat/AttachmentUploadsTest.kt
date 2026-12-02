package com.allternit.feature.chat

import com.allternit.core.api.gen.AttachmentRef
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/** Plan "Phone uploads" step A1: upload on attach, Send reuses. The fake is the network edge (`POST /uploads`). */
class AttachmentUploadsTest {
    /** The server: each request gets the next url; [gate] holds requests open; [failNext] fails that many. */
    private class FakeServer {
        var requests = 0
        var gate: CompletableDeferred<Unit>? = null
        var failNext = 0
        var cancelled = 0

        suspend fun upload(input: ChatAttachmentInput): AttachmentRef {
            requests += 1
            val n = requests
            try {
                gate?.await()
            } catch (c: CancellationException) {
                cancelled += 1
                throw c
            }
            if (failNext > 0) {
                failNext -= 1
                throw IllegalStateException("Couldn't upload ${input.name}. Check the connection and try again.")
            }
            return AttachmentRef(url = "https://uploads.test/$n", mediaType = "image/jpeg", name = input.name)
        }
    }

    private fun photo(id: String) = ChatAttachmentInput(name = "$id.jpg", uri = "content://media/$id", kind = "image", id = id)

    private fun test(body: suspend CoroutineScope.(AttachmentUploads, FakeServer) -> Unit) = runBlocking {
        val server = FakeServer()
        val scope = CoroutineScope(coroutineContext + SupervisorJob())
        try {
            body(AttachmentUploads(scope) { server.upload(it) }, server)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun sendReusesAFinishedUpload() = test { uploads, server ->
        val a = photo("a")
        uploads.stage(a, uploadNow = true)
        yield()
        assertEquals(AttachmentUploadState.Uploaded(AttachmentRef(url = "https://uploads.test/1", mediaType = "image/jpeg", name = "a.jpg")), uploads.states.value["a"])

        val refs = uploads.awaitRefs(listOf(a))
        assertEquals(listOf("https://uploads.test/1"), refs.map { it.url })
        assertEquals(1, server.requests)
    }

    @Test
    fun sendAwaitsTheUploadStillRunning() = test { uploads, server ->
        server.gate = CompletableDeferred()
        val a = photo("a")
        uploads.stage(a, uploadNow = true)
        yield()
        assertEquals(AttachmentUploadState.Uploading, uploads.states.value["a"])

        val send = async { uploads.awaitRefs(listOf(a)) }
        yield()
        assertFalse(send.isCompleted)
        server.gate!!.complete(Unit)

        assertEquals(listOf("https://uploads.test/1"), send.await().map { it.url })
        assertEquals(1, server.requests)
    }

    @Test
    fun failedUploadRetriesFromTheGlyphAndFromSend() = test { uploads, server ->
        server.failNext = 2
        val a = photo("a")
        uploads.stage(a, uploadNow = true)
        yield()
        assertEquals(AttachmentUploadState.Failed("Couldn't upload a.jpg. Check the connection and try again."), uploads.states.value["a"])

        // Retry glyph: fails again, still Failed.
        uploads.retry("a")
        yield()
        assertTrue(uploads.states.value["a"] is AttachmentUploadState.Failed)

        // Send uploads it once more and gets the url.
        assertEquals(listOf("https://uploads.test/3"), uploads.awaitRefs(listOf(a)).map { it.url })
        assertEquals("https://uploads.test/3", (uploads.states.value["a"] as AttachmentUploadState.Uploaded).url)
    }

    @Test
    fun sendFailureThrowsAndKeepsEveryStateForTheComposer() = test { uploads, server ->
        val a = photo("a")
        val b = photo("b")
        uploads.stage(a, uploadNow = true)
        yield()
        server.failNext = 1
        try {
            uploads.awaitRefs(listOf(a, b))
            fail("a failed upload must fail the send")
        } catch (e: IllegalStateException) {
            assertEquals("Couldn't upload b.jpg. Check the connection and try again.", e.message)
        }
        assertEquals("https://uploads.test/1", (uploads.states.value["a"] as AttachmentUploadState.Uploaded).url)
        assertTrue(uploads.states.value["b"] is AttachmentUploadState.Failed)

        // The restored composer sends again: a is reused, only b goes up.
        assertEquals(listOf("https://uploads.test/1", "https://uploads.test/3"), uploads.awaitRefs(listOf(a, b)).map { it.url })
    }

    @Test
    fun removeCancelsTheRunningUpload() = test { uploads, server ->
        server.gate = CompletableDeferred()
        uploads.stage(photo("a"), uploadNow = true)
        yield()
        uploads.remove("a")
        yield()
        yield()

        assertEquals(1, server.cancelled)
        assertFalse("a" in uploads.states.value)
    }

    @Test
    fun removeWhileSendWaitsLeavesTheUploadAlone() = test { uploads, server ->
        server.gate = CompletableDeferred()
        val a = photo("a")
        uploads.stage(a, uploadNow = true)
        yield()
        val send = async { uploads.awaitRefs(listOf(a)) }
        yield()
        uploads.remove("a")
        server.gate!!.complete(Unit)

        assertEquals(listOf("https://uploads.test/1"), send.await().map { it.url })
        assertEquals(0, server.cancelled)
    }

    @Test
    fun directRoutesStayPendingUntilSend() = test { uploads, server ->
        // Decision 4: plan / person models, a Cloud model that may go to cloud-api, on-phone brains,
        // bound threads and phone-only chats do not upload on attach.
        assertFalse(AttachmentUploads.uploadsOnAttach("plan/claude/sonnet", chatOnComputer = true, computerLists = true, boundThread = false, phoneOnlyChat = false))
        assertFalse(AttachmentUploads.uploadsOnAttach("allternit/glm-5.3", chatOnComputer = false, computerLists = null, boundThread = false, phoneOnlyChat = false))
        assertFalse(AttachmentUploads.uploadsOnAttach("ondevice/qwen3-1.7b#q4_k_m", chatOnComputer = false, computerLists = null, boundThread = false, phoneOnlyChat = false))
        assertFalse(AttachmentUploads.uploadsOnAttach("anthropic/claude-sonnet", chatOnComputer = true, computerLists = null, boundThread = true, phoneOnlyChat = false))
        assertFalse(AttachmentUploads.uploadsOnAttach("anthropic/claude-sonnet", chatOnComputer = false, computerLists = null, boundThread = false, phoneOnlyChat = true))
        // A computer model does.
        assertTrue(AttachmentUploads.uploadsOnAttach("anthropic/claude-sonnet", chatOnComputer = false, computerLists = null, boundThread = false, phoneOnlyChat = false))
        assertTrue(AttachmentUploads.uploadsOnAttach("allternit/glm-5.3", chatOnComputer = true, computerLists = false, boundThread = false, phoneOnlyChat = false))

        val a = photo("a")
        uploads.stage(a, uploadNow = false)
        yield()
        assertEquals(AttachmentUploadState.Pending, uploads.states.value["a"])
        assertEquals(0, server.requests)

        // Send to a computer later uploads it then.
        assertEquals(listOf("https://uploads.test/1"), uploads.awaitRefs(listOf(a)).map { it.url })
    }

    @Test
    fun restagingAnUploadedFileKeepsItsUpload() = test { uploads, server ->
        val a = photo("a")
        uploads.stage(a, uploadNow = true)
        yield()
        uploads.stage(a, uploadNow = true)
        yield()
        assertEquals(1, server.requests)
        assertEquals("https://uploads.test/1", (uploads.states.value["a"] as AttachmentUploadState.Uploaded).url)
    }
}
