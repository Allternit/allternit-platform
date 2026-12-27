package com.allternit.feature.chat

import android.content.ContentResolver
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiResult
import com.allternit.core.api.gen.AgentChatMetadata
import com.allternit.core.api.gen.AgentChatRequest
import com.allternit.core.api.gen.AttachmentRef
import com.allternit.core.design.FriendlyErrorMessage
import com.allternit.core.stream.ChatStreamEvent
import java.io.IOException
import java.util.TimeZone
import java.util.UUID
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.Request

/**
 * Parameters for the NEXT session create (iOS SessionContext). Composer-level, so they only
 * affect sessions created after a change.
 */
data class SessionContext(
    val originSurface: String = "chat",
    val sessionMode: String = "regular",
    val agentId: String? = null,
    val agentName: String? = null,
    val agentModeId: String? = null,
    val permissionMode: String? = null,
    /**
     * Harness & Bots 2.0: a plain chat started on another runtime (Claude Code, Codex…) sends the
     * normalized `botBrain` (runtime, mode, harness) as `metadata.botBrain`; null on Allternit.
     */
    val botBrain: JsonObject? = null,
)

/**
 * Why a send could not reach a computer. Never a raw error: the feed shows the compute gate
 * (iOS ComputeGateView / ConnectComputerSheet) with a path to connect, and the draft goes back
 * to the composer.
 */
enum class ComputeGateReason {
    /** No computer is paired, or cloud-api refused for compute (428, compute_required). */
    NoComputer,
    /** Computers exist but none answers. */
    Unreachable,
}

/**
 * The chat's state and actions, a port of iOS ChatViewModel (Features/Chat/ViewModels).
 * Compose state, so the screen recomposes on change; one instance lives with the shell so a
 * running reply survives a trip to the home and back. [dispose] cancels everything.
 */
