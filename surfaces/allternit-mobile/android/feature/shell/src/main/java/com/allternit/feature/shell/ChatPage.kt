package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import kotlinx.coroutines.launch
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatAttachmentInput
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ChatCallbacks
import com.allternit.feature.chat.ChatScreen
import com.allternit.feature.chat.ChatSendRequest
import com.allternit.feature.chat.ChatViewModel
import com.allternit.feature.chat.ThreadShareSheet
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import kotlinx.serialization.json.contentOrNull

/** The composer attached [a]: hand it to the chat's upload staging with its own id (artifact lines are text, never uploaded). */
internal fun stageComposerAttachment(chat: ChatViewModel, a: ComposerAttachment, runtimeModelId: String?) {
    if (a.kind == "artifact") return
    chat.stageAttachment(ChatAttachmentInput(a.name, a.uri, a.kind, a.bytes, a.mediaType, id = a.id), runtimeModelId)
}

/** A composer send → the chat's send request (iOS ChatView onSend: model, effort, files, tools). */
internal fun ComposerDraft.toChatRequest(): ChatSendRequest = ChatSendRequest(
    text = text,
    imagePrompt = if (agentModeId == "image" || agentModeId == "artifact") text.trim().take(16000).takeIf { it.isNotEmpty() } else null,
    personTurn = true,
    attachments = attachments.map { ChatAttachmentInput(it.name, it.uri, it.kind, it.bytes, it.mediaType, id = it.id) },
    runtimeModelId = modelId,
    effort = effort,
    agentModeId = agentModeId,
    webSearch = webSearch,
    research = research,
    skillId = skillId,
    skillArguments = skillArguments,
)

/**
 * The open chat (iOS ChatView): the header (glass ☰, the chat's name and the glass pill with ⋯), then [ChatScreen] with the shell's composer. Edit on the last user message loads its
 * text into the composer and the next send replaces everything after it.
 */
