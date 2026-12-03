package com.allternit.feature.chat

import com.allternit.core.api.gen.AttachmentRef
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** Where one staged composer attachment's upload stands (iOS AttachmentStore, web data-file-uploads). */
sealed interface AttachmentUploadState {
    /** Not started. A direct route (plan / person model, on-phone brain, bound thread) sends no upload on attach. */
    data object Pending : AttachmentUploadState

    /** `POST /uploads` is running. No byte progress: the thumbnail holds the reveal at level 0. */
    data object Uploading : AttachmentUploadState

    /** Uploaded; Send reuses [ref] instead of uploading again. */
    data class Uploaded(val ref: AttachmentRef) : AttachmentUploadState {
        val url: String? get() = ref.url
    }

    /** The upload failed; [message] is plain words for the accessibility label. Retry or Send uploads again. */
    data class Failed(val message: String) : AttachmentUploadState
}

/**
 * Uploads composer attachments when they are attached, so Send only waits for what is still running
 * (plan "Phone uploads", decisions 3–4). One upload per attachment id:
 * - [stage] adds an attachment and, when [stage]'s `uploadNow` is true, starts its upload in [scope].
 * - [remove] drops it and cancels a running upload (no-op while a send is waiting on it).
 * - [retry] starts a failed or pending upload again.
 * - [awaitRefs] is Send: Uploaded → reuse the ref, Uploading → await the same upload, Pending / Failed → upload now.
 *   It throws the first upload error, and every attachment keeps its state so a restored composer shows it.
 *
 * Main-thread only, like the rest of [ChatViewModel]; [upload] may switch threads inside.
 */
class AttachmentUploads(
    private val scope: CoroutineScope,
    private val upload: suspend (ChatAttachmentInput) -> AttachmentRef,
) {
    private class Entry(val input: ChatAttachmentInput) {
        var job: Deferred<Result<AttachmentRef>>? = null
    }

    private val entries = mutableMapOf<String, Entry>()
    /** Attachment id → number of sends waiting on it; [remove] and [forget] leave these alone. */
    private val held = mutableMapOf<String, Int>()
    private val _states = MutableStateFlow<Map<String, AttachmentUploadState>>(emptyMap())

    /** Attachment id → state, for the composer thumbnails and chips. Ids that were never staged are absent. */
    val states: StateFlow<Map<String, AttachmentUploadState>> = _states.asStateFlow()

    /**
     * Adds [input] (state Pending) and starts its upload when [uploadNow]. Staging an id that is already here
     * keeps its state: a composer restored after a failed send must not upload a finished file twice.
     */
    fun stage(input: ChatAttachmentInput, uploadNow: Boolean) {
        val entry = entries[input.id]
        if (entry == null) {
            entries[input.id] = Entry(input)
            setState(input.id, AttachmentUploadState.Pending)
            if (uploadNow) start(input.id)
        } else if (uploadNow && _states.value[input.id] == AttachmentUploadState.Pending) {
            start(input.id)
        }
    }

    /** The person removed the attachment: cancel its upload and forget it. An already uploaded file stays on the server (no delete route). */
    fun remove(id: String) {
        if (id in held) return
        val entry = entries.remove(id) ?: return
        entry.job?.cancel()
        _states.update { it - id }
    }

    /** Retry glyph: upload a Failed (or never started) attachment again. */
    fun retry(id: String) {
        if (id !in entries) return
        when (_states.value[id]) {
            is AttachmentUploadState.Failed, AttachmentUploadState.Pending -> start(id)
            else -> Unit
        }
    }

    /**
     * Send: the refs for [inputs], in order. Starts every Pending / Failed upload (and stages ids it has not
     * seen) before waiting, so they run side by side. Throws the first failure in [inputs] order.
     */
    suspend fun awaitRefs(inputs: List<ChatAttachmentInput>): List<AttachmentRef> {
        val ids = inputs.map { it.id }
        ids.forEach { held[it] = (held[it] ?: 0) + 1 }
        try {
            val jobs = inputs.map { input ->
                entries.getOrPut(input.id) { Entry(input) }
                when (val s = _states.value[input.id]) {
                    is AttachmentUploadState.Uploaded -> CompletableDeferred(Result.success(s.ref))
                    // Uploading → the same running upload; Pending, Failed or unseen → a new one.
                    else -> start(input.id)
                }
            }
            return jobs.map { it.await().getOrThrow() }
        } finally {
            ids.forEach { id ->
                val n = (held[id] ?: 1) - 1
                if (n <= 0) held.remove(id) else held[id] = n
            }
        }
    }

    /** A photo shrunk on the person route (data-URL ref) that now goes to a computer: forget the ref so Send uploads it for real. */
    fun dropDataUrlRefs(inputs: List<ChatAttachmentInput>) {
        for (input in inputs) {
            val s = _states.value[input.id] as? AttachmentUploadState.Uploaded ?: continue
            if (s.url?.startsWith("data:") != true) continue
            entries[input.id]?.job = null
            setState(input.id, AttachmentUploadState.Pending)
        }
    }

    /** After a send took the files: drop their entries without cancelling anything. */
    fun forget(ids: Collection<String>) {
        val drop = ids.filter { it !in held }
        if (drop.isEmpty()) return
        drop.forEach { entries.remove(it) }
        _states.update { it - drop.toSet() }
    }

    /** Cancels every upload and forgets every attachment (the chat is disposed). */
    fun clear() {
        entries.values.forEach { it.job?.cancel() }
        entries.clear()
        held.clear()
        _states.value = emptyMap()
    }

    private fun start(id: String): Deferred<Result<AttachmentRef>> {
        val entry = entries.getValue(id)
        entry.job?.takeIf { it.isActive }?.let { return it }
        setState(id, AttachmentUploadState.Uploading)
        val job = scope.async {
            val result = try {
                Result.success(upload(entry.input))
            } catch (c: CancellationException) {
                throw c
            } catch (t: Throwable) {
                Result.failure(t)
            }
            // A removed (or removed and re-added) attachment does not get this result.
            if (entries[id] === entry) {
                setState(id, result.fold({ AttachmentUploadState.Uploaded(it) }, { AttachmentUploadState.Failed(it.message ?: "The upload failed.") }))
            }
            result
        }
        entry.job = job
        return job
    }

    private fun setState(id: String, state: AttachmentUploadState) {
        _states.update { it + (id to state) }
    }

    companion object {
        /**
         * Whether an attachment uploads the moment it is attached (decision 4). Only a send that goes to a
         * computer through `/uploads` does: a plan / person model (and an Allternit Cloud model that may go
         * to cloud-api) takes no files, an on-phone brain needs no upload, and a bound thread sends the bytes
         * to its computer itself. Those stay Pending; Send handles them as it always has.
         */
        internal fun uploadsOnAttach(
            runtimeModelId: String?,
            chatOnComputer: Boolean,
            computerLists: Boolean?,
            boundThread: Boolean,
            phoneOnlyChat: Boolean,
        ): Boolean {
            if (boundThread || phoneOnlyChat) return false
            if (OnPhoneChat.keyOf(runtimeModelId) != null) return false
            return SendRoutes.route(runtimeModelId, chatOnComputer, computerLists) == SendRoute.Computer
        }
    }
}