class ChatViewModel(
    internal val backend: ChatBackend,
    private val contentResolver: ContentResolver,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    var codeHistory by mutableStateOf<Map<String, List<String>>>(emptyMap())
    var quote by mutableStateOf<String?>(null)
    fun showSavedNote(parent: String, text: String) {
        if (parent == currentSessionId) messages = messages + MessageRecord(java.util.UUID.randomUUID().toString(), "user", text)
    }
    var messages by mutableStateOf<List<MessageRecord>>(emptyList())
        private set
    var isStreaming by mutableStateOf(false)
        private set
    /** True only during the first message's session-create; send is disabled meanwhile. */
    var isCreatingSession by mutableStateOf(false)
        private set
    data class VerifiedResult(val id: String, val version: Int, val originSession: String, val activeSession: String)
    private val shownVerifications = mutableSetOf<String>()
    private val verified = kotlinx.coroutines.flow.MutableSharedFlow<VerifiedResult>(extraBufferCapacity = 8)
    val verifiedResults: kotlinx.coroutines.flow.SharedFlow<VerifiedResult> = verified
    var currentSessionId by mutableStateOf<String?>(null)
        private set
    /** Dismissible banner for load/send failures (iOS transientError). */
    var transientError by mutableStateOf<String?>(null)
    /** A failed send's text handed back to the composer (iOS draftToRestore). */
    var draftToRestore by mutableStateOf<String?>(null)
    /** A send came back `no_brain`: the screen opens the model picker. */
    var needsBrainPick by mutableStateOf(false)
    /** Set when a send could not reach a computer: the feed shows the compute gate. */
    var computeGate by mutableStateOf<ComputeGateReason?>(null)
    /** User message id → earlier versions (the "Edited" chip). */
    var editedVersions by mutableStateOf<Map<String, List<MessageBranch>>>(emptyMap())
        private set
    var isLoadingHistory by mutableStateOf(false)
        private set
    /** Called after a session is created or deleted, so the drawer's Recents reload. */
    var onSessionsChanged: () -> Unit = {}

    val guidance = GuidanceStore(backend)
    private var guidanceStartup: Pair<String, String>? = null

    /** New-session navigation only: old server history and pending state are untouched. */
    fun startNewGuidanceSession() {
        if (isStreaming || isCreatingSession) return
        val target = guidance.currentTarget
        val bound = binding
        startNewSession()
        val runtime = bound?.runtimeId ?: target?.runtimeId
        val folder = bound?.folder ?: target?.directory
        if (runtime != null && folder != null) {
            PendingStart.runtimeId = runtime
            PendingStart.deviceName = bound?.deviceName ?: "Computer"
            PendingStart.folder = StartFolderRef.Path(folder)
            PendingStart.chatId = null
            PendingStart.mode = bound?.mode
        }
    }

    /** Runs in the chat's own scope, so closing the sheet does not cancel the choice. */
    fun chooseGuidance(mode: String) {
        val id = currentSessionId
        scope.launch { if (currentSessionId == id) selectGuidance(mode) }
    }

    suspend fun selectGuidance(mode: String) {
        guidanceStartup?.takeIf { it.first == currentSessionId }?.let { guidanceStartup = it.first to mode }
        guidance.select(mode)
    }

    suspend fun refreshGuidance() {
        val id = currentSessionId ?: return
        if (guidance.busy || isLoadingHistory) return
        val bound = binding
        try {
            val target = backend.guidanceTarget(id, bound)
            kotlinx.coroutines.currentCoroutineContext().ensureActive()
            if (currentSessionId == id && binding == bound) guidance.refresh(target)
        } catch (e: CancellationException) { throw e }
        catch (e: Exception) {
            if (currentSessionId == id && binding == bound && !guidance.busy) guidance.unavailable("Guidance unavailable. ${e.message}")
        }
    }

    private suspend fun prepareInitialGuidance(sessionId: String, bound: StartBinding? = binding, runtimeId: String? = null) {
        val pending = guidanceStartup ?: return
        if (pending.first != sessionId) return
        val target = backend.guidanceTarget(sessionId, bound, runtimeId)
        guidance.initialize(target, pending.second)
        guidanceStartup = null
    }

    var sessionContext = SessionContext()

    /**
     * Whether the computer's model catalog lists this id (iOS ModelStore.routesDirect). The shell sets it; null
     * (bots, office) means unknown, and an Allternit Cloud model then goes to cloud-api only when the relay
     * finds no computer.
     */
    var computerListsModel: ((String) -> Boolean)? = null

    /**
     * Start anywhere (step 20): the computer this thread is bound to, from `metadata.startBinding`. Engine
     * threads send every turn to that computer in that folder; terminal threads show the CLI's terminal.
     */
    var binding by mutableStateOf<StartBinding?>(null)
        private set
    /** A send to the picked computer found it asleep/offline: the feed shows the cloud offer again. */
    var asleepSend by mutableStateOf<AsleepSend?>(null)
    /** One key per first send, so a retried start never starts twice (Idempotency-Key). */
    private var startKey: String? = null

    private var streamJob: Job? = null
    private var permissionJob: Job? = null
    private var streamingMessageId: String? = null
    var freeSwitch by mutableStateOf<FreeSwitch?>(null)
        private set
    private var switchAnswer: kotlinx.coroutines.CompletableDeferred<Boolean>? = null

    fun answerFreeSwitch(allow: Boolean) {
        switchAnswer?.complete(allow)
    }

    private suspend fun confirmFreeSwitch(next: FreeSwitch, assistantId: String): Boolean {
        if (streamingMessageId != assistantId || switchAnswer != null) return false
        val pending = kotlinx.coroutines.CompletableDeferred<Boolean>()
        switchAnswer = pending
        freeSwitch = next
        return try { pending.await() && streamingMessageId == assistantId }
        finally { switchAnswer = null; freeSwitch = null }
    }
    private var pendingText = StringBuilder()
    private var pendingReasoning = StringBuilder()
    private var flushJob: Job? = null
    private var requestStartedAt: Long? = null
    private var firstDeltaAt: Long? = null
    private var reloadBranchesAfterStream = false
    private var branches: List<MessageBranch> = emptyList()

    /**
     * The last send, set before its uploads run so the error card's Retry always has the files: [staged] are
     * the composer inputs, [refs] their uploads once all finished (null until then; Retry uploads what is missing).
     */
    private data class LastSent(val text: String, val runtimeModelId: String?, val effort: String?, val staged: List<ChatAttachmentInput>, val refs: List<AttachmentRef>?, val tools: JsonObject?) {
        /** What a resend passes to [startStream]: the finished refs, or the inputs to upload again. */
        val resend: Pair<List<ChatAttachmentInput>, List<AttachmentRef>?> get() = if (refs != null) emptyList<ChatAttachmentInput>() to refs else staged to null
    }
    private var lastSent: LastSent? = null

    // MARK: Composer uploads (plan "Phone uploads": upload on attach, Send reuses)

    private val uploads = AttachmentUploads(scope) { uploadOne(it) }

    /** Composer attachment id → upload state: the composer's thumbnails (H1 while Uploading) and retry glyph read it. */
    val attachmentUploads: StateFlow<Map<String, AttachmentUploadState>> get() = uploads.states

    /** A failed send's attachments handed back to the composer with [draftToRestore]; their upload states are kept. */
    var attachmentsToRestore by mutableStateOf<List<ChatAttachmentInput>?>(null)

    /**
     * The composer attached [input] (with its own id). It uploads now when the send would go to a computer
     * through `/uploads` for [runtimeModelId]; otherwise it stays Pending and Send handles it (decision 4).
     */
    fun stageAttachment(input: ChatAttachmentInput, runtimeModelId: String?) {
        val hasUserMessages = messages.any { it.role == "user" }
        val early = AttachmentUploads.uploadsOnAttach(
            runtimeModelId = runtimeModelId,
            chatOnComputer = (currentSessionId != null && !PlanThreadClient.isThreadId(currentSessionId)) || binding != null,
            computerLists = runtimeModelId?.let { computerListsModel?.invoke(it) },
            boundThread = binding != null || (currentSessionId == null && PendingStart.appliesTo(null, hasUserMessages)),
            phoneOnlyChat = currentSessionId?.startsWith("android-local-") == true,
        )
        uploads.stage(input, uploadNow = early)
    }

    /** The composer's remove (×): cancels its upload. Not for clearing the composer after a send. */
    fun removeAttachment(id: String) = uploads.remove(id)

    /** The failed thumbnail's retry glyph. */
    fun retryAttachment(id: String) = uploads.retry(id)

    val lastAssistantMessageId: String? get() = messages.lastOrNull { it.role == "assistant" }?.id
    val lastUserMessageId: String? get() = messages.lastOrNull { it.role == "user" }?.id

    fun dispose() {
        browserImages?.request?.call?.let { GenerationProgressStore.shared.clear(it) }
        browserImages?.dispose()
        localImages?.deactivate()
        browserImages = null
        uploads.clear()
        scope.cancel()
    }

    internal var browserImages by mutableStateOf<BrowserImageJob?>(null)
        private set
    internal var imageChatVisible by mutableStateOf(false)
    val hasBrowserImageJob: Boolean get() = browserImages?.request != null
    private var imagePoll: Job? = null
    private var imagePersonTurn = false
    private val imageTurns = mutableMapOf<String, String>()

    /** The shell owns this object. Leaving the browser or chat does not dispose the job. */
    fun attachBrowserImages(context: android.content.Context, accountId: String) {
        if (browserImages != null) return
        localImages = LocalImageStore(context, accountId)
        refreshLocalImages()
        val owner = BrowserImageJob(context, accountId)
        browserImages = owner
        imagePoll = scope.launch {
            while (isActive) {
                val sid = currentSessionId
                if (imageChatVisible && owner.foreground && imagePersonTurn && sid != null && !sid.startsWith("android-local-") && owner.request == null) {
                    val response = backend.imageSync("GET")
                    if (response is ApiResult.Ok) {
                        val json = org.json.JSONTokener(response.value.toString()).nextValue()
                        val rows = when (json) {
                            is org.json.JSONArray -> json
                            is org.json.JSONObject -> json.optJSONArray("requests") ?: json.optJSONArray("pending")
                            else -> null
                        }
                        if (rows != null) for (i in 0 until rows.length()) {
                            val request = BrowserImageJob.Request.parse(rows.optJSONObject(i) ?: continue, sid) ?: continue
                            if (offerBrowserImage(request, messages.lastOrNull { m -> m.toolCalls.any { it.id == request.call } }?.id ?: continue)) break
                        }
                    }
                }
                delay(1500)
            }
        }
    }

    private fun sendBrowserImage(input: ChatSendRequest) {
        val owner = browserImages ?: run { transientError = "Open this chat on the phone to make an image."; return }
        if (isStreaming || isCreatingSession || owner.request != null) return
        if (!input.personTurn) return
        if (input.text.isBlank() || input.text.length > 16000) { transientError = "Enter an image prompt of 1–16000 characters."; return }
        if (input.attachments.isNotEmpty()) { transientError = "This browser image action supports a text prompt. Remove attachments first."; draftToRestore = input.text; return }
        isCreatingSession = true
        scope.launch {
            try {
                val sid = currentSessionId ?: ("android-local-" + UUID.randomUUID()).also { currentSessionId = it }
                if (!imageChatVisible) { draftToRestore = input.text; return@launch }
                val id = "android-image-" + UUID.randomUUID().toString()
                val r = BrowserImageJob.Request(id, sid, id, input.text, System.currentTimeMillis() + 600000, false)
                offerBrowserImage(r, null)
            } catch (e: Exception) {
                transientError = e.message ?: "Could not start the image request."
                draftToRestore = input.text
            } finally { isCreatingSession = false }
        }
    }

    private var localImages: LocalImageStore? = null
    internal var savedImageTurns by mutableStateOf<List<org.json.JSONObject>>(emptyList())
        private set
    private val claimedImages = mutableMapOf<String, String>()
    private var claimingImage = false
    private val refusedImages = mutableSetOf<String>()
    private fun refreshLocalImages() { savedImageTurns = localImages?.entries().orEmpty().map { org.json.JSONObject(it.toString()) } }

    private fun offerBrowserImage(r: BrowserImageJob.Request, originalMessage: String?): Boolean {
        val owner = browserImages ?: return false
        if (r.remote && r.id !in claimedImages) {
            val sent = lastImageText
            if (sent == null || !r.prompt.startsWith(sent)) {
                // Device guard: only the text this person sent in Image mode may reach the browser.
                if (r.id !in refusedImages) {
                    refusedImages += r.id
                    scope.launch { backend.imageSync("POST", r.id, "reply", BrowserImageJob.error("invalid_request", "This request does not match what you sent, so it was not run.").toString()) }
                }
                return false
            }
            if (claimingImage) return false
            claimingImage = true
            scope.launch {
                try {
                    val executor = UUID.randomUUID().toString()
                    val claim = backend.imageSync("POST", r.id, "claim", org.json.JSONObject().put("executorId", executor).toString())
                    if (claim is ApiResult.Ok) {
                        claimedImages[r.id] = executor
                        offerBrowserImage(r, originalMessage)
                    }
                } catch (e: CancellationException) { throw e }
                catch (e: Exception) { transientError = "Could not claim this image request. It has not been sent." }
                finally { claimingImage = false }
            }
            return true
        }
        if (localImages?.entries()?.any { it.optString("id") == r.id && it.has("result") } == true) return false
        val messageId = originalMessage ?: UUID.randomUUID().toString()
        imageTurns[r.id] = messageId
        // A relayed turn is stored before offer, including replay/decline errors.
        if (r.remote) try { localImages!!.begin(r, messageId, null, messages) } catch (e: Exception) {
            scope.launch { backend.imageSync("POST", r.id, "reply", BrowserImageJob.error("storage", "Could not save the original turn on this phone.").put("executorId", claimedImages[r.id]).toString()) }
            transientError = "Could not save the image turn on this phone."; return false
        }
        val offered = owner.offer(r, onProgress = { detail ->
            val metadata = com.allternit.core.api.ApiJson.default.parseToJsonElement(org.json.JSONObject().put("progress_detail", detail).toString()) as JsonObject
            GenerationProgressDetail.read(metadata)?.let { GenerationProgressStore.shared.set(r.call, it) }
            if (currentSessionId == r.session) update(messageId) { it.upsertToolCall(ToolCallRecord(r.call, "media_generate", ToolState.Running, metadata = metadata,
                input = buildJsonObject { put("kind", "image"); put("prompt", r.prompt) })).copy(isStreaming = true) }
            if (r.remote) scope.launch {
                val response = backend.imageSync("POST", r.id, "progress", org.json.JSONObject(detail.toString()).put("executorId", claimedImages.getValue(r.id)).toString())
                if (response is ApiResult.HttpError && response.status in listOf(404, 409) && owner.request?.id == r.id) owner.cancel()
            }
        }, onComplete = { result ->
            GenerationProgressStore.shared.clear(r.call)
            // Persist against the captured original native ID, even when another chat is displayed.
            val hasTurn = localImages?.entries()?.any { it.optString("id") == r.id } == true
            val saved = try { if (hasTurn) localImages!!.complete(r.id, result) else result } catch (e: Exception) {
                transientError = "Could not save the image locally. Free storage and keep this chat open."
                BrowserImageJob.error("storage", "Could not save the image locally.")
            }
            refreshLocalImages()
            if (currentSessionId == r.session) {
                val row = savedImageTurns.firstOrNull { it.optString("id") == r.id }
                val finalMessage = row?.let { localImages!!.message(it) }
                if (finalMessage != null) update(messageId) { old -> old.copy(toolCalls = old.toolCalls.filterNot { it.id == r.call } + finalMessage.toolCalls, isStreaming = false) }
                else update(messageId) { it.upsertToolCall(ToolCallRecord(r.call, "media_generate", ToolState.Failed, output = saved.toString(), error = saved.optString("error"))) }
            }
            if (r.remote) scope.launch {
                val reply = backend.imageSync("POST", r.id, "reply", org.json.JSONObject(result.toString()).put("executorId", claimedImages.getValue(r.id)).toString())
                if (reply !is ApiResult.Ok) transientError = "The image is saved on this phone. Its runtime reply could not sync."
            }
            if (r.remote) onSessionsChanged()
        })
        // The person's own Image-mode send is the confirmation; no dialog.
        if (offered) confirmBrowserImage()
        return offered
    }

    internal fun confirmBrowserImage() {
        val owner = browserImages ?: return
        val r = owner.request ?: return
        if (!imageChatVisible || currentSessionId != r.session || owner.confirmed) return
        if (!r.remote) {
            val user = MessageRecord(UUID.randomUUID().toString(), "user", r.prompt)
            val assistant = MessageRecord(imageTurns.getValue(r.id), "assistant", "", isStreaming = true, toolCalls = listOf(ToolCallRecord(r.call, "media_generate", ToolState.Running,
                input = buildJsonObject { put("kind", "image"); put("prompt", r.prompt) })))
            try { localImages!!.begin(r, assistant.id, user.id, messages) } catch (e: Exception) {
                transientError = "Could not save this image turn. Free storage before trying again."; return
            }
            messages = messages + user + assistant
            refreshLocalImages()
        }
        imagePersonTurn = true
        owner.confirm()
    }

    // MARK: Sessions

    /**
     * Standing instructions for a session (iOS ArtifactStudioLauncher.systemPrompt(for:)), read on
     * every send, retry and regenerate. The shell sets it; null sends none.
     */
    var systemPromptFor: ((sessionId: String) -> String?)? = null

    fun startNewSession() {
        imagePersonTurn = false
        stopStreamingInternal(cancelImage = false)
        transientError = null
        computeGate = null
        resetPlanThread()
        messages = emptyList()
        branches = emptyList()
        editedVersions = emptyMap()
        guidance.reset()
        guidanceStartup = null
        currentSessionId = null
        binding = null
        startKey = null
        asleepSend = null
    }

    /** Opens a history chat: `GET agent-sessions/:id/messages`, then its branches. */
    fun loadSession(sessionId: String) {
        if (sessionId == currentSessionId && (messages.isNotEmpty() || isStreaming)) return
        imagePersonTurn = false
        stopStreamingInternal(cancelImage = false)
        transientError = null
        computeGate = null
        guidance.reset()
        guidanceStartup = null
        currentSessionId = sessionId
        binding = null
        messages = emptyList()
        branches = emptyList()
        editedVersions = emptyMap()
        resetPlanThread()
        // A stored no-computer chat (iOS loadPlanThread): its turns come from cloud-api, and it keeps taking new ones.
        if (PlanThreadClient.isThreadId(sessionId)) { loadPlanThread(sessionId); return }
        isLoadingHistory = true
        val local = localImages?.messages(sessionId, browserImages?.request?.call).orEmpty()
        messages = local
        if (sessionId.startsWith("android-local-")) { isLoadingHistory = false; return }
        scope.launch {
            val r = backend.listMessages(sessionId)
            if (currentSessionId != sessionId) return@launch
            isLoadingHistory = false
            when (r) {
                is ApiResult.Ok -> {
                    val history = MessageRecord.history(r.value, sessionContext.originSurface == "code")
                    messages = localImages?.merge(sessionId, history, browserImages?.request?.call) ?: history
                    loadBranches()
                    refreshPermissions()
                    // A thread started on a computer keeps running there (metadata.startBinding).
                    (backend.api.getAgentSession(sessionId) as? ApiResult.Ok)?.value?.let { s ->
                        if (currentSessionId == sessionId) binding = StartBinding.read(s.metadata)
                    }
                    // The conversation lives in the engine session on that computer, not in the agent-session.
                    binding?.takeIf { !it.isTerminal }?.let { b ->
                        BoundEngine.messages(backend, b)?.let { rows ->
                            if (currentSessionId == sessionId) messages = rows.filter { it.second.isNotBlank() && (it.first == "user" || it.first == "assistant") }
                                .mapIndexed { i, (role, text) -> MessageRecord(id = "${b.sessionId}-$i", role = role, content = text) }
                        }
                        refreshPermissions()
                    }
                }
                else -> if (r is ApiResult.HttpError && ChatErrors.isComputeGate(r.status, r.code, r.message)) {
                    computeGate = ComputeGateReason.NoComputer
                } else {
                    transientError = "Couldn't load the conversation: ${describe(r)}"
                }
            }
        }
    }

    /** Save as test case (eval loop): Idle, Saving, Saved(needs a check), or the CONTRACT section 9 failure text. */
    var testCase by mutableStateOf<TestCaseState>(TestCaseState.Idle)
        private set

    fun resetTestCase() { testCase = TestCaseState.Idle }

    fun saveTestCase(good: Boolean, reason: String?, note: String?) {
        val id = currentSessionId ?: return
        if (testCase is TestCaseState.Saving) return
        testCase = TestCaseState.Saving
        scope.launch {
            testCase = when (val r = backend.eval.saveCase(id, good, reason, note)) {
                is EvalOutcome.Ok -> TestCaseState.Saved(r.value.needsCheck)
                is EvalOutcome.Err -> TestCaseState.Failed(r.error.text)
            }
        }
    }

    /** `DELETE agent-sessions/:id`, then a fresh chat (the ⋯ menu's Delete chat). */
    fun deleteCurrentSession(onDone: () -> Unit) {
        val id = currentSessionId ?: return
        if (browserImages?.request?.session == id) browserImages?.cancel()
        if (id.startsWith("android-local-")) { localImages?.delete(id); refreshLocalImages(); startNewSession(); onSessionsChanged(); onDone(); return }
        if (PlanThreadClient.isThreadId(id)) {
            scope.launch {
                if (backend.planThreads.delete(id)) { localImages?.delete(id); refreshLocalImages(); startNewSession(); onSessionsChanged(); onDone() }
                else transientError = "Couldn't delete this chat: Something went wrong on our side. Try again."
            }
            return
        }
        scope.launch {
            when (val r = backend.deleteSession(id)) {
                is ApiResult.Ok -> {
                    startNewSession()
                    onSessionsChanged()
                    onDone()
                }
                else -> transientError = "Couldn't delete this chat: ${describe(r)}"
            }
        }
    }

    // MARK: Sending

    /** The composer's send (iOS sendMessage): optimistic user bubble, then [startStream]. */
    /** Contract B client: runtime sessions for the "To:" chip and bot threads on another runtime. */
    private val runtimeSessionsClient by lazy { com.allternit.feature.chat.runtimes.RuntimeSessionsClient(backend) }

    /**
     * Contract E: a send aimed at a runtime (the composer's "To:" chip, or a bot thread whose runtime is not Allternit)
     * starts or brings back that runtime's session on this chat, sends the text into it, then reloads the transcript so
     * the `runtime_card` anchor appears. A `connect`-state session is not an error: the card shows its connect state.
     * The user's message stays a normal bubble.
     */
    private fun sendToRuntimeSession(runtimeId: String, runtimeName: String?, text: String) {
        if (isCreatingSession) return
        val local = MessageRecord(id = "rt-user-${System.currentTimeMillis()}", role = "user", content = text)
        messages = messages + local
        var localSent = local
        isCreatingSession = true
        scope.launch {
            try {
                val sid = try { ensureSessionId(null) } catch (e: Exception) {
                    messages = messages - local
                    draftToRestore = text
                    transientError = e.message ?: "Something went wrong. Try again."
                    return@launch
                }
                val kind = if (sessionContext.agentId != null) "bot_thread" else "chat"
                when (val r = runtimeSessionsClient.start(runtimeId, com.allternit.feature.chat.runtimes.RuntimeSessionHost(sid, kind))) {
                    is ApiResult.Ok -> {
                        val session = r.value.session
                        // Connect state: the card (after the reload) shows how to connect; nothing is sent.
                        if (session.state != "connect") {
                            val sent = runtimeSessionsClient.send(session.id, text)
                            if (sent !is ApiResult.Ok) {
                                transientError = "Couldn't send to ${runtimeName ?: session.name.ifBlank { "the runtime" }}. Try again."
                                draftToRestore = text
                            } else sent.value.userMessageId?.let { storedId ->
                                // The server stored the message: the bubble takes its id, so the reload never shows it twice.
                                val stored = local.copy(id = storedId)
                                messages = messages.map { if (it.id == local.id) stored else it }
                                localSent = stored
                            }
                        }
                    }
                    else -> {
                        messages = messages - local
                        draftToRestore = text
                        transientError = "Couldn't reach ${runtimeName ?: "the runtime"}. Try again."
                        return@launch
                    }
                }
                // The anchor is written by the server; read the transcript back, keeping the typed bubble if the server did not store it.
                when (val m = backend.listMessages(sid)) {
                    is ApiResult.Ok -> if (currentSessionId == sid) {
                        val rows = MessageRecord.history(m.value, sessionContext.originSurface == "code")
                        messages = if (rows.any { it.id == localSent.id || (it.role == "user" && it.content.trim() == text.trim()) }) rows else rows + localSent
                    }
                    else -> Unit
                }
            } finally {
                isCreatingSession = false
            }
        }
    }

    /**
     * Apps > Runtimes open: starts (or brings back) the runtime's session on this chat with nothing sent, then reads the
     * transcript back so the `runtime_card` anchor shows at once. A `connect`-state session shows its connect card.
     */
    fun openRuntimeCard(runtimeId: String, runtimeName: String?) {
        if (isCreatingSession) return
        isCreatingSession = true
        scope.launch {
            try {
                val sid = try { ensureSessionId(null) } catch (e: Exception) {
                    transientError = e.message ?: "Something went wrong. Try again."
                    return@launch
                }
                val kind = if (sessionContext.agentId != null) "bot_thread" else "chat"
                if (runtimeSessionsClient.start(runtimeId, com.allternit.feature.chat.runtimes.RuntimeSessionHost(sid, kind)) !is ApiResult.Ok) {
                    transientError = "Couldn't reach ${runtimeName ?: "the runtime"}. Try again."
                    return@launch
                }
                val m = backend.listMessages(sid)
                if (m is ApiResult.Ok && currentSessionId == sid) messages = MessageRecord.history(m.value, sessionContext.originSurface == "code")
            } finally {
                isCreatingSession = false
            }
        }
    }

    fun send(request: ChatSendRequest) {
        // Contract E: the chip's target, else a bot thread on a non-Allternit runtime (no @ needed). Plain text only.
        val botRuntime = (sessionContext.botBrain?.get("runtime") as? JsonPrimitive)?.content?.takeIf { it.isNotBlank() && it != "allternit" }
        val target = request.runtimeTargetId ?: botRuntime
        if (target != null && request.attachments.isEmpty() && request.text.isNotBlank() && !isStreaming) {
            sendToRuntimeSession(target, request.runtimeTargetName, request.text.trim())
            return
        }
        request.imagePrompt?.takeIf { request.personTurn }?.let { lastImageText = it }
        if (request.browserImage) { sendBrowserImage(request); return }
        // Image mode: a chat with a runtime sends normally (image_prompt rides along); a phone-only chat
        // (saved locally, or no computer paired) runs the device job directly.
        if (request.agentModeId == "image" && request.personTurn && request.imagePrompt != null && request.attachments.isEmpty()) {
            if (currentSessionId?.startsWith("android-local-") == true) { sendBrowserImage(request); return }
            if (isStreaming || isCreatingSession || browserImages?.request != null) return
            isCreatingSession = true
            scope.launch {
                val pick = try { backend.relay.resolve() } finally { isCreatingSession = false }
                if (pick == RelayPick.NoComputer) sendBrowserImage(request) else sendToRuntime(request)
            }
            return
        }
        sendToRuntime(request)
    }

    /** The last Image-mode text this person sent; a runtime-issued browser-image request must start with it. */
    private var lastImageText: String? = null

    private fun sendToRuntime(request: ChatSendRequest) {
        val trimmed = request.text.trim()
        if (trimmed.isEmpty() || isStreaming || isCreatingSession || browserImages?.request != null) return
        // Product activity: that a message was sent, with the model id. Never the text.
        com.allternit.core.api.ActivityClient.track("chat.sent", *listOfNotNull(com.allternit.core.api.ActivityClient.id(request.runtimeModelId?.substringAfter('/'))?.let { "model_id" to it as Any }, "count" to (1 as Any)).toTypedArray())
        imagePersonTurn = request.personTurn
        val userId = UUID.randomUUID().toString()
        messages = messages + MessageRecord(id = userId, role = "user", content = trimmed, attachmentNames = request.attachments.map { it.name })
        startStream(
            // Open MCP Apps' `ui/update-model-context` rides the stream text only; the bubble shows what was typed.
            text = AppModelContextStore.wrap(enrichedText(trimmed, request.webSearch)),
            runtimeModelId = request.runtimeModelId,
            effort = request.effort,
            tools = toolOptions(request),
            staged = request.attachments,
            preparedRefs = null,
            userMessageId = userId,
            agentModeId = request.agentModeId,
            systemPrompt = request.systemPrompt,
            personTurn = request.personTurn,
            imagePrompt = request.imagePrompt,
            skill = request.skillId?.let { id -> buildJsonObject { put("id", id); request.skillArguments?.let { put("arguments", it) } } },
        )
    }

    /** Error-card Retry: drop the failed reply and re-stream the last text, reusing finished uploads and uploading what is missing. */
    fun retryFailed(assistantId: String, runtimeModelId: String?, effort: String?) {
        val last = lastSent ?: return
        if (isStreaming || isCreatingSession) return
        messages = messages.filterNot { it.id == assistantId }
        val (staged, refs) = last.resend
        startStream(last.text, runtimeModelId ?: last.runtimeModelId, effort ?: last.effort, last.tools, staged, refs, null, null)
    }

    /** Action-bar Retry on the last good reply (iOS regenerateLastResponse). */
    fun regenerate(runtimeModelId: String?, effort: String?) {
        if (isStreaming || isCreatingSession || hasBrowserImageJob) return
        val browserCall = messages.lastOrNull { it.role == "assistant" }?.toolCalls?.lastOrNull { it.browserImageResult != null }
        if (browserCall != null) {
            draftToRestore = browserCall.input?.str("prompt")
            transientError = "Use Image mode to confirm a new request. Check the browser first if the earlier request was interrupted."
            return
        }
        val index = messages.indexOfLast { it.role == "assistant" }
        if (index < 0) return
        val lastUserText = messages.subList(0, index).lastOrNull { it.role == "user" }?.content
        val text = lastSent?.text ?: lastUserText
        if (text.isNullOrEmpty()) return
        val (staged, refs) = lastSent?.takeIf { it.text == text }?.resend ?: (emptyList<ChatAttachmentInput>() to emptyList<AttachmentRef>())
        messages = messages.toMutableList().also { it.removeAt(index) }
        startStream(text, runtimeModelId ?: lastSent?.runtimeModelId, effort ?: lastSent?.effort, lastSent?.tools, staged, refs, null, null)
    }

    /**
     * Edit-resend of the last user message (iOS resendEditedMessage): revert the server
     * conversation to it (`POST .../revert`), cut the feed, send the new text. When the revert
     * can't be done nothing is resent, so the old turn is never duplicated.
     */
    fun resendEdited(messageId: String, request: ChatSendRequest) {
        if (isStreaming || isCreatingSession) return
        val index = messages.indexOfFirst { it.id == messageId }
        if (index < 0) return
        val sessionId = currentSessionId
        // A no-computer chat lives on this phone only: cut the feed back to that message and send the new text (iOS).
        if ((sessionId == null || PlanThreadClient.isThreadId(sessionId)) && binding == null && (PersonModels.isPersonOnly(request.runtimeModelId) || PersonModels.cloudAlias(request.runtimeModelId) != null)) {
            messages = messages.subList(0, index)
            send(request)
            return
        }
        if (sessionId == null) {
            transientError = "Couldn't edit this message: the chat isn't saved yet."
            return
        }
        isCreatingSession = true
        scope.launch {
            val serverId = serverMessageId(messageId, index, sessionId)
            val reverted = serverId?.let { backend.revert(sessionId, it) }
            isCreatingSession = false
            if (serverId == null || reverted !is ApiResult.Ok) {
                val why = when {
                    serverId == null -> "This message hasn't synced yet. Try again in a moment."
                    else -> describe(reverted!!)
                }
                transientError = "Couldn't edit this message: $why Your edit was not sent."
                draftToRestore = request.text
                return@launch
            }
            if (currentSessionId != sessionId) return@launch
            val current = messages.indexOfFirst { it.id == messageId }
            if (current >= 0) messages = messages.subList(0, current)
            reloadBranchesAfterStream = true
            send(request)
        }
    }

    /** A local bubble id → its server id, by position among the transcript's user messages. */
    private suspend fun serverMessageId(messageId: String, localIndex: Int, sessionId: String): String? {
        if (messageId.startsWith("msg_")) return messageId
        val ordinal = messages.subList(0, localIndex).count { it.role == "user" }
        val records = (backend.listMessages(sessionId) as? ApiResult.Ok)?.value ?: return null
        return records.filter { it.role == "user" }.getOrNull(ordinal)?.id
    }

    suspend fun loadBranches() {
        val sessionId = currentSessionId ?: return
        val loaded = backend.branches(sessionId)
        if (currentSessionId != sessionId) return
        branches = loaded
        remapEditedVersions()
    }

    /** Branch rows that name a feed message attach to it; the rest attach to the last user turn. */
    private fun remapEditedVersions() {
        if (branches.isEmpty()) {
            editedVersions = emptyMap()
            return
        }
        val users = messages.filter { it.role == "user" }
        val map = mutableMapOf<String, MutableList<MessageBranch>>()
        branches.filter { it.role == "user" }.forEach { b ->
            val target = users.firstOrNull { it.id == b.messageId }?.id
                ?: users.firstOrNull { u -> (b.createdAt ?: 0L) <= u.createdAt }?.id
                ?: users.lastOrNull()?.id
                ?: return@forEach
            map.getOrPut(target) { mutableListOf() } += b
        }
        editedVersions = map.mapValues { (_, v) -> v.sortedByDescending { it.createdAt ?: 0L } }
    }

    // MARK: Stream

    private fun startStream(
        text: String,
        runtimeModelId: String?,
        effort: String?,
        tools: JsonObject?,
        staged: List<ChatAttachmentInput>,
        preparedRefs: List<AttachmentRef>?,
        userMessageId: String?,
        agentModeId: String?,
        systemPrompt: String? = null,
        personTurn: Boolean = false,
        imagePrompt: String? = null,
        skill: JsonObject? = null,
    ) {
        transientError = null
        draftToRestore = null
        attachmentsToRestore = null
        computeGate = null
        val assistantId = UUID.randomUUID().toString()
        messages = messages + MessageRecord(id = assistantId, role = "assistant", content = "", isStreaming = true)
        isStreaming = true
        streamingMessageId = assistantId
        pendingText = StringBuilder()
        pendingReasoning = StringBuilder()

        streamJob = scope.launch {
            var failed = false
            // A send that fails before anything streams hands its files back to the composer with their uploads.
            var keepStaged = false
            isCreatingSession = currentSessionId == null
            try {
                // No computer needed (iOS startPersonStream): plan models always, Allternit Cloud models when the
                // chat is not on a computer and no computer serves the model. Never throws NoComputer for them.
                val route = SendRoutes.route(runtimeModelId, chatOnComputer = (currentSessionId != null && !PlanThreadClient.isThreadId(currentSessionId)) || binding != null, computerLists = runtimeModelId?.let { computerListsModel?.invoke(it) })
                val direct = route == SendRoute.Person || (route == SendRoute.CheckComputer && backend.relay.resolve().let { it == RelayPick.NoComputer || (it is RelayPick.Failed && it.gate) })
                if (direct && runtimeModelId != null) {
                    isCreatingSession = false
                    runPersonTurn(runtimeModelId, text, hasAttachments = staged.isNotEmpty() || !preparedRefs.isNullOrEmpty(), assistantId)
                    return@launch
                }
                // Set before any upload, so Retry has the files even when an upload fails.
                lastSent = LastSent(text, runtimeModelId, effort, staged, preparedRefs, tools)

                // Gap run GS-D: a brain on this phone (iOS OnDeviceChat) needs no computer and no session.
                OnPhoneChat.keyOf(runtimeModelId)?.let { key ->
                    isCreatingSession = false
                    requestStartedAt = System.currentTimeMillis()
                    firstDeltaAt = null
                    val roles = mutableListOf<String>()
                    val contents = mutableListOf<String>()
                    systemPrompt?.takeIf { it.isNotBlank() }?.let { roles += "system"; contents += it }
                    messages.filter { it.id != assistantId && it.content.isNotBlank() && (it.role == "user" || it.role == "assistant") }
                        .forEach { roles += it.role; contents += it.content }
                    OnPhoneChat.stream(key, roles, contents).collect { event -> apply(event, assistantId) }
                    finishStreaming(assistantId)
                    return@launch
                }
                if (currentSessionId?.startsWith("android-local-") == true) {
                    throw SendException("This chat contains images saved on this phone. Choose Image for another picture, or start a new chat for a computer-backed model.")
                }
                // Start anywhere: the first message with a picked computer starts a session there and
                // binds this thread to it; a bound thread keeps going to the same computer.
                val bound = binding ?: if (currentSessionId == null && PendingStart.appliesTo(null, messages.count { it.role == "user" } > 1)) startOnPicked(text) else null
                if (bound?.isTerminal == true) {
                    // The CLI got the message as its prompt; the thread now shows its terminal (ChatPage).
                    ensureSessionId(agentModeId, bound)
                    isCreatingSession = false
                    binding = bound
                    // A CLI in a terminal takes text only: say so rather than drop the files silently.
                    if (staged.isNotEmpty()) transientError = "${bound.runtime} in a terminal takes text only, so your files weren't sent."
                    update(assistantId) { it.copy(content = "Started ${bound.runtime} in ${bound.folder.trimEnd('/').substringAfterLast('/')} on ${bound.deviceName}.") }
                    finishStreaming(assistantId)
                    return@launch
                }
                if (bound != null) {
                    // An engine-bound thread drives the native session on its computer.
                    // Every prompt follows explicit Guidance initialization through remote-control.
                    val first = binding == null
                    ensureSessionId(agentModeId, bound)
                    binding = bound
                    prepareInitialGuidance(currentSessionId ?: error("Session missing"), bound)
                    isCreatingSession = false
                    requestStartedAt = System.currentTimeMillis()
                    firstDeltaAt = null
                    startPermissionPolling(currentSessionId ?: "")
                    // The start did not run a model turn.
                    val since = if (first) 0 else BoundEngine.messages(backend, bound)?.size ?: 0
                    run {
                        val files = staged.map { a ->
                            val (bytes, mediaType) = withContext(Dispatchers.IO) { readAttachment(a) } ?: throw SendException(uploadFailed(a.name))
                            if (bytes.size > BoundEngine.MAX_FILE_BYTES) throw SendException("${a.name} is too big to send to ${bound.deviceName} (10 MB at most).")
                            BoundEngine.FilePart(mediaType, "data:$mediaType;base64," + android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP), a.name)
                        }
                        BoundEngine.send(backend, bound, strippedText(text), files)?.let { throw SendException(it) }
                    }
                    BoundEngine.follow(backend, bound, since, onText = { t -> update(assistantId) { it.copy(content = t) } }, onAsk = { refreshPermissions() })
                    refreshPermissions()
                    finishStreaming(assistantId)
                    return@launch
                }
                // Upload what is not uploaded yet (most files started on attach). A failed upload fails the
                // send: never drop the files and send a text-only message the person didn't ask for.
                val refs = preparedRefs ?: uploads.awaitRefs(staged)
                lastSent = LastSent(text, runtimeModelId, effort, staged, refs, tools)
                // Find the computer before creating the session, so a no-computer send leaves
                // no empty chat behind.
                val runtimeId = when (val pick = backend.relay.resolve()) {
                    is RelayPick.Computer -> pick.runtimeId
                    RelayPick.NoComputer -> throw GateException(ComputeGateReason.NoComputer)
                    RelayPick.Unreachable -> throw GateException(ComputeGateReason.Unreachable)
                    is RelayPick.Failed -> if (pick.gate) throw GateException(ComputeGateReason.NoComputer) else throw SendException(pick.message)
                }
                val sessionId = ensureSessionId(agentModeId)
                prepareInitialGuidance(sessionId, runtimeId = runtimeId)
                isCreatingSession = false
                requestStartedAt = System.currentTimeMillis()
                firstDeltaAt = null
                startPermissionPolling(sessionId)

                val body = AgentChatRequest(
                    chatId = sessionId,
                    message = text,
                    agentId = sessionContext.agentId,
                    // iOS ChatViewModel: the turn's own instructions, else the session's standing
                    // ones (a studio session's artifact note), blank → none.
                    systemPrompt = (systemPrompt ?: systemPromptFor?.invoke(sessionId))?.takeIf { it.isNotBlank() },
                    runtimeModelId = runtimeModelId,
                    effort = effort,
                    attachments = refs.ifEmpty { null },
                    metadata = AgentChatMetadata(
                        tools = tools,
                        formFactor = "phone",
                        timeZone = TimeZone.getDefault().id,
                        screenContext = "available",
                        answerCards = "widgets",
                    ),
                )
                failed = runStream(runtimeId, body, assistantId, personTurn, imagePrompt, skill)
                finishStreaming(assistantId)
                if (!failed && sessionContext.originSurface == "code") {
                    val previous = messages.takeWhile { it.id != assistantId }.asReversed()
                    val oldBrain = previous.firstNotNullOfOrNull { it.codeBrain }
                    val oldRuntime = previous.firstNotNullOfOrNull { it.codeRuntime }
                    val runtime = binding?.runtime ?: "allternit"
                    val changes = buildList {
                        if (!runtimeModelId.isNullOrBlank() && oldBrain != null && oldBrain != runtimeModelId)
                            add("Brain · $oldBrain → $runtimeModelId")
                        if (oldRuntime != null && oldRuntime != runtime) add("Runtime · $oldRuntime → $runtime")
                    }
                    messages = messages.map { if (it.id == assistantId) it.copy(codeBrain = runtimeModelId,
                        codeRuntime = runtime, codeTransition = changes.takeIf { it.isNotEmpty() }?.joinToString(" · ")) else it }
                }
            } catch (e: CancellationException) {
                isCreatingSession = false
                flushPending()
                throw e
            } catch (e: Throwable) {
                isCreatingSession = false
                failed = true
                if (isPristine(assistantId)) {
                    // Nothing streamed back: roll back the optimistic pair, hand the draft back,
                    // and say why once.
                    messages = messages.filterNot { it.id == assistantId || it.id == userMessageId }
                    if (userMessageId != null) {
                        draftToRestore = strippedText(text)
                        if (staged.isNotEmpty()) {
                            attachmentsToRestore = staged
                            keepStaged = true
                        }
                    }
                    when (e) {
                        is GateException -> computeGate = e.reason
                        is NoBrainException -> {
                            transientError = ChatError.NO_BRAIN_MESSAGE
                            needsBrainPick = true
                        }
                        else -> transientError = "Couldn't send the message: ${e.message?.let { FriendlyErrorMessage.from(it) } ?: "Something went wrong. Try again."}"
                    }
                    finishStreaming(assistantId)
                } else {
                    flushPending()
                    update(assistantId) { it.copy(error = ChatError.connectionInterrupted(e.message ?: "The connection dropped.")) }
                    finishStreaming(assistantId)
                }
            } finally {
                // The send took the files (Retry keeps them in lastSent): drop their upload entries, unless
                // they go back to the composer, which shows their kept states.
                if (!keepStaged && staged.isNotEmpty()) uploads.forget(staged.map { it.id })
            }
        }
    }

    /**
     * One no-computer turn to cloud-api (iOS startPersonStream): history replayed, no session, no attachments.
     * A refusal lands under the reply in plain words; a 402 card opens Cloud credits ([ChatScreen]).
     * Network failures go to [startStream]'s catch like any send.
     */
    private suspend fun runPersonTurn(modelId: String, text: String, hasAttachments: Boolean, assistantId: String) {
        val vendor = PersonModels.vendorName(modelId)
        lastSent = LastSent(text, modelId, null, emptyList(), emptyList(), null)
        requestStartedAt = System.currentTimeMillis()
        firstDeltaAt = null
        try {
            if (hasAttachments) throw PersonChatRefusal("text_only", null, vendor)
            if (PlanThreadClient.isStored(modelId)) savePlanTurn("user", strippedText(text), modelId)
            // No tools here: the web search / research markers mean nothing to the vendor.
            val history = PersonChatClient.history(messages.filter { it.id != assistantId }, strippedText(text))
            val computer = BrowserComputerRegistry.executor
            val brain = Companion.browserToolBrain(modelId)
            if (!modelId.startsWith("free-key/") && computer != null && brain != null) {
                runBrowserComputerTurn(computer, brain, modelId, history, assistantId)
            } else {
                var target = modelId
                var revision: String? = null
                val attempted = mutableSetOf<String>()
                var started = false
                while (true) {
                    attempted += target
                    try {
                        backend.personChat.stream(target, history, freeRevision = revision).collect { e ->
                            if (e is PersonChatEvent.Delta) {
                                started = true
                                apply(ChatStreamEvent.TextDelta(null, null, e.text), assistantId)
                            }
                        }
                        break
                    } catch (r: PersonChatRefusal) {
                        val next = r.suggestion ?: throw r
                        if (!target.startsWith("free-key/") || started || attempted.size >= 3 ||
                            next.model in attempted || !confirmFreeSwitch(next, assistantId)) throw r
                        target = next.model
                        revision = next.revision
                    }
                }
            }
        } catch (r: PersonChatRefusal) {
            flushPending()
            update(assistantId) { it.copy(error = r.card()) }
        }
        finishStreaming(assistantId)
        // The finished reply joins the stored chat (iOS startPersonStream); a refused or stopped turn stores nothing.
        if (PlanThreadClient.isStored(modelId)) {
            messages.firstOrNull { it.id == assistantId }?.takeIf { it.error == null && it.content.isNotEmpty() }
                ?.let { savePlanTurn("assistant", it.content, modelId) }
        }
    }

    // MARK: Plan chat store (iOS ChatViewModel, contract 9.10)

    private var planThreadId: String? = null
    /** Set by any store failure: the rest of this chat stays on this phone. */
    private var planStoreOff = false
    private var planSyncTail: Job? = null

    private fun resetPlanThread() {
        planThreadId = null
        planStoreOff = false
        planSyncTail = null
    }

    /**
     * Saves one turn to the store in order: the first one creates the thread. Any failure drops this chat to
     * phone-only, silently (iOS savePlanTurn).
     */
    private fun savePlanTurn(role: String, content: String, model: String) {
        if (planStoreOff) return
        val previous = planSyncTail
        planSyncTail = scope.launch {
            previous?.join()
            if (planStoreOff) return@launch
            val message = PlanThreadMessage(role, content, model)
            val id = planThreadId
            if (id != null) {
                if (backend.planThreads.append(id, listOf(message)) == null) planStoreOff = true
            } else {
                val thread = backend.planThreads.create(model, PlanThreadClient.titleFor(content), listOf(message))
                if (thread == null) planStoreOff = true else { planThreadId = thread.id; onSessionsChanged() }
            }
        }
    }

    /** Opens a stored plan chat; the thread keeps taking new turns (iOS loadPlanThread). */
    private fun loadPlanThread(id: String) {
        isLoadingHistory = true
        scope.launch {
            val detail = backend.planThreads.get(id)
            if (currentSessionId != id) return@launch
            isLoadingHistory = false
            if (detail == null) { transientError = "Couldn't load the conversation: Something went wrong on our side. Try again."; return@launch }
            messages = detail.messages.mapIndexed { i, m -> MessageRecord(id = "$id-$i", role = m.role, content = m.content) }
            planThreadId = id
        }
    }

    /**
     * One send with the browser computer attached (iOS runBrowserComputerTurn, contract 7). Tool steps land in the
     * message's tool calls, the same rows the rest of the chat draws.
     */
    private suspend fun runBrowserComputerTurn(computer: BrowserComputerExecutor, brain: BrowserToolBrain, model: String, history: List<JsonObject>, assistantId: String) {
        val callbacks = BrowserToolLoopCallbacks(
            onChunk = { apply(ChatStreamEvent.TextDelta(null, null, it), assistantId) },
            onToolCall = { id, name, input ->
                val title = input["command"] ?: input["path"] ?: name
                update(assistantId) {
                    it.upsertToolCall(ToolCallRecord(id, name, ToolState.Running, title = title, input = JsonObject(input.mapValues { (_, v) -> JsonPrimitive(v) }), startedAt = System.currentTimeMillis()))
                }
            },
            onToolResult = { id, name, result ->
                apply(ChatStreamEvent.ToolResult(id, name, JsonObject(mapOf("output" to JsonPrimitive(result)))), assistantId)
            },
            onToolError = { id, name, error -> apply(ChatStreamEvent.ToolError(id, name, error), assistantId) },
        )
        BrowserToolLoop.run(brain, history, computer, { request ->
            var calls = emptyList<PersonToolCall>()
            backend.personChat.stream(model, request.messages, request.tools, request.toolChoiceNone).collect { e ->
                when (e) {
                    is PersonChatEvent.Delta -> request.onDelta(e.text)
                    is PersonChatEvent.ToolCalls -> calls = e.calls
                    PersonChatEvent.Done -> {}
                }
            }
            BrowserToolResponse(calls.map { BrowserToolCall(it.id, it.name, it.arguments) })
        }, callbacks)
    }

    private class GateException(val reason: ComputeGateReason) : Exception()
    private class NoBrainException : Exception(ChatError.NO_BRAIN_MESSAGE)
    private class SendException(message: String) : Exception(message)

    /**
     * Collects one relayed stream. Waits out a waking cloud computer (503 `runtime_warming`,
     * up to 120 s, iOS RuntimeRelayClient.wakeTimeout) as long as nothing has arrived yet.
     * Returns true when the reply failed (error frame / finish "error").
     */
    private suspend fun runStream(runtimeId: String, body: AgentChatRequest, assistantId: String, personTurn: Boolean, imagePrompt: String? = null, skill: JsonObject? = null): Boolean {
        val deadline = System.currentTimeMillis() + 120_000
        while (true) {
            var failedFrame = false
            var transport: ChatStreamEvent.Failed? = null
            backend.streamTurn(runtimeId, body, personTurn && browserImages?.foreground == true, imagePrompt?.takeIf { personTurn && browserImages?.foreground == true }, skill).collect { event ->
                if (event is ChatStreamEvent.Failed) transport = event else if (apply(event, assistantId)) failedFrame = true
            }
            val t = transport ?: run {
                backend.relay.markReachable(runtimeId)
                return failedFrame
            }
            when {
                t.status == 503 && t.code == "runtime_warming" && isPristine(assistantId) && System.currentTimeMillis() < deadline -> {
                    delay(3_000)
                    continue
                }
                t.status == 503 && (t.code == "runtime_offline" || t.code == "runtime_unavailable" || t.code == "runtime_warming") -> {
                    backend.relay.markUnreachable(runtimeId)
                    throw GateException(ComputeGateReason.Unreachable)
                }
                ChatErrors.isComputeGate(t.status, t.code, t.message) -> throw GateException(ComputeGateReason.NoComputer)
                t.status == 409 && t.code == "no_brain" -> throw NoBrainException()
                t.status == null -> throw IOException(t.message ?: "Could not connect to the server. Check your connection and try again.")
                else -> throw SendException(t.message ?: t.status?.let { ChatErrors.statusSentence(it) } ?: "Something went wrong. Try again.")
            }
        }
    }

    /** `model_switch` frames of a Code terminal session; [TerminalBrainSwitch] reads them. */
    val modelSwitches = kotlinx.coroutines.flow.MutableSharedFlow<ChatStreamEvent.ModelSwitch>(extraBufferCapacity = 16)

    /** Applies one frame to the streaming reply (iOS apply). True when the reply failed. */
    private fun apply(event: ChatStreamEvent, id: String): Boolean {
        when (event) {
            is ChatStreamEvent.TextDelta -> {
                if (firstDeltaAt == null) firstDeltaAt = System.currentTimeMillis()
                pendingText.append(event.text)
                scheduleFlush()
            }
            is ChatStreamEvent.ThinkingDelta -> {
                pendingReasoning.append(event.text)
                scheduleFlush()
            }
            is ChatStreamEvent.ToolCall -> update(id) {
                it.copy(toolStatus = ToolStatus(event.toolName, event.toolName, ToolState.Running, System.currentTimeMillis()))
                    .upsertToolCall(ToolCallRecord(event.toolCallId, event.toolName, ToolState.Running, startedAt = System.currentTimeMillis()))
            }
            is ChatStreamEvent.ToolProgress -> {
                // A running tool's live report: the call stays running and keeps the newest metadata.
                update(id) { it.upsertToolCall(ToolCallRecord(event.toolCallId, event.toolName, ToolState.Running, jobRef = event.jobRef, title = event.note, metadata = event.metadata, startedAt = System.currentTimeMillis())) }
                syncProgress(id)
            }
            is ChatStreamEvent.ToolResult -> update(id) { m ->
                val f = event.frame
                if (event.toolName == "verify" && event.toolCallId.isNotBlank() && m.isStreaming) {
                    val report = f.obj("verifiedReport")
                    val certificate = report?.str("certificateId")
                    val ref = report?.obj("library")
                    val target = ref?.str("id")
                    val version = (ref?.get("version") as? JsonPrimitive)?.content?.toIntOrNull()
                    val origin = ref?.str("sessionId")
                    val active = currentSessionId
                    if (active != null && !origin.isNullOrBlank() && version != null && version > 0 &&
                        target != null && target.matches(Regex("art_[a-zA-Z0-9_-]{1,100}")) &&
                        certificate != null && certificate.matches(Regex("vrf_[0-9]+_[a-z0-9]+")) &&
                        shownVerifications.add("$active/$certificate")) {
                        verified.tryEmit(VerifiedResult(target, version, origin, active))
                    }
                }
                val call = ToolCallRecord(
                    id = event.toolCallId,
                    toolName = event.toolName,
                    state = ToolState.Done,
                    title = f.str("title"),
                    output = (f["output"] ?: f["result"])?.asText(),
                    input = f.obj("input"),
                    metadata = f.obj("metadata"),
                    files = f["files"],
                    run = f.obj("run"),
                    finishedAt = System.currentTimeMillis(),
                )
                val status = m.toolStatus?.let { s -> s.copy(state = ToolState.Done, elapsedMs = s.startedAt?.let { System.currentTimeMillis() - it }) }
                m.upsertToolCall(call).copy(toolStatus = status)
            }.also { syncProgress(id) }
            is ChatStreamEvent.ToolError -> update(id) { m ->
                val name = event.toolName ?: m.toolStatus?.toolName ?: "Tool"
                val status = m.toolStatus?.let { s ->
                    s.copy(state = ToolState.Failed, text = event.error, elapsedMs = s.startedAt?.let { System.currentTimeMillis() - it })
                }
                m.upsertToolCall(ToolCallRecord(event.toolCallId, name, ToolState.Failed, error = event.error, finishedAt = System.currentTimeMillis()))
                    .copy(toolStatus = status)
            }.also { syncProgress(id) }
            is ChatStreamEvent.Artifact -> update(id) {
                // An engine picture or GIF (`tool-call://<callID>`) belongs inside that call's card, not in a chip.
                it.attachToolImage(event.sourceUri, event.url, event.mimeType) ?: it.copy(artifacts = it.artifacts + ArtifactRecord(event.artifactId, event.kind, event.title, event.url, event.content))
            }
            is ChatStreamEvent.Finish -> {
                val refs = MemoryRef.parseAll(event.memoryRefs)
                if (refs.isNotEmpty()) update(id) { it.copy(memoryRefs = refs) }
                if (event.status != "error") return false
                flushPending()
                val raw = event.error ?: "The generation failed."
                // A typed error frame already drew its card: one error per turn, never two.
                update(id) { if (it.error?.typed != null) it else it.copy(error = ChatError(event.errorName, event.errorMessage, raw)) }
                return true
            }
            is ChatStreamEvent.StreamError -> {
                flushPending()
                val name = if (event.message == ChatError.NO_BRAIN_MESSAGE) ChatError.NO_BRAIN else null
                val typed = if (event.code != null || event.resetAtMs != null) {
                    ChatErrorInfo.make(event.message, event.code, resetAtMs = event.resetAtMs)
                } else null
                update(id) { it.copy(error = ChatError(name, event.message, event.message, typed)) }
                return true
            }
            is ChatStreamEvent.Question -> {
                val ask = parseQuestion(event.request) ?: return false
                update(id) { m -> if (m.questions.any { it.id == ask.id }) m else m.copy(questions = m.questions + ask) }
            }
            is ChatStreamEvent.QuestionClosed -> closeQuestion(event.requestId)
            is ChatStreamEvent.McpTask -> McpTaskPart.from(event.part)?.let { part ->
                McpTasksStore.apply(part)
                update(id) { m -> if (part.taskId in m.mcpTaskIds) m else m.copy(mcpTaskIds = m.mcpTaskIds + part.taskId) }
            }
            is ChatStreamEvent.McpElicitation -> McpElicitationPart.from(event.part)?.let { part ->
                McpTasksStore.apply(part)
                update(id) { m -> if (part.id in m.mcpFormIds) m else m.copy(mcpFormIds = m.mcpFormIds + part.id) }
            }
            is ChatStreamEvent.McpElicitationResolved -> McpTasksStore.markResolved(event.requestId, event.action ?: "resolved")
            is ChatStreamEvent.ModelSwitch -> modelSwitches.tryEmit(event)
            is ChatStreamEvent.MessageStart, ChatStreamEvent.Done, is ChatStreamEvent.Failed -> Unit
        }
        return false
    }

    /** The Stop button: cancel locally and abort the server-side run (`POST .../abort`). */
    /** iOS appendVoiceSummary: the "Voice chat ended · Ns" card after a voice session. */
    fun appendVoiceSummary(durationSeconds: Int) {
        messages = messages + MessageRecord(
            id = java.util.UUID.randomUUID().toString(),
            role = "system",
            content = "",
            voiceSummary = com.allternit.feature.chat.voice.VoiceSummary(durationSeconds),
        )
    }

    fun stopStreaming() = stopStreamingInternal(cancelImage = true)

    private fun stopStreamingInternal(cancelImage: Boolean) {
        if (cancelImage) browserImages?.cancel()
        val sessionId = currentSessionId
        val wasStreaming = isStreaming
        streamJob?.cancel()
        streamJob = null
        flushPending()
        streamingMessageId?.let { id -> update(id) { it.copy(isStreaming = false) } }
        isStreaming = false
        isCreatingSession = false
        streamingMessageId = null
        val bound = binding?.takeIf { !it.isTerminal }
        if (wasStreaming && bound != null) {
            // Stop on a bound engine thread aborts the session on its own computer.
            scope.launch { BoundEngine.abort(backend, bound) }
            scope.launch {
                delay(1_500)
                if (currentSessionId == sessionId) refreshPermissions()
            }
        } else if (wasStreaming && sessionId != null && !PlanThreadClient.isThreadId(sessionId)) {
            scope.launch { backend.abort(sessionId) }
            scope.launch {
                delay(1_500)
                if (currentSessionId == sessionId) refreshPermissions()
            }
        }
    }

    /**
     * Starts the picked computer's session for the first message (`POST /api/v1/session-start` through the
     * relay to THAT computer). Gizzi (`allternit`) is an engine session the chat drives; any other CLI is a
     * pane terminal that gets [text] as its prompt. Null when no computer is picked (today's path).
     */
    private suspend fun startOnPicked(text: String): StartBinding? {
        val runtimeId = PendingStart.runtimeId ?: return null
        val deviceName = PendingStart.deviceName ?: "your computer"
        val runtime = contractRuntime((sessionContext.botBrain?.get("runtime") as? JsonPrimitive)?.content ?: "allternit")
        asleepSend = null
        val folder = PendingStart.folder ?: run {
            val opts = PendingStart.options ?: (SessionStartClient.options(backend, runtimeId) as? StartResult.Ok)?.value
            opts?.folders?.firstOrNull()?.let { StartFolderRef.Path(it.path) }
        } ?: throw SendException(
            if (PendingStart.asleep) asleepLine(deviceName) else "Pick a folder on $deviceName first: + › Folder.",
        )
        val picked = PendingStart.mode
        val origin = StartOrigin(surface = "android", deviceName = android.os.Build.MODEL ?: "Android phone", depth = 0)
        val key = startKey ?: UUID.randomUUID().toString().also { startKey = it }
        val request = StartRequest(folder = folder, runtime = runtime, mode = picked, // Native startup applies Guidance before remote-control receives the prompt.
            prompt = if (runtime == "allternit") null else strippedText(text), origin = origin)
        val binding = when (val r = SessionStartClient.start(backend, runtimeId, request, key)) {
            is StartResult.Ok -> when (val v = r.value) {
                is StartResponse.Engine -> StartBinding(runtimeId, deviceName, v.directory.ifEmpty { (folder as? StartFolderRef.Path)?.path.orEmpty() }, runtime,
                    picked ?: PendingStart.defaultMode ?: StartMode.Default, "engine", sessionId = v.sessionId, origin = origin)
                is StartResponse.Terminal -> StartBinding(runtimeId, deviceName, v.cwd, v.agent.ifEmpty { runtime },
                    picked ?: PendingStart.defaultMode ?: StartMode.Default, "terminal", terminalId = v.terminalId, origin = origin)
            }
            is StartResult.Refused -> throw SendException(r.error.sentence)
            is StartResult.Unreachable -> {
                // Asleep or offline: the plain line, and the cloud offer again in the feed.
                asleepSend = AsleepSend(runtimeId, deviceName, folder)
                throw SendException(asleepLine(deviceName))
            }
        }
        startKey = null
        PendingStart.clear()
        return binding
    }

    /** "Pick it anyway" on an asleep computer: a plain line, and the cloud offer is one tap away again. */
    private fun asleepLine(name: String) =
        "$name is asleep, so the session didn't start. Open + › Computer to use a cloud computer, or wake $name and send again."

    private suspend fun ensureSessionId(agentModeId: String?, bound: StartBinding? = null): String {
        currentSessionId?.let { return it }
        val ctx = sessionContext
        val extra = bound?.let { b ->
            buildJsonObject {
                put(StartBinding.KEY, b.toJson())
                b.sessionId?.let { put("gizziSessionId", it) }
            }
        }
        val name = when (ctx.originSurface) {
            "cowork" -> "New Cowork"
            "code" -> "New Code Thread"
            else -> "New Chat"
        }
        return when (val r = backend.createSession(name, ctx.originSurface, ctx.agentId, ctx.agentName, agentModeId ?: ctx.agentModeId, bound?.mode?.id ?: PendingStart.mode?.id ?: ctx.permissionMode, ctx.sessionMode, botBrain = ctx.botBrain, extraMetadata = extra)) {
            is ApiResult.Ok -> {
                currentSessionId = r.value.id
                if (bound?.isTerminal != true && GuidanceDraft.isExplicit) guidanceStartup = r.value.id to GuidanceDraft.mode
                // The + sheet's Permission pick was for this chat only.
                PendingStart.mode = null
                onSessionsChanged()
                r.value.id
            }
            is ApiResult.HttpError -> if (ChatErrors.isComputeGate(r.status, r.code, r.message)) {
                throw GateException(ComputeGateReason.NoComputer)
            } else {
                throw SendException(r.message ?: ChatErrors.statusSentence(r.status) ?: "Something went wrong. Try again.")
            }
            is ApiResult.Network -> throw IOException("Could not connect to the server. Check your connection and try again.")
            is ApiResult.Decode -> throw SendException("Something went wrong. Try again.")
        }
    }

    // MARK: Attachments (iOS StagedAttachment → POST /uploads)

    private suspend fun uploadOne(a: ChatAttachmentInput): AttachmentRef {
        val (bytes, mediaType) = withContext(Dispatchers.IO) { readAttachment(a) } ?: throw SendException(uploadFailed(a.name))
        return when (val r = backend.upload(a.name, mediaType, bytes)) {
            is ApiResult.Ok -> AttachmentRef(url = r.value, mediaType = mediaType, name = a.name)
            else -> throw SendException(uploadFailed(a.name))
        }
    }

    private fun uploadFailed(name: String) = "Couldn't upload $name. Check the connection and try again."

    /** Bytes + media type: camera JPEG, a content Uri, or a GitHub file's raw text. */
    private fun readAttachment(a: ChatAttachmentInput): Pair<ByteArray, String>? {
        a.bytes?.let { return it to (a.mediaType ?: "application/octet-stream") }
        val uri = a.uri ?: return null
        if (a.kind == "github") {
            val raw = githubRawUrl(uri) ?: return null
            return runCatching {
                backend.publicHttp.newCall(Request.Builder().url(raw).build()).execute().use { resp ->
                    if (!resp.isSuccessful) return null
                    val bytes = resp.body?.bytes() ?: return null
                    bytes to "text/plain"
                }
            }.getOrNull()
        }
        val parsed = Uri.parse(uri)
        val type = contentResolver.getType(parsed)
            ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(a.name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"
        val bytes = runCatching { contentResolver.openInputStream(parsed)?.use { it.readBytes() } }.getOrNull() ?: return null
        return bytes to type
    }

    /** `github.com/o/r/blob/ref/path` → `raw.githubusercontent.com/o/r/ref/path` (iOS githubField). */
    private fun githubRawUrl(url: String): String? {
        val u = url.trim()
        if (u.startsWith("https://raw.githubusercontent.com/")) return u
        val m = Regex("""^https://github\.com/([^/]+)/([^/]+)/blob/(.+)$""").find(u) ?: return null
        return "https://raw.githubusercontent.com/${m.groupValues[1]}/${m.groupValues[2]}/${m.groupValues[3]}"
    }

    // MARK: Asks

    /**
     * Permission asks are polled (iOS AgentAskStore.refresh, `GET permissions?sessionId=`):
     * the chat frame decoder never produces them. iOS polls only after a reply finishes; the
     * agent waits on the ask mid-stream, so Android also polls every 4 s while a reply runs.
     */
    private fun startPermissionPolling(sessionId: String) {
        permissionJob?.cancel()
        permissionJob = scope.launch {
            while (isActive && isStreaming && currentSessionId == sessionId) {
                delay(4_000)
                if (isStreaming && currentSessionId == sessionId) refreshPermissions()
            }
        }
    }

    suspend fun refreshPermissions() {
        val sessionId = currentSessionId ?: return
        val bound = binding?.takeIf { !it.isTerminal }
        val asks = if (bound != null) BoundEngine.permissions(backend, bound) else backend.listPermissions(sessionId)
        if (currentSessionId != sessionId) return
        val target = lastAssistantMessageId ?: return
        val open = asks.associateBy { it.id }
        messages = messages.map { m ->
            val kept = m.permissions.filter { it.answered != null || it.id in open }
            val added = if (m.id == target) asks.filter { a -> messages.none { msg -> msg.permissions.any { it.id == a.id } } } else emptyList()
            if (kept == m.permissions && added.isEmpty()) m else m.copy(permissions = kept + added)
        }
    }

    /** Allow ("once"), Always ("always") or Deny ("reject"). Errors come back to the card. */
    fun replyPermission(ask: PermissionAsk, reply: String, onError: (String) -> Unit) {
        scope.launch {
            val bound = binding?.takeIf { !it.isTerminal }
            val r: ApiResult<Unit> = if (bound != null) {
                if (BoundEngine.reply(backend, bound, ask.id, reply)) ApiResult.Ok(Unit) else ApiResult.Network(java.io.IOException("${bound.deviceName} did not take the answer."))
            } else backend.replyPermission(ask.id, reply)
            when (r) {
                is ApiResult.Ok -> messages = messages.map { m ->
                    m.copy(permissions = m.permissions.map { if (it.id == ask.id) it.copy(answered = reply) else it })
                }
                else -> onError("Couldn't send your answer: ${describe(r)}")
            }
        }
    }

    fun answerQuestion(ask: QuestionAsk, answers: List<List<String>>, onError: (String) -> Unit) {
        scope.launch {
            when (val r = backend.replyQuestion(ask.id, answers)) {
                is ApiResult.Ok -> closeQuestion(ask.id)
                else -> onError("Couldn't send your answer: ${describe(r)}")
            }
        }
    }

    fun skipQuestion(ask: QuestionAsk, onError: (String) -> Unit) {
        scope.launch {
            when (val r = backend.rejectQuestion(ask.id)) {
                is ApiResult.Ok -> closeQuestion(ask.id)
                else -> onError("Couldn't skip this question: ${describe(r)}")
            }
        }
    }

    private fun closeQuestion(id: String) {
        messages = messages.map { m ->
            if (m.questions.none { it.id == id }) m else m.copy(questions = m.questions.map { if (it.id == id) it.copy(closed = true) else it })
        }
    }

    private fun parseQuestion(o: JsonObject): QuestionAsk? {
        val id = o.str("id") ?: return null
        val items = o.arr("questions").mapNotNull { el ->
            val q = el as? JsonObject ?: return@mapNotNull null
            val text = q.str("question") ?: return@mapNotNull null
            QuestionItem(
                header = q.str("header"),
                question = text,
                options = q.arr("options").mapNotNull { opt ->
                    (opt as? JsonObject)?.str("label") ?: (opt as? JsonPrimitive)?.content
                },
                multiple = q.bool("multiple") == true || q.bool("multiSelect") == true,
                plan = parsePlanDraft(q),
            )
        }
        if (items.isEmpty()) return null
        return QuestionAsk(id, o.str("sessionID") ?: o.str("sessionId"), items)
    }

    // MARK: Flush & finish

    private fun scheduleFlush() {
        if (flushJob != null) return
        flushJob = scope.launch {
            delay(50)
            flushJob = null
            flushPending()
        }
    }

    private fun flushPending() {
        flushJob?.cancel()
        flushJob = null
        if (pendingText.isEmpty() && pendingReasoning.isEmpty()) return
        val text = pendingText.toString()
        val reasoning = pendingReasoning.toString()
        pendingText = StringBuilder()
        pendingReasoning = StringBuilder()
        val id = streamingMessageId ?: return
        update(id) { it.copy(content = it.content + text, reasoning = it.reasoning + reasoning) }
    }

    private fun finishStreaming(id: String) {
        flushPending()
        // The turn is over: no call of it is running any more, so its progress leaves the store.
        messages.firstOrNull { it.id == id }?.let { GenerationProgressStore.shared.sync(it.toolCalls, replyIsLive = false) }
        val started = requestStartedAt
        val first = firstDeltaAt
        if (started != null && first != null) {
            val chars = messages.firstOrNull { it.id == id }?.content?.length ?: 0
            val stats = PerfStats(first - started, System.currentTimeMillis() - first, maxOf(1, chars / 4))
            update(id) { it.copy(perfStats = stats) }
        }
        requestStartedAt = null
        firstDeltaAt = null
        update(id) { it.copy(isStreaming = false) }
        isStreaming = false
        streamingMessageId = null
        streamJob = null
        permissionJob?.cancel()
        permissionJob = null
        if (currentSessionId != null && !PlanThreadClient.isThreadId(currentSessionId)) {
            scope.launch {
                refreshPermissions()
                if (reloadBranchesAfterStream) {
                    reloadBranchesAfterStream = false
                    loadBranches()
                } else if (branches.isNotEmpty()) {
                    remapEditedVersions()
                }
            }
        }
    }

    /** Keeps the shared progress store in step with one reply's tool calls. */
    private fun syncProgress(id: String) {
        val m = messages.firstOrNull { it.id == id } ?: return
        GenerationProgressStore.shared.sync(m.toolCalls, replyIsLive = m.isStreaming)
    }

    private fun isPristine(id: String): Boolean {
        if (pendingText.isNotEmpty() || pendingReasoning.isNotEmpty()) return false
        val m = messages.firstOrNull { it.id == id } ?: return false
        return m.content.isEmpty() && m.toolStatus == null && m.artifacts.isEmpty() && m.toolCalls.isEmpty() && m.questions.isEmpty() && m.mcpTaskIds.isEmpty() && m.mcpFormIds.isEmpty()
    }

    private fun update(id: String, mutate: (MessageRecord) -> MessageRecord) {
        val index = messages.indexOfFirst { it.id == id }
        if (index < 0) return
        messages = messages.toMutableList().also { it[index] = mutate(it[index]) }
    }

    private fun describe(r: ApiResult<*>): String = when (r) {
        is ApiResult.HttpError -> ChatErrors.statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "Something went wrong. Try again.")
        is ApiResult.Network -> "Could not connect to the server. Check your connection and try again."
        is ApiResult.Decode -> "Something went wrong. Try again."
        is ApiResult.Ok -> ""
    }

    companion object {
        /** Which brains get the browser computer: Allternit Cloud models run the tool loop, vendor plan brains get the plain "cannot run commands" line, anything else stays text only (null). */
        internal fun browserToolBrain(modelId: String): BrowserToolBrain? = when {
            PersonModels.cloudAlias(modelId) != null -> BrowserToolBrain.Tools
            PersonModels.isPersonOnly(modelId) -> BrowserToolBrain.Plan
            else -> null
        }

        private const val WEB_SEARCH = "[web_search_enabled]"
        private const val RESEARCH = "[research_enabled]"

        /** iOS ToolOptionsStore.enrichedText: the web-search marker leads the sent text only. */
        fun enrichedText(text: String, webSearch: Boolean): String = if (webSearch) "$WEB_SEARCH $text" else text

        /** The text without the leading tool markers (what goes back to the composer). */
        fun strippedText(text: String): String {
            // The app-context block (AppModelContextStore.wrap) never goes back to the composer or into a saved turn.
            var body = AppModelContextStore.strip(text)
            var changed = true
            while (changed) {
                changed = false
                for (p in listOf("$WEB_SEARCH ", "$RESEARCH ")) if (body.startsWith(p)) {
                    body = body.removePrefix(p)
                    changed = true
                }
            }
            return body
        }

        /** iOS ToolOptionsStore.optionsForSend → `metadata.tools`. */
        fun toolOptions(r: ChatSendRequest): JsonObject = buildJsonObject {
            put("webSearch", r.webSearch)
            put("research", r.research)
        }
    }
}

/** The Save as test case sheet's state. */
sealed interface TestCaseState {
    data object Idle : TestCaseState
    data object Saving : TestCaseState
    data class Saved(val needsCheck: Boolean) : TestCaseState
    data class Failed(val text: String) : TestCaseState
}