@Composable
internal fun ChatPage(
    chat: ChatViewModel,
    backend: ChatBackend,
    store: ShellSessionsStore,
    models: ModelStore,
    menuButton: @Composable () -> Unit,
    onNewChat: () -> Unit,
    onDeleted: () -> Unit,
    onOpenSection: (RailRow) -> Unit,
    onOpenSettings: () -> Unit,
    /** Settings › Connections (the Claude organization row), from a refusal card. */
    onOpenConnections: () -> Unit = onOpenSettings,
    /** Wave D: an artifact card opens the artifact screens. */
    onOpenArtifact: ((com.allternit.feature.chat.ArtifactRecord) -> Unit)? = null,
    /** Opened from the home composer's voice button: start voice mode once, then [onVoiceStarted]. */
    startVoice: Boolean = false,
    onVoiceStarted: () -> Unit = {},
    /** A Code thread: the waiting games' Play button shows from the start (iOS Code threads pass `anytime: true`). */
    playGamesAnytime: Boolean = false,
    /** Artifact mode + Send inside a chat starts a new artifact session, never converts this thread (D5). */
    onStartArtifact: ((DeckMode, ComposerDraft, Map<String, Boolean>) -> Unit)? = null,
    onPickPdf: (() -> Unit)? = null,
    onOpenArtifactId: ((String) -> Unit)? = null,
    /** A20: a Code thread replaces the chat header with the Code session bar (back, jump list, ⋯). */
    /** [runtimeSwitch] is the Runtime / Allternit switch icons; the bar puts them in its header capsule. */
    codeSessionBar: (@Composable (title: String, runtimeSwitch: @Composable () -> Unit) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    var editingId by remember { mutableStateOf<String?>(null) }
    var prefill by remember { mutableStateOf<String?>(null) }
    var pickerRequest by remember { mutableIntStateOf(0) }
    var shareOpen by remember { mutableStateOf(false) }
    var testCaseOpen by remember { mutableStateOf(false) }
    // "Run on my phone" (the old Home ⋯ item), now in the open chat's title menu; the composer reads it.
    var phoneArmed by remember { mutableStateOf(false) }
    val pageContext = androidx.compose.ui.platform.LocalContext.current
    val pageScope = androidx.compose.runtime.rememberCoroutineScope()
    var pins by remember { mutableStateOf(RailPinPrefs.pinned(pageContext)) }

    // A send that never reached the computer hands its text back (iOS draftToRestore).
    LaunchedEffect(chat.draftToRestore) {
        chat.draftToRestore?.let {
            prefill = it
            chat.draftToRestore = null
        }
    }

    val uploads by chat.attachmentUploads.collectAsState()
    val restoredAttachments = chat.attachmentsToRestore?.map { ComposerAttachment(it.name, it.uri, it.kind, it.bytes, it.mediaType, id = it.id) }

    val callbacks = remember(chat, models) {
        ChatCallbacks(
            onChooseModel = { pickerRequest += 1 },
            currentModel = { models.selectedId to models.selected?.let { models.level(it) } },
            onEdit = { m ->
                editingId = m.id
                prefill = ChatViewModel.strippedText(m.content)
            },
            onOpenSettings = onOpenSettings,
            onOpenConnections = onOpenConnections,
            creditsModelId = { models.cloudModels.let { cloud -> cloud.firstOrNull { it.id == models.selectedId } ?: cloud.firstOrNull() }?.id },
            onConnectConnector = { onOpenSection(RailRow("connectors", "Connectors", com.allternit.core.design.R.drawable.ph_lightning)) },
            onShareLink = { shareOpen = true },
            onOpenArtifact = onOpenArtifact,
        )
    }

    // A Code thread's terminal: brain picks switch its model; model_switch frames settle the chip.
    val terminalSwitch = if (codeSessionBar != null) chat.currentSessionId?.let { sid ->
        val sc = androidx.compose.runtime.rememberCoroutineScope()
        remember(chat, sid) { com.allternit.feature.chat.TerminalBrainSwitch(backend, sc, sid) }
    } else null
    if (terminalSwitch != null) LaunchedEffect(terminalSwitch) { chat.modelSwitches.collect { terminalSwitch.onEvent(it) } }
    // No idle stream: read the terminal's model when the session screen appears and when the app returns.
    if (terminalSwitch != null) {
        LaunchedEffect(terminalSwitch.sessionId) { terminalSwitch.refresh() }
        val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
        androidx.compose.runtime.DisposableEffect(owner, terminalSwitch) {
            val obs = androidx.lifecycle.LifecycleEventObserver { _, ev -> if (ev == androidx.lifecycle.Lifecycle.Event.ON_RESUME) terminalSwitch.refresh() }
            owner.lifecycle.addObserver(obs)
            onDispose { owner.lifecycle.removeObserver(obs) }
        }
    }
    // Ready for you (step 23): the new-chat sequence (iOS ReadySequenceHost), built on the runtime's ready scope.
    val readyApi = remember(backend) { ReadyApi(backend) }
    val readyScope = androidx.compose.runtime.rememberCoroutineScope()
    val ready = remember(readyApi) {
        ReadySequenceModel(
            scope = readyScope,
            fetch = { readyApi.fetch() },
            markSeen = { seq -> readyApi.markSeen(seq) },
            approve = { id, hash -> readyApi.approve(id, hash) },
            deny = { id, hash -> readyApi.deny(id, hash) },
            reply = { thread, text -> readyApi.reply(thread, text) },
            resolve = { requestId, approve -> readyApi.resolve(requestId, approve) },
            snooze = { id -> readyApi.snooze(id) },
            dismiss = { id -> readyApi.dismiss(id) },
            onGlide = { _, skipped -> ReadySignals.glided(skipped) },
        )
    }

    val title = store.sessions.firstOrNull { it.id == chat.currentSessionId }?.title.orEmpty()
    // Runtime views everywhere (step 18): the runtime this chat runs on, found from the session metadata, its source
    // harness, the composer's picked runtime (no session yet). The Runtime screen is the default when it has a look.
    val runtimeRegistry by com.allternit.feature.bots.runtimes.RuntimeRegistry.state.collectAsState()
    LaunchedEffect(Unit) { com.allternit.feature.bots.runtimes.RuntimeRegistry.load(pageContext) }
    val sessionMeta = store.sessions.firstOrNull { it.id == chat.currentSessionId }?.metadata as? kotlinx.serialization.json.JsonObject
    fun metaText(o: kotlinx.serialization.json.JsonObject?, k: String): String? = (o?.get(k) as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull
    val lookRuntime = com.allternit.feature.chat.runtimes.findSessionRuntime(
        runtimes = runtimeRegistry.runtimes,
        sessionRuntime = metaText(sessionMeta, "runtime"),
        sourceHarness = metaText(sessionMeta?.get("sourceRef") as? kotlinx.serialization.json.JsonObject, "harness"),
        pickedRuntime = com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId,
        // A chat started here keeps the picked runtime until its session record names one.
        hasSession = chat.currentSessionId != null && chat.currentSessionId != chat.startedSessionId,
    )
    val runtimeLook = com.allternit.feature.chat.runtimes.rememberSessionRuntimeLook(lookRuntime)
    // A thread bound to a pane terminal shows that terminal, not a chat, so it has nothing to switch.
    val runtimeSwitch: @Composable () -> Unit = { if (chat.binding?.isTerminal != true) com.allternit.feature.chat.runtimes.SessionRuntimeSwitchIcons(runtimeLook) }
    // Wave H2: voice mode (iOS ChatView voiceHost): the bar over the composer, expanding to full screen. Like iOS,
    // the composer's voice button (and the home's, which opens this chat) starts it as the bar.
    val voiceContext = androidx.compose.ui.platform.LocalContext.current
    val voiceHost = remember(chat) { com.allternit.feature.chat.voice.VoiceHost(voiceContext) }
    com.allternit.feature.chat.voice.VoiceHostWiring(voiceHost, chat)
    LaunchedEffect(startVoice) {
        if (startVoice) {
            voiceHost.start(chat, models.selectedId, models.selected?.let { models.level(it) })
            onVoiceStarted()
        }
    }
    val endVoice: (Int) -> Unit = { seconds -> chat.appendVoiceSummary(seconds) }
    Box(Modifier.fillMaxSize()) {
    // A runtime's screen: the header (and status bar) take its page colour, one surface.
    val runtimeFill = com.allternit.feature.chat.runtimes.runtimePageColor(runtimeLook, enabled = chat.binding?.isTerminal != true)
    Column(Modifier.fillMaxSize().then(if (runtimeFill != null) Modifier.background(runtimeFill) else Modifier).statusBarsPadding().testTag("chatScreen")) {
        // G1: no ⋯ in the bar. The open chat's title (with a small chevron) opens its own menu.
        if (codeSessionBar != null) codeSessionBar(title, runtimeSwitch) else PhoneHeader(
            title = if (chat.currentSessionId != null) title.ifBlank { "New chat" } else title,
            leading = menuButton,
            titleMenu = if (chat.currentSessionId != null) ({ expanded, dismiss ->
                DropdownMenu(expanded = expanded, onDismissRequest = dismiss, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
                    MenuRow(icon = com.allternit.core.design.R.drawable.ph_link, title = "Share link", testTag = "chatMenushareLink") {
                        dismiss()
                        shareOpen = true
                    }
                    MenuRow(icon = DesignR.drawable.ph_flask, title = "Save as test case", testTag = "chatMenuSaveTestCase") {
                        dismiss()
                        testCaseOpen = true
                    }
                    val sid = chat.currentSessionId.orEmpty()
                    val pinned = sid in pins
                    MenuRow(icon = com.allternit.core.design.R.drawable.ph_device_mobile, title = "Run on my phone", checked = phoneArmed, testTag = "chatMenurunOnPhone") {
                        dismiss()
                        phoneArmed = !phoneArmed
                    }
                    MenuRow(icon = if (pinned) DesignR.drawable.ph_push_pin_slash else DesignR.drawable.ph_push_pin, title = if (pinned) "Unpin" else "Pin", testTag = "chatMenuPin") {
                        dismiss()
                        pins = if (pinned) pins - sid else pins + sid
                        RailPinPrefs.set(pageContext, pins)
                    }
                    MenuRow(icon = DesignR.drawable.ph_archive, title = "Archive", testTag = "chatMenuArchive") {
                        dismiss()
                        pageScope.launch { if (store.setArchived(sid, true) == null) onDeleted() }
                    }
                    MenuRow(icon = DesignR.drawable.ph_trash, title = "Delete chat", testTag = "chatMenuDelete") {
                        dismiss()
                        chat.deleteCurrentSession(onDeleted)
                    }
                }
            }) else null,
            trailing = {
                // The switch is inside the white capsule, before the other icons.
                runtimeSwitch()
                com.allternit.feature.chat.BrowserImageLibrary(chat)
            },
        )
        // Start anywhere (step 20): a thread bound to a CLI in a pane terminal shows that terminal with the
        // Code terminal composer; engine-bound threads stay in the chat feed (approvals, Stop).
        // The one composer, drawn once below whichever view shows (Allternit chat or runtime look), so its draft, focus
        // and attachments are one instance; the view switch only swaps the content above it.
        val chatComposer: @Composable () -> Unit = {
                com.allternit.feature.chat.voice.VoiceBarSlot(voiceHost, onEnd = endVoice)
                Composer(
                    watchSessionId = chat.currentSessionId,
                    terminalSwitch = terminalSwitch,
                    models = models,
                    noComputer = store.noComputer,
                    phoneArmed = phoneArmed,
                    onClearPhone = { phoneArmed = false },
                    onSend = { draft ->
                        val editing = editingId
                        if (editing != null) {
                            editingId = null
                            chat.resendEdited(editing, draft.toChatRequest())
                        } else {
                            chat.send(draft.toChatRequest())
                        }
                    },
                    onOpenSection = onOpenSection,
                    isStreaming = chat.isStreaming,
                    deck = ComposerDeck.Compact,
                    sendDisabled = chat.isCreatingSession || chat.hasBrowserImageJob,
                    onStop = chat::stopStreaming,
                    prefill = prefill,
                    onPrefillConsumed = { prefill = null },
                    pickerRequest = pickerRequest,
                    onVoiceMode = {
                        voiceHost.start(chat, models.selectedId, models.selected?.let { models.level(it) })
                    },
                    playGamesAnytime = playGamesAnytime,
                    sessionOpen = true,
                    onNewItem = onNewChat,
                    onStartArtifact = onStartArtifact,
                    onPickPdf = onPickPdf,
                    onOpenArtifactId = onOpenArtifactId,
                    attachmentUploads = uploads,
                    onStageAttachment = { a, modelId -> stageComposerAttachment(chat, a, modelId) },
                    onRemoveAttachment = chat::removeAttachment,
                    onRetryAttachment = chat::retryAttachment,
                    restoreAttachments = restoredAttachments,
                    onAttachmentsRestored = { chat.attachmentsToRestore = null },
                )
        }
        val bound = chat.binding
        androidx.compose.runtime.DisposableEffect(bound, chat.currentSessionId) {
            com.allternit.feature.chat.PendingStart.bound = bound
            // A computer pick applies only to the chat it was made in (PendingStart.chatId).
            com.allternit.feature.chat.PendingStart.openChatId = chat.currentSessionId
            onDispose { com.allternit.feature.chat.PendingStart.bound = null; com.allternit.feature.chat.PendingStart.openChatId = null }
        }
        val boundTerminal = if (bound?.isTerminal == true) bound.terminalId else null
        if (bound != null && boundTerminal != null) {
            Text(
                "${bound.runtime} · ${bound.folder.trimEnd('/').substringAfterLast('/')} · ${bound.deviceName}",
                color = c.textSecondary, fontSize = 12.sp, maxLines = 1,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp).testTag("boundThreadLine"),
            )
            com.allternit.feature.code.BoundTerminalThread(backend, bound.runtimeId, boundTerminal, Modifier.weight(1f))
        } else {
        com.allternit.feature.chat.runtimes.SessionRuntimeLook(
            model = runtimeLook, viewModel = chat, modifier = Modifier.weight(1f),
            onSend = { text ->
                chat.send(ChatSendRequest(text = text, personTurn = true, runtimeModelId = com.allternit.feature.bots.runtimes.runtimeChatModelId(com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId, models.selectedId), effort = models.selected?.let { models.level(it) }))
            },
        ) { ChatScreen(
            viewModel = chat,
            backend = backend,
            callbacks = callbacks,
            editing = editingId != null,
            onCancelEdit = {
                editingId = null
                prefill = ""
            },
            // T7: no dock inside the chat thread; its empty state keeps the plain mark greeting.
            greeting = {
                // Code threads keep their empty state; the Ready sequence belongs to the new-chat state.
                if (codeSessionBar != null) com.allternit.feature.code.CodeEmptyState() else {
                    ReadySequenceHost(ready, backend)
                    LaunchGreeting(showMark = true)
                }
            },
            cardHooks = { key -> ready.hooksFor(key) },
            composer = {},
            modifier = Modifier.fillMaxSize(),
        ) }
        chatComposer()
        }
    }
    com.allternit.feature.chat.voice.VoiceFullSlot(voiceHost, onEnd = endVoice)
    }
    if (testCaseOpen) {
        com.allternit.feature.chat.SaveTestCaseSheet(chat = chat, noComputer = store.noComputer, onDismiss = { testCaseOpen = false })
    }
    if (shareOpen) {
        ThreadShareSheet(backend = backend, sessionId = chat.currentSessionId, title = title.ifEmpty { "Allternit" }, messages = chat.messages, onDismiss = { shareOpen = false })
    }
}
