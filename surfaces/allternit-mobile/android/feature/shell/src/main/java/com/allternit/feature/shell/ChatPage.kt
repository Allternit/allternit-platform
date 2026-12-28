package com.allternit.feature.shell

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
import com.allternit.core.api.launchDeleteBound as launch
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.background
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

/** The composer attached [a]: hand it to the chat's upload staging with its own id (artifact lines are text, never uploaded). */
internal fun stageComposerAttachment(chat: ChatViewModel, a: ComposerAttachment, runtimeModelId: String?) {
    if (a.kind == "artifact") return
    val mt = a.mediaType.orEmpty().lowercase()
    val kind = when {
        a.kind == "image" || mt.startsWith("image/") -> "image"
        mt == "application/pdf" -> "pdf"
        mt.startsWith("audio/") -> "audio"
        mt.startsWith("video/") -> "video"
        mt.contains("spreadsheet") || mt.contains("excel") || mt == "text/csv" -> "sheet"
        mt.contains("word") || mt.startsWith("text/") -> "doc"
        else -> "other"
    }
    com.allternit.core.api.ActivityClient.track("attachment.added", "kind" to kind)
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
    runtimeTargetId = runtimeId,
    runtimeTargetName = runtimeName,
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
    onOpenCode: (() -> Unit)? = null,
    linkedCode: Pair<String, () -> Unit>? = null,
    onOpenSettings: () -> Unit,
    /** Settings › Connections (the Claude organization row), from a refusal card. */
    onOpenConnections: () -> Unit = onOpenSettings,
    /** Wave D: an artifact card opens the artifact screens. */
    onOpenArtifact: ((com.allternit.feature.chat.ArtifactRecord) -> Unit)? = null,
    /** A runtime card's terminal link: the shell attaches the Code terminal and switches to Code. */
    onOpenTerminal: ((String) -> Unit)? = null,
    onOpenConnect: ((String) -> Unit)? = null,
    onOpenSession: ((String) -> Unit)? = null,
    isKnownPack: (String) -> Boolean = { false },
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
    codeSessionBar: (@Composable (title: String) -> Unit)? = null,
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
    val activeView = androidx.compose.ui.platform.LocalView.current
    if (codeSessionBar != null) {
        var verified by remember(chat, chat.currentSessionId) { mutableStateOf<ChatViewModel.VerifiedResult?>(null) }
        LaunchedEffect(chat, chat.currentSessionId) {
            chat.verifiedResults.collect { result ->
                if (activeView.hasWindowFocus() && chat.currentSessionId == result.activeSession && verified == null) {
                    verified = result
                }
            }
        }
        verified?.let { result ->
            androidx.compose.ui.window.Dialog(onDismissRequest = { verified = null },
                properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
                com.allternit.feature.artifacts.V2ArtifactScreen(
                    artifactId = result.id, verifiedOrigin = result.originSession, verifiedVersion = result.version,
                    onClose = { verified = null },
                    onOpenChat = { session -> verified = null; onOpenSession?.invoke(session) },
                    onSignIn = { verified = null; onOpenSettings() },
                )
            }
        }
    }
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
            onOpenTerminal = onOpenTerminal,
            onOpenConnect = onOpenConnect,
            onOpenSession = onOpenSession,
            isKnownPack = isKnownPack,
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
    // R50: Code threads reach Gizzi Code's commands on the runtime (a bound thread's computer and gizziSessionId).
    val gizziCommands = if (codeSessionBar != null) remember(backend, chat) {
        RuntimeGizziCommands(backend, sessionId = { chat.binding?.sessionId ?: chat.currentSessionId }, runtimeId = { chat.binding?.runtimeId })
    } else null
    // Wave H2: voice mode (iOS ChatView voiceHost). Same as Desktop (Eoj 12-03): the composer's call button (and the
    // home's, which opens this chat) starts the full-screen call; bot threads (BotChat) keep the inline bar.
    val voiceContext = androidx.compose.ui.platform.LocalContext.current
    val voiceHost = remember(chat) { com.allternit.feature.chat.voice.VoiceHost(voiceContext) }
    com.allternit.feature.chat.voice.VoiceHostWiring(voiceHost, chat)
    LaunchedEffect(startVoice) {
        if (startVoice) {
            voiceHost.start(chat, models.selectedId, models.selected?.let { models.level(it) }, presentation = com.allternit.feature.chat.voice.VoiceHost.Presentation.Full)
            onVoiceStarted()
        }
    }
    val endVoice: (Int) -> Unit = { seconds -> chat.appendVoiceSummary(seconds) }
    Box(Modifier.fillMaxSize()) {
    Column(Modifier.fillMaxSize().statusBarsPadding().testTag("chatScreen")) {
        // G1: no ⋯ in the bar. The open chat's title (with a small chevron) opens its own menu.
        if (codeSessionBar != null) codeSessionBar(title) else PhoneHeader(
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
                    if (sid.startsWith("android-local-")) com.allternit.core.design.LocalDeleteAction("Delete chat", "local-chat:${com.allternit.feature.artifacts.WorkspaceRuntime.accountKey}:$sid") {
                        dismiss(); chat.deleteCurrentSession(onDeleted)
                    } else MenuRow(icon = DesignR.drawable.ph_trash, title = "Delete chat", testTag = "chatMenuDelete") {
                        dismiss()
                        chat.deleteCurrentSession(onDeleted)
                    }
                }
            }) else null,
            trailing = { com.allternit.feature.chat.BrowserImageLibrary(chat) },
        )
        // Start anywhere (step 20): a thread bound to a CLI in a pane terminal shows that terminal with the
        // Code terminal composer; engine-bound threads stay in the chat feed (approvals, Stop).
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
            // A terminal stays solid over the wallpaper.
            com.allternit.feature.code.BoundTerminalThread(backend, bound.runtimeId, boundTerminal, Modifier.weight(1f).background(c.bgPrimary))
        } else ChatScreen(
            subscriptionInComposer = true,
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
            composer = {
                com.allternit.feature.chat.voice.VoiceBarSlot(voiceHost, onEnd = endVoice)
                Composer(
                    watchSessionId = chat.currentSessionId,
                    onOpenCode = onOpenCode,
                    linkedCode = linkedCode,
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
                    quote = chat.quote,
                    onQuoteConsumed = { chat.quote = null },
                    prefill = prefill,
                    onPrefillConsumed = { prefill = null },
                    pickerRequest = pickerRequest,
                    onVoiceMode = {
                        voiceHost.start(chat, models.selectedId, models.selected?.let { models.level(it) }, presentation = com.allternit.feature.chat.voice.VoiceHost.Presentation.Full)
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
                    // R50: Code mode is Gizzi Code; its `/` menu holds the runtime's commands.
                    gizziCommands = gizziCommands,
                )
                // Allternit Live: the call view sits under the composer while a run works.
                com.allternit.feature.chat.voice.VoiceLiveDeckSlot(voiceHost, onEnd = endVoice)
            },
            modifier = Modifier.weight(1f),
        )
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
