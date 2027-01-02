package com.allternit.feature.shell

import com.allternit.core.design.dismissOnTapOff
import com.allternit.core.api.gen.AgentModeEntry
import com.allternit.core.api.gen.AgentModeLaunchType
import com.allternit.core.api.gen.AgentModes
import com.allternit.core.design.MatrixLogo
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.zIndex
import androidx.compose.foundation.Canvas
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.animateFloat
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.withStyle
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookPart
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.delay
import com.allternit.core.api.launchDeleteBound as launch

/**
 * Something staged on the composer (+ sheet: camera, photos, files, GitHub link). Photos and
 * files carry a content [uri]; the camera carries its JPEG [bytes]; a GitHub link carries the
 * URL in [uri]. The chat reads and uploads them on send (iOS AttachmentStore → POST /uploads).
 */
internal data class ComposerAttachment(
    val name: String,
    val uri: String?,
    val kind: String,
    val bytes: ByteArray? = null,
    val mediaType: String? = null,
    /** Kind "artifact" only: the artifact's id and kind. The chat sends it as a text line, not an upload (web attachedArtifactLine). */
    val artifactId: String? = null,
    val artifactKind: String? = null,
    /** The key of this attachment's upload in the chat's AttachmentUploads (the composer's own id, passed on to Send). */
    val id: String = java.util.UUID.randomUUID().toString(),
)

/** Photos, camera shots and sketches show as thumbnails; files and GitHub links stay text pills. */
internal val ComposerAttachment.isImage: Boolean
    get() = kind == "photo" || kind == "camera" || (kind != "artifact" && mediaType?.startsWith("image/") == true)

/** The line that carries an attached artifact in the message text (web `attachedArtifactLine`, same text so the agent can tell two same-titled artifacts apart). */
internal fun attachedArtifactLine(id: String, title: String, kind: String?): String =
    "[Attached artifact: $title \u2192 artifact $id${if (kind.isNullOrBlank()) "" else " ($kind)"}.]"

/** What a send hands to the chat (step 8 sends it; the stub shows it). */
internal data class ComposerDraft(
    val text: String = "",
    val attachments: List<ComposerAttachment> = emptyList(),
    val modelId: String? = null,
    val modelLabel: String? = null,
    /** The model's effort level when it takes one (iOS ModelStore.effortForSend). */
    val effort: String? = null,
    val agentMode: String? = null,
    /** The armed deck mode's id, sent as `metadata.agentModeId`. */
    val agentModeId: String? = null,
    val onPhone: Boolean = false,
    val webSearch: Boolean = false,
    val research: Boolean = false,
    /** An enabled server skill the text starts with (`/<id>`); the text stays as typed. */
    val skillId: String? = null,
    val skillArguments: String? = null,
    /** The sticky "To: <runtime>" chip (contract E): sends go to that runtime's session until the chip is cleared. */
    val runtimeId: String? = null,
    val runtimeName: String? = null,
)

/** Launch-state placeholders (iOS ComposerPlaceholders, web useRotatingPlaceholder.ts). */
internal object ComposerPlaceholders {
    val chat = listOf(
        "Ask anything, or paste something to work through",
        "Draft the email you’ve been putting off",
        "Explain this contract clause in plain terms",
        "Turn these notes into a clear plan",
        "Compare two options and tell me which fits",
        "Summarize a long article or PDF",
        "Think a decision through out loud with me",
    )

    val agentNoMode = listOf(
        "Pick a mode below, or describe the outcome you want",
        "Type / for plugins and skills, @ for bots and files",
    )

    fun byMode(tile: DeckMode): List<String> = listOf(tile.placeholder)
}

/**
 * The deck's Agent mode list, read from the generated registry (core/api gen/AgentModes.gen.kt) for the
 * chat surface: same order, labels, badges and placeholders as iOS and web. Only icon art and accent
 * colors live here. `wire` is the existing `metadata.agentModeId` (null for kinds the backend has no mode for).
 */
internal data class DeckMode(
    val id: String,
    val label: String,
    val icon: Int,
    val color: Color?,
    val placeholder: String,
    val beta: Boolean,
    val isNew: Boolean,
    val wire: String?,
    /** The registry entry: launch type and the "It can" defaults. */
    val entry: AgentModeEntry,
) {
    /** An artifact kind that starts an artifact session on Send (Docs, Sheets, Page, Dashboard, App, Build ...). */
    val startsSession: Boolean get() = entry.artifact && entry.launchType == AgentModeLaunchType.SESSION

    /** PDF: picking it opens the file picker instead of arming a mode. */
    val picksFile: Boolean get() = entry.launchType == AgentModeLaunchType.PICK

    /** The deck's one-line detail and the tag for the artifact the mode makes (iOS ChatDeckMode.deckLine). */
    val deckLine: Pair<String, String>
        get() = when (id) {
            "agent" -> "Picks the right tools for the job" to "Any"
            "swarms" -> "many agents, one job" to "Report"
            "docs" -> "a written document" to "Doc"
            "sheets" -> "a spreadsheet" to "Sheet"
            "slides" -> "a slide deck" to "Slides"
            "pdf" -> "edit, fill in and sign" to "PDF"
            "page" -> "a single web page" to "Page"
            "dashboard" -> "numbers you watch" to "Dashboard"
            "ops" -> "watch a deploy or server" to "Ops"
            "design" -> "a visual design" to "Design"
            "image" -> "an image" to "Image"
            "video" -> "a short clip" to "Video"
            "motion" -> "an animated explainer" to "Motion"
            "app" -> "an app" to "App"
            "build" -> "a website or app" to "Site"
            "research" -> "a cited report" to "Report"
            else -> label to (if (entry.artifact) "Artifact" else "Any")
        }
}

private fun deckIcon(id: String): Int = when (id) {
    "agent" -> DesignR.drawable.deck_auto
    "swarms" -> DesignR.drawable.deck_swarms
    "docs" -> DesignR.drawable.deck_docs
    "sheets" -> DesignR.drawable.deck_sheets
    "slides" -> DesignR.drawable.deck_slides
    "pdf" -> DesignR.drawable.deck_pdf
    "app" -> DesignR.drawable.deck_app
    "page" -> DesignR.drawable.deck_page
    "dashboard" -> DesignR.drawable.deck_dashboard
    "ops" -> DesignR.drawable.deck_ops
    "design" -> DesignR.drawable.deck_design
    "image" -> DesignR.drawable.deck_image
    "video" -> DesignR.drawable.deck_video
    "motion" -> DesignR.drawable.deck_motion
    "build" -> DesignR.drawable.deck_build
    "research" -> DesignR.drawable.deck_research
    else -> DesignR.drawable.deck_artifact
}

private fun deckColor(id: String): Color? = when (id) {
    "swarms" -> Color(0xFF14B8A6)
    "research" -> Color(0xFF60A5FA)
    "docs" -> Color(0xFF3B82F6)
    "sheets" -> Color(0xFF4ADE80)
    "slides" -> Color(0xFFFBBF24)
    "video" -> Color(0xFFEC4899)
    else -> null
}

/** Every mode the chat surface can run, in registry order. "agent" is the default (no mode armed). */
internal val DeckModes: List<DeckMode> = AgentModes.modes("chat").map { e ->
    DeckMode(e.id, e.label, deckIcon(e.id), deckColor(e.id), e.placeholder, e.beta, e.isNew, e.agentMode, e)
}

/** One composer placement for Bots, Home, Code and Chat (R68): full width minus the standard side padding, one bottom inset. */
internal object ComposerPlacement {
    val side = 16.dp
    val top = 6.dp
    val bottom = 10.dp
}

/** Which deck rides under the card (iOS ComposerDeckVariant): Full on Home, Compact in a chat, None on Bots. */
internal enum class ComposerDeck { None, Compact, Full }

/** Shown while a "To:" runtime chip is set (runtimes take text only). Same words as web and iOS. */
internal const val RUNTIME_TEXT_ONLY_HINT = "Runtimes take text only. Clear To: to attach files"

/** One-line rest pill, Runtime/Brain chips, and Tools behind an explicit sliders button. */
@Composable
internal fun Composer(
    models: ModelStore,
    noComputer: Boolean,
    phoneArmed: Boolean,
    onClearPhone: () -> Unit,
    onSend: (ComposerDraft) -> Unit,
    onOpenSection: (RailRow) -> Unit,
    onOpenCode: (() -> Unit)? = null,
    linkedCode: Pair<String, () -> Unit>? = null,
    /** A reply is streaming: Stop replaces Send (iOS ComposerView sendButton). */
    isStreaming: Boolean = false,
    /** The first send's session create is in flight: no double send. */
    sendDisabled: Boolean = false,
    onStop: () -> Unit = {},
    /** Text to load into the field (a failed send's draft, or Edit on the last message). */
    quote: String? = null,
    onQuoteConsumed: () -> Unit = {},
    prefill: String? = null,
    onPrefillConsumed: () -> Unit = {},
    /** Bumped by the chat to open the model picker (a `no_brain` send, "Choose a model"). */
    pickerRequest: Int = 0,
    /** Wave E: a fixed placeholder (iOS ComposerView placeholderOverride), e.g. "Message Ada…" in a bot chat. */
    placeholderOverride: String? = null,
    /** Wave H2: starts voice mode for this chat (iOS ComposerView onVoiceMode); null leaves the button disabled. */
    onVoiceMode: (() -> Unit)? = null,
    /** iOS ComposerView `deck`: Full (Home, rotating hints), Compact (a chat, "Reply…"), None (Bots). */
    deck: ComposerDeck = ComposerDeck.Full,
    /** iOS ComposerView `playGamesAnytime`: Play shows from the start (Bots, Code threads), not only after 5 s of work. */
    playGamesAnytime: Boolean = false,
    /** A bot chat's Runtime · Brain · Bot chips (Harness & Bots 2.0), drawn where the model chip sits. */
    agentChips: (@Composable (iconOnly: Boolean) -> Unit)? = null,
    sessionOpen: Boolean = deck == ComposerDeck.Compact,
    onNewItem: (() -> Unit)? = null,
    /** Send with an artifact mode picked starts that kind's artifact session with the text as its first message (D5); null sends as a normal turn. */
    onStartArtifact: ((DeckMode, ComposerDraft, Map<String, Boolean>) -> Unit)? = null,
    /** Picking PDF in the mode list opens the file picker (as on the Artifacts page); null hides the PDF mode. */
    onPickPdf: (() -> Unit)? = null,
    /** The deck Artifacts menu's Open: that artifact opens in the library (null falls back to the library list). */
    onOpenArtifactId: ((String) -> Unit)? = null,
    /** The open chat's session id: shows its MCP watch rows above the composer and the "Watch an app event" entry. */
    watchSessionId: String? = null,
    /** The bot this chat is with (id, accent colour), for the dictation line's Live mode colour. */
    dictationBot: Pair<String, String?>? = null,
    /** A Code thread running a terminal: the runtime chip's brain pick switches the terminal's model. */
    terminalSwitch: com.allternit.feature.chat.TerminalBrainSwitch? = null,
    /** The bot-session top deck row (Main chat, Threads, Tasks, Bot): the top half of the tray, tucked behind the card. Null = no top half. */
    topDeck: (@Composable () -> Unit)? = null,
    /** The deck's Templates button (Bots home opens the templates gallery); null opens the in-place menu. */
    onTemplates: (() -> Unit)? = null,
    /** Fires when the field goes empty to non-empty and back (the Bots home gallery opens when typing starts). */
    onTyping: ((Boolean) -> Unit)? = null,
    /** A host with its own "To:" row (Bots home) owns the runtime target: picks set it there and no chip is drawn here. */
    hostRuntimeTarget: Pair<String, String>? = null,
    onHostRuntimeTarget: ((Pair<String, String>?) -> Unit)? = null,
    /** Bots home (R68, Desktop BotLaunchpad): the + menu gets Templates, Create a bot and Manage plugins. Null elsewhere. */
    onCreateBot: (() -> Unit)? = null,
    /** Attachment id to upload state (missing = pending). Callers without a ChatViewModel leave the defaults: plain thumbnails. */
    attachmentUploads: Map<String, com.allternit.feature.chat.AttachmentUploadState> = emptyMap(),
    /** A picture or file was attached: start its upload now (ChatViewModel.stageAttachment). */
    onStageAttachment: (ComposerAttachment, String?) -> Unit = { _, _ -> },
    /** The thumbnail's x or a pill's x: cancel its upload. Never called to clear the composer after Send. */
    onRemoveAttachment: (String) -> Unit = {},
    onRetryAttachment: (String) -> Unit = {},
    /** A failed send's attachments, with their ids, to put back next to the restored draft. */
    restoreAttachments: List<ComposerAttachment>? = null,
    onAttachmentsRestored: () -> Unit = {},
    /** Code mode (R50): Gizzi Code's `/` commands as a "Gizzi Code" group; a sent "/name args" runs as that command. Null = none. */
    gizziCommands: GizziCommandSource? = null,
) {
    val c = AllternitTheme.colors
    val look = LocalLookChrome.current
    val context = LocalContext.current
    val view = LocalView.current
    val prefs = remember { context.getSharedPreferences("allternit_shell", Context.MODE_PRIVATE) }

    var text by rememberSaveable { mutableStateOf("") }
    if (onTyping != null) LaunchedEffect(text.isNotEmpty()) { onTyping(text.isNotEmpty()) }
    var watchSheet by remember { mutableStateOf(false) }
    val attachments = remember { mutableStateListOf<ComposerAttachment>() }
    LaunchedEffect(restoreAttachments) {
        restoreAttachments?.let { back ->
            back.filter { r -> attachments.none { it.id == r.id } }.forEach { attachments += it }
            onAttachmentsRestored()
        }
    }
    var focused by remember { mutableStateOf(false) }
    // Plan Revise / Ask a question (feature/chat ComposerFocusRequests): focus the field and show the
    // web's prompt until focus leaves.
    val inputFocus = remember { FocusRequester() }
    var planNote by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        com.allternit.feature.chat.ComposerFocusRequests.requests.collect { note ->
            planNote = note
            runCatching { inputFocus.requestFocus() }
        }
    }
    // The deck starts folded and the choice is remembered per host (bot / launch / chat); v2 drops stale open values.
    val deckHost = if (topDeck != null) "bot" else if (deck == ComposerDeck.Full) "launch" else "chat"
    var deckFolded by remember(deckHost) { mutableStateOf(prefs.getBoolean("composer.deckFolded.v2.$deckHost", true)) }
    val bannerDismissal = com.allternit.core.design.rememberComputerBannerDismissed(noComputer)
    val chipDismissed = bannerDismissal.dismissed
    var agentMode by rememberSaveable { mutableStateOf<String?>(null) }
    // The picked kind's "It can" choices (registry defaults); a new pick resets them.
    var itCan by remember { mutableStateOf<Map<String, Boolean>>(emptyMap()) }
    var plusOpen by remember { mutableStateOf(false) }
    // Server skills (flag mcp.skills, on by default): the `/` list and the + sheet row.
    val skillsOn = remember { com.allternit.core.api.FeatureFlags.isOn(context, com.allternit.core.api.FeatureFlags.MCP_SKILLS) }
    var skills by remember { mutableStateOf<List<com.allternit.core.api.ServerSkill>>(emptyList()) }
    LaunchedEffect(skillsOn, plusOpen, text.startsWith("/")) {
        if (skillsOn && (plusOpen || text.startsWith("/"))) skills = com.allternit.feature.chat.ServerSkillsRepository.enabled()
    }
    // R50: Gizzi Code's commands, read from the runtime the first time "/" is typed.
    var gizziList by remember(gizziCommands) { mutableStateOf(gizziCommands?.cached.orEmpty()) }
    LaunchedEffect(gizziCommands, text.startsWith("/")) {
        if (gizziCommands != null && text.startsWith("/") && gizziList.isEmpty()) gizziList = gizziCommands.list()
    }
    val gizziScope = androidx.compose.runtime.rememberCoroutineScope()
    var pickerOpen by remember { mutableStateOf(false) }
    var placeholderIndex by remember { mutableIntStateOf(0) }
    var webSearch by remember { mutableStateOf(prefs.getBoolean("composer-web-search", false)) }
    var research by remember { mutableStateOf(prefs.getBoolean("composer-research", false)) }
    // The Memory toggle (Settings > Memory and the + sheet's Turn on group share this flag); re-read when the sheet closes.
    var memory by remember { mutableStateOf(com.allternit.feature.settings.SettingsPrefs.flag(context, "generateMemory", true)) }
    LaunchedEffect(plusOpen) {
        if (!plusOpen) memory = com.allternit.feature.settings.SettingsPrefs.flag(context, "generateMemory", true)
    }
    // Inline tokens (A16): mentions picked in this composer, and the editor value that holds every pill as one character.
    val mentions = remember { mutableStateListOf<ComposerMention>() }
    var editor by remember { mutableStateOf(TextFieldValue("")) }
    val pills = remember { PillLayout() }

    // Contract E: the sticky "To: <runtime>" target; sends go to that runtime until the chip's X clears it.
    var localRuntimeTarget by remember { mutableStateOf<Pair<String, String>?>(null) }
    val runtimeTarget = if (onHostRuntimeTarget != null) hostRuntimeTarget else localRuntimeTarget
    fun setRuntimeTarget(v: Pair<String, String>?) { if (onHostRuntimeTarget != null) onHostRuntimeTarget(v) else localRuntimeTarget = v }
    // A runtime send is text only: attach is off while the chip is set, and files already attached block send
    // (never dropped silently) until they are removed or the chip is cleared. Artifacts are text lines, so they pass.
    val runtimeFilesBlocked = runtimeTarget != null && attachments.any { it.kind != "artifact" }
    val hasDraft = text.isNotBlank() || attachments.isNotEmpty()
    val armedMode = DeckModes.firstOrNull { it.id == agentMode }
    // Tools opens only from the sliders button, regardless of typing/focus.
    // R68: on Home and the Bots home (the shared deck: Agent mode, description, Templates) the deck also opens on focus or typing.
    val deckFollowsFocus = deck == ComposerDeck.Full || (topDeck == null && onTemplates != null)
    val deckOpen = deck != ComposerDeck.None && (!deckFolded || (deckFollowsFocus && (focused || text.isNotEmpty())))
    // N14: the card sits in the layout above the field and steps aside while the field is focused.
    val chipVisible = noComputer && !chipDismissed && !focused
    val canSend = hasDraft && !sendDisabled && !runtimeFilesBlocked

    fun setDeckFolded(folded: Boolean) {
        Haptics.perform(view, Haptics.Kind.Tap)
        deckFolded = folded
        prefs.edit().putBoolean("composer.deckFolded.v2.$deckHost", folded).apply()
    }

    val placeholders = when {
        placeholderOverride != null -> listOf(placeholderOverride)
        planNote != null -> listOf(planNote!!)
        deck != ComposerDeck.Full -> listOf("Reply…")
        agentMode == null -> ComposerPlaceholders.chat
        armedMode != null -> ComposerPlaceholders.byMode(armedMode)
        else -> ComposerPlaceholders.agentNoMode
    }
    LaunchedEffect(focused, text.isEmpty(), agentMode) {
        if (agentMode != null) placeholderIndex = 0
        // Rotate every 7s at rest; paused while focused or typing, so it never changes under the user.
        if (deck != ComposerDeck.Full || focused || text.isNotEmpty()) return@LaunchedEffect
        while (true) {
            delay(7_000)
            placeholderIndex += 1
        }
    }

    LaunchedEffect(Unit) { models.load() }
    LaunchedEffect(quote) {
        if (quote != null) {
            text += (if (text.isBlank()) "" else "\n") + quote + "\n"
            onQuoteConsumed()
        }
    }
    LaunchedEffect(prefill) {
        if (prefill != null) {
            text = prefill
            onPrefillConsumed()
        }
    }
    LaunchedEffect(pickerRequest) { if (pickerRequest > 0) pickerOpen = true }

    val dictation = rememberDraftListener(watchSessionId to deckHost)
    val localDraft = dictation.replayable()
    val speech = dictation as? com.allternit.feature.chat.voice.SpeechListener
    val dictationAvailable = localDraft != null || speech != null || remember(context) { SpeechRecognizer.isRecognitionAvailable(context) }
    val inputMode = LocalInputModeManager.current
    val rest = !focused && !hasDraft && !isStreaming && !dictation.isRecording && !deckOpen

    // Pills kept at the start of the text (iOS pinnedTokens): the Turn on toggles that are on (open card only, so
    // the rest pill keeps its look), then the staged attachments. They send as before: toggles as the draft's
    // flags, an artifact as its text line, files as uploads.
    val pinnedTokens = buildList<ComposerToken> {
        if (!rest) {
            if (webSearch) add(ComposerToken.Toggle(ComposerToggle.WebSearch))
            if (research) add(ComposerToken.Toggle(ComposerToggle.Research))
            if (memory) add(ComposerToken.Toggle(ComposerToggle.Memory))
        }
        attachments.filter { !it.isImage }.forEach { add(ComposerToken.Attached(it)) }
    }
    // `text` stays the plain string the composer always sent; the editor value is rebuilt from it after an outside
    // fill (prefill, dictation, the / list, a send) and carries the pills otherwise.
    val shownEditor = if (ComposerTokenText.wire(editor.text, mentions) == text) editor else ComposerTokenText.fromWire(text, mentions)
    val fieldValue = ComposerTokenText.reconcile(
        shownEditor,
        pinnedTokens.mapNotNull { ComposerTokenText.marker(it, attachments, mentions) }.joinToString(""),
    )

    /** A pill's ✕ or a backspace into it: a toggle turns off, an attachment is unstaged. A mention is only text. */
    fun removeToken(token: ComposerToken) {
        Haptics.perform(view, Haptics.Kind.Tap)
        when (token) {
            is ComposerToken.Toggle -> when (token.toggle) {
                ComposerToggle.WebSearch -> { webSearch = false; prefs.edit().putBoolean("composer-web-search", false).apply() }
                ComposerToggle.Research -> { research = false; prefs.edit().putBoolean("composer-research", false).apply() }
                ComposerToggle.Memory -> { memory = false; com.allternit.feature.settings.SettingsPrefs.setFlag(context, "generateMemory", false) }
            }
            is ComposerToken.Attached -> attachments.indexOfFirst { it === token.attachment }.takeIf { it >= 0 }?.let {
                onRemoveAttachment(attachments[it].id)
                attachments.removeAt(it)
            }
            is ComposerToken.Mention -> Unit
        }
    }

    fun onEditorChange(value: TextFieldValue) {
        val removed = pinnedTokens.filter { t -> ComposerTokenText.marker(t, attachments, mentions)?.let { it !in value.text } == true }
        editor = value
        text = ComposerTokenText.wire(value.text, mentions)
        removed.forEach(::removeToken)
    }

    /** Puts a mention pill at the caret, replacing [replace] (a typed "@query") when given. */
    fun insertMention(mention: ComposerMention, replace: TextRange? = null) {
        if (mention !in mentions) mentions += mention
        val marker = ComposerTokenText.marker(ComposerToken.Mention(mention), attachments, mentions) ?: return
        onEditorChange(ComposerTokenText.insert(fieldValue, marker, replace))
        runCatching { inputFocus.requestFocus() }
    }

    // The @ picker (A17): opens on a typed "@query", or from the + sheet's Use rows on one tab.
    val atSources = remember { AtSources() }
    val botGate = LocalComposerBotGate.current
    // The plan window the plain-chat usage meter fills from (`GET /api/v1/me/usage`, as Code's meter).
    var usageFraction by remember { mutableStateOf<Double?>(null) }
    var usageSheet by remember { mutableStateOf(false) }
    if (agentChips == null) LaunchedEffect(Unit) {
        com.allternit.feature.billing.StoreBillingClient.usage()?.let { u ->
            usageFraction = if (u.weeklyLimit > 0) u.weeklyUsed / u.weeklyLimit else 0.0
        }
    }
    // The bot an @ pick addresses: a chip leading the text line with the A:// mark and a visible ✕.
    var botChip by remember { mutableStateOf<AtItem?>(null) }
    var atTab by remember { mutableStateOf(AtTab.All) }
    var atForced by remember { mutableStateOf<AtTab?>(null) }
    var atDismissedAt by remember { mutableStateOf<Int?>(null) }
    // The app whose Connect was tapped in the @ list: the Connectors screen opens over the composer, which keeps its draft.
    var connectApp by remember { mutableStateOf<String?>(null) }
    val atQuery = if (!rest) mentionQuery(fieldValue) else null
    val atOpen = atForced != null || (atQuery != null && atQuery.second.start != atDismissedAt)
    LaunchedEffect(atQuery == null) { if (atQuery == null) atDismissedAt = null }
    LaunchedEffect(atOpen) {
        if (!atOpen) return@LaunchedEffect
        if (atForced == null) atTab = AtTab.All
        atSources.load(skillsOn, context)
    }
    fun openAt(tab: AtTab) {
        atTab = tab
        atForced = tab
        runCatching { inputFocus.requestFocus() }
    }
    fun pickAt(item: AtItem) {
        Haptics.perform(view, Haptics.Kind.Tap)
        val range = atQuery?.second
        val mention = item.mention()
        if (item.tab == AtTab.Runtimes) {
            setRuntimeTarget(item.id to item.name)
            if (range != null) {
                val t = fieldValue.text
                onEditorChange(TextFieldValue(t.removeRange(range.start, range.end.coerceAtMost(t.length)), TextRange(range.start)))
            }
            runCatching { inputFocus.requestFocus() }
        } else if (item.tab == AtTab.Bots) {
            // A bot is not a pill in the text: it is the line's leading chip (web ComposerAgentChip). In Chat mode
            // only the main bot can take the message; another bot opens in Bots instead (web openBotInBotMode).
            if (range != null) {
                val t = fieldValue.text
                onEditorChange(TextFieldValue(t.removeRange(range.start, range.end.coerceAtMost(t.length)), TextRange(range.start)))
            }
            atForced = null
            if (botGate != null && !item.main) {
                botGate.openInBots(item.id)
            } else {
                botChip = item
                runCatching { inputFocus.requestFocus() }
            }
        } else if (mention != null) {
            insertMention(mention, range)
        } else if (item.tab == AtTab.Artifacts) {
            // An artifact attaches (one text line on send, web attachedArtifactLine) and shows as a pinned pill.
            if (range != null) {
                val t = fieldValue.text
                onEditorChange(TextFieldValue(t.removeRange(range.start, range.end.coerceAtMost(t.length)), TextRange(range.start)))
            }
            if (attachments.none { it.kind == "artifact" && it.artifactId == item.id }) {
                attachments += ComposerAttachment(item.name, null, "artifact", artifactId = item.id, artifactKind = item.artifactKind)
            }
            runCatching { inputFocus.requestFocus() }
        }
        atForced = null
    }

    var dictationOriginal by remember { mutableStateOf("") }
    var dictationBase by remember { mutableStateOf("") }
    var dictationOnboarding by remember { mutableStateOf(false) }
    var dictationDiscarded by remember { mutableStateOf(false) }
    var dictationKept by remember { mutableStateOf(false) }
    androidx.compose.runtime.DisposableEffect(dictation) { onDispose { dictation.cancel() } }
    LaunchedEffect(dictation) {
        androidx.compose.runtime.snapshotFlow { dictation.transcript }.collect { t -> if (t.isNotEmpty() && !dictationDiscarded) text = dictationBase + t }
    }
    // Polish 6.7: Undo dictation pill for 5 s after a dictation that added text stops (not after Cancel / Keep mine).
    var undoVisible by remember { mutableStateOf(false) }
    var dictationWasRecording by remember { mutableStateOf(false) }
    LaunchedEffect(dictation.isRecording) {
        if (dictation.isRecording) { dictationWasRecording = true; undoVisible = false }
        else if (dictationWasRecording) {
            dictationWasRecording = false
            if (!dictationDiscarded && !dictationKept && text != dictationBase) {
                undoVisible = true
                delay(5_000)
                undoVisible = false
            }
        }
    }
    LaunchedEffect(dictation) {
        androidx.compose.runtime.snapshotFlow { dictation.errorMessage }.collect { m ->
            if (m != null) android.widget.Toast.makeText(context, m, android.widget.Toast.LENGTH_LONG).show()
        }
    }
    fun startDictation() {
        com.allternit.feature.chat.voice.VoicePrefs.load(context)
        dictationOriginal = text
        dictationBase = if (text.isEmpty() || text.endsWith(" ")) text else "$text "
        dictationDiscarded = false
        dictationKept = false
        undoVisible = false
        dictation.start()
    }
    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) startDictation() else dictation.errorMessage = "Microphone access is off. Enable it in Settings to dictate messages."
    }
    fun dictateWithPermission() {
        if (com.allternit.feature.chat.voice.hasMicPermission(context)) startDictation() else micPermission.launch(android.Manifest.permission.RECORD_AUDIO)
    }
    var askingMobileData by remember { mutableStateOf(false) }
    if (askingMobileData) com.allternit.feature.chat.voice.SpeechMobileDataDialog { askingMobileData = false; dictateWithPermission() }
    fun toggleDictation() {
        Haptics.perform(view, Haptics.Kind.Tap)
        when {
            dictation.isRecording -> dictation.stop()
            com.allternit.feature.chat.voice.dictationOnboardingShown(context) &&
                com.allternit.feature.chat.voice.TinyAsrPacks.mustAskAboutMobileData(context) -> askingMobileData = true
            !com.allternit.feature.chat.voice.dictationOnboardingShown(context) -> dictationOnboarding = true
            else -> dictateWithPermission()
        }
    }
    var voiceOptionsOpen by remember { mutableStateOf(false) }
    // Voice mode: the microphone priming sheet first when the system dialog is still pending (iOS voiceModeTapped).
    val startVoice = com.allternit.feature.chat.voice.rememberPrimedPermission(com.allternit.feature.chat.voice.AppPermission.Microphone) { onVoiceMode?.invoke() }

    fun send() {
        dictation.cancel()
        // A turn needs words (iOS sendMessage guards on the trimmed text); files ride along.
        if (text.isBlank() || sendDisabled || isStreaming || runtimeFilesBlocked) return
        // No brain picked: the picker opens instead of sending (iOS requiresModelPick).
        if (models.selectedId.isNullOrEmpty() && armedMode?.id != "image") {
            pickerOpen = true
            return
        }
        Haptics.perform(view, Haptics.Kind.Tap)
        // R50: a known Gizzi Code command runs on the runtime (POST /v1/session/:id/command), not as a chat turn.
        val gizziHit = gizziCommands?.let { knownGizziCommand(text, it.cached) }
        if (gizziCommands != null && gizziHit != null && attachments.isEmpty()) {
            text = ""
            val model = models.selectedId
            gizziScope.launch {
                gizziCommands.run(gizziHit.first, gizziHit.second, model)?.let { err ->
                    android.widget.Toast.makeText(context, err, android.widget.Toast.LENGTH_LONG).show()
                }
            }
            return
        }
        // Attached artifacts ride as one text line each (web); every other attachment still uploads.
        val artifactLines = attachments.filter { it.kind == "artifact" && it.artifactId != null }
            .joinToString("\n") { attachedArtifactLine(it.artifactId.orEmpty(), it.name, it.artifactKind) }
        val skillHit = if (skillsOn) com.allternit.feature.chat.ServerSkillsRepository.match(skills, text.trim()) else null
        val addressed = botChip?.let { "@${it.name} " + text.trim() } ?: text.trim()
        botChip = null
        val draft = ComposerDraft(
            text = if (artifactLines.isEmpty()) addressed else addressed + "\n\n" + artifactLines,
            skillId = skillHit?.first?.id,
            skillArguments = skillHit?.second,
            attachments = attachments.filter { it.kind != "artifact" },
            modelId = com.allternit.feature.bots.runtimes.runtimeChatModelId(com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId, models.selectedId),
            modelLabel = models.selectedId?.let { models.chipLabel },
            effort = models.selected?.let { models.level(it) },
            agentMode = armedMode?.label,
            agentModeId = armedMode?.wire,
            onPhone = phoneArmed,
            webSearch = webSearch,
            research = research,
            runtimeId = runtimeTarget?.first,
            runtimeName = runtimeTarget?.second,
        )
        text = ""
        attachments.clear()
        val start = onStartArtifact
        if (armedMode != null && armedMode.startsSession && start != null) {
            val choices = itCan
            agentMode = null
            itCan = emptyMap()
            start(armedMode, draft, choices)
        } else {
            onSend(draft)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .imePadding()
            .padding(start = ComposerPlacement.side, end = ComposerPlacement.side, top = ComposerPlacement.top, bottom = ComposerPlacement.bottom),
    ) {
        linkedCode?.let { (title, resume) ->
            Text("❯ $title", fontFamily = FontFamily.Monospace, fontSize = 13.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis, color = c.textPrimary,
                modifier = Modifier.fillMaxWidth().background(c.bgPanel, RoundedCornerShape(14.dp))
                    .clickable(onClickLabel = "Resume Gizzi Code", onClick = resume).padding(14.dp))
        }
        if (phoneArmed) {
            Row(Modifier.padding(bottom = 6.dp)) { PhoneArmedChip(onClear = onClearPhone) }
        }
        runtimeTarget?.let { (id, name) ->
            if (onHostRuntimeTarget == null) Row(Modifier.padding(bottom = 6.dp)) { RuntimeTargetChip(id, name, onClear = { setRuntimeTarget(null) }) }
            if (runtimeFilesBlocked) {
                Text(RUNTIME_TEXT_ONLY_HINT, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(bottom = 6.dp).testTag("composerRuntimeTextOnly"))
            }
        }
        AnimatedVisibility(
            visible = chipVisible,
            enter = fadeIn(),
            // Panel A: the card leaves on a spring (slides down and fades), not a bare fade.
            exit = androidx.compose.animation.slideOutVertically(com.allternit.core.design.Motion.standardSpring()) { it / 2 } + fadeOut(),
        ) {
            // Item 57 (11-30): a full hairline outline, 8dp to the row under it, and a tap anywhere outside closes it.
            NoticeCard(
                icon = com.allternit.core.design.R.drawable.ph_desktop,
                title = NoComputerCopy.TITLE,
                detail = NoComputerCopy.DETAIL,
                testTag = "composerComputerChip",
                dismissLabel = "Dismiss",
                onDismiss = { bannerDismissal.dismiss() },
                outlined = true,
                modifier = Modifier.dismissOnTapOff(chipVisible) { bannerDismissal.dismiss() },
            )
        }
        WatchingRows(watchSessionId)
        LocalComposerOrbs.current(deckOpen, sessionOpen, onNewItem)

        if (gizziCommands != null) GizziSlashList(gizziList, text) { cmd -> text = "/${cmd.name} " }
        if (skillsOn) SkillSlashList(skills, text) { s -> text = "/${s.id} " }
        if (atOpen) AtPicker(
            sources = atSources,
            query = atQuery?.first.orEmpty(),
            tab = atTab,
            onTab = { atTab = it },
            onPick = ::pickAt,
            onClose = { atForced = null; atDismissedAt = atQuery?.second?.start },
            gate = botGate,
            onConnect = { connectApp = it.id },
        )
        connectApp?.let { id ->
            AtConnectDialog(id) {
                connectApp = null
                gizziScope.launch { atSources.refresh(skillsOn, context) }
                runCatching { inputFocus.requestFocus() }
            }
        }

        // Rest is one line. Focus or a draft opens the field without a pointer-focus ring.
        val cardCorner = composerCardCornerDp(rest)
        val cardBorderColor = if (focused && inputMode.inputMode == InputMode.Keyboard) c.borderStrong else c.borderSubtle
        // The card is a full rounded card with a full border; the tray halves sit behind it (Desktop ComposerDeck).
        val cardShape = RoundedCornerShape(cardCorner.dp)
        if (deck != ComposerDeck.None && topDeck != null) DeckTopTray(cardCorner = cardCorner, content = topDeck)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                // A shadow would show through glass as a grey box.
                .shadow(if (look.active || deckOpen || topDeck != null) 0.dp else 2.dp, cardShape, clip = false, ambientColor = Color.Black.copy(alpha = 0.04f), spotColor = Color.Black.copy(alpha = 0.04f))
                .background(look.fill(LookPart.Composer, c.bgPanel), cardShape)
                .border(BorderStroke(1.dp, cardBorderColor), cardShape)
                .zIndex(1f)
                .testTag("composerCard"),
        ) {
            // The model chip sits on the card's top border at the right (zero layout height, centred on the border).
            if (!rest) Row(
                Modifier.fillMaxWidth()
                    .layout { m, cs ->
                        val p = m.measure(cs.copy(minHeight = 0, maxHeight = androidx.compose.ui.unit.Constraints.Infinity))
                        layout(p.width, 0) { p.place(0, -p.height / 2) }
                    }
                    .padding(end = 16.dp),
                horizontalArrangement = Arrangement.End,
            ) {
                Row(
                    Modifier.height(24.dp).background(c.bgPanel, RoundedCornerShape(8.dp)).padding(horizontal = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Box(Modifier.wrapContentHeight(Alignment.CenterVertically, unbounded = true)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (agentChips != null) agentChips(false) else {
                                onOpenCode?.let { ControlGlyph(DesignR.drawable.ph_terminal, "Open Gizzi Code", "chatOpenCode", onClick = it) }
                                if (runtimeTarget == null) PlainChatRuntimeChip(models, iconOnly = false, terminalSwitch = terminalSwitch)
                                ModelChip(models = models, open = pickerOpen, iconOnly = false, runtimeName = runtimeTarget?.second, runtimeId = runtimeTarget?.first) { pickerOpen = true }
                            }
                            com.allternit.feature.chat.SubscriptionChip()
                        }
                    }
                }
            }
            // Pictures are a thumbnail strip (upload on attach, H1 while it runs); files and links stay pills in the text.
            val pictures = attachments.filter { it.isImage }
            if (pictures.isNotEmpty()) com.allternit.core.design.AttachmentThumbStrip(
                items = pictures.map { com.allternit.core.design.ThumbItem(it.id, it.name, it.uri, it.bytes) },
                uploads = attachmentUploads.mapNotNull { (id, st) ->
                    when (st) {
                        com.allternit.feature.chat.AttachmentUploadState.Uploading -> com.allternit.core.design.ThumbState.Uploading
                        is com.allternit.feature.chat.AttachmentUploadState.Uploaded -> com.allternit.core.design.ThumbState.Uploaded
                        is com.allternit.feature.chat.AttachmentUploadState.Failed -> com.allternit.core.design.ThumbState.Failed(st.message)
                        else -> null
                    }?.let { id to it }
                }.toMap(),
                onRemove = { a ->
                    Haptics.perform(view, Haptics.Kind.Tap)
                    onRemoveAttachment(a.id)
                    attachments.removeAll { it.id == a.id }
                },
                onRetry = onRetryAttachment,
            )
            // No chip row: toggles, attachments and mentions are pills inside the text (A16).
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                if (rest) ComposerPlusButton(open = plusOpen) { plusOpen = true }
                botChip?.let { b -> ComposerBotChip(b.name, Modifier.padding(start = if (rest) 0.dp else 12.dp)) { Haptics.perform(view, Haptics.Kind.Tap); botChip = null } }
                Box(Modifier.weight(1f).padding(start = if (rest) 0.dp else if (botChip != null) 6.dp else 16.dp, end = 16.dp, top = if (rest) 12.dp else 14.dp, bottom = if (rest) 12.dp else 4.dp)) {
                    val pillStyle = SpanStyle(color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)
                    val visual = remember(fieldValue.text, pillStyle, attachments.toList(), mentions.toList()) {
                        pillTransform(fieldValue.text, { ch -> ComposerTokenText.token(ch, attachments, mentions) }, pillStyle, pills)
                    }
                    if (text.isEmpty()) {
                        // Shown while the text holds only pinned pills, starting after them (hidden if they wrap).
                        val layout = pills.current()
                        val after = if (visual.text.isEmpty() || layout == null) 0f
                            else if (layout.getLineForOffset(visual.text.length - 1) == 0) layout.getBoundingBox(visual.text.length - 1).right else -1f
                        if (after >= 0f) Crossfade(targetState = placeholders[placeholderIndex % placeholders.size], animationSpec = tween(250), label = "placeholder") { p ->
                            Text(
                                p, color = c.textTertiary, fontSize = 16.sp, lineHeight = 24.sp,
                                maxLines = if (rest || after > 0f) 1 else 3, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(start = with(androidx.compose.ui.platform.LocalDensity.current) { after.toDp() }),
                            )
                        }
                    }
                    // Grows to six lines, then scrolls. The scroll sits outside the field so the pills drawn from its
                    // layout stay on their text.
                    val fieldScroll = rememberScrollState()
                    var viewport by remember { mutableIntStateOf(0) }
                    LaunchedEffect(fieldValue.selection, pills.layout, viewport) {
                        val l = pills.current() ?: return@LaunchedEffect
                        if (viewport <= 0) return@LaunchedEffect
                        val caret = l.getCursorRect(visual.offsetMapping.originalToTransformed(fieldValue.selection.end).coerceIn(0, l.layoutInput.text.length))
                        when {
                            caret.bottom > fieldScroll.value + viewport -> fieldScroll.scrollTo((caret.bottom - viewport).toInt())
                            caret.top < fieldScroll.value -> fieldScroll.scrollTo(caret.top.toInt())
                        }
                    }
                    val iconPainters = pills.runs.map { it.token.icon }.distinct().associateWith { id -> key(id) { painterResource(id) } }
                    val closePainter = painterResource(DesignR.drawable.ph_x)
                    // The tap handler outlives a composition: it reads the latest value through this.
                    val removePillAt = rememberUpdatedState<(Int) -> Unit> { i -> onEditorChange(ComposerTokenText.remove(fieldValue, i)) }
                    Box(Modifier.heightIn(max = 144.dp).onSizeChanged { viewport = it.height }.verticalScroll(fieldScroll)) {
                        BasicTextField(
                            value = fieldValue,
                            onValueChange = ::onEditorChange,
                            textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp, lineHeight = 24.sp, fontFamily = ShellSans),
                            cursorBrush = SolidColor(c.textPrimary),
                            maxLines = if (rest) 1 else Int.MAX_VALUE,
                            visualTransformation = VisualTransformation { visual },
                            onTextLayout = { pills.layout = it },
                            modifier = Modifier
                                .fillMaxWidth()
                                // A tap on a pill's ✕ removes it before the field sees the tap.
                                .pointerInput(Unit) {
                                    awaitEachGesture {
                                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                                        val hit = pills.closeHit(down.position, 8.dp.toPx(), 15.dp.toPx()) ?: return@awaitEachGesture
                                        down.consume()
                                        val up = waitForUpOrCancellation(PointerEventPass.Initial) ?: return@awaitEachGesture
                                        up.consume()
                                        removePillAt.value(hit.index)
                                    }
                                }
                                .drawPills(pills, iconPainters, closePainter, c.fillNeutral, c.borderSubtle, c.textPrimary, c.textSecondary)
                                .focusRequester(inputFocus)
                                .onFocusChanged { focused = it.isFocused; if (!it.isFocused) planNote = null }
                                .testTag("composerInput")
                                .semantics {
                                    contentDescription = "Message"
                                    // TalkBack: one "Remove <pill>" action per pill.
                                    customActions = pills.runs.map { run ->
                                        CustomAccessibilityAction("Remove ${run.token.label}") {
                                            onEditorChange(ComposerTokenText.remove(fieldValue, run.index)); true
                                        }
                                    }
                                },
                        )
                    }
                }
                // Rest has no hanging controls: icon chips and Tools share the input line.
                if (rest) {
                    if (agentChips != null) agentChips(true) else {
                        onOpenCode?.let { ControlGlyph(DesignR.drawable.ph_terminal, "Open Gizzi Code", "chatOpenCode", onClick = it) }
                        if (runtimeTarget == null) PlainChatRuntimeChip(models, iconOnly = true, terminalSwitch = terminalSwitch)
                        ModelChip(models = models, open = pickerOpen, iconOnly = true, runtimeName = runtimeTarget?.second, runtimeId = runtimeTarget?.first) { pickerOpen = true }
                    }
                    com.allternit.feature.chat.SubscriptionChip()
                    if (deck != ComposerDeck.None) ControlGlyph(DesignR.drawable.ph_sliders_horizontal,
                        "Show tools", "composerTools") { setDeckFolded(false) }
                }
            }
            DraftAudioRecovery(localDraft, text, dictationBase, dictationOriginal)
            if (dictation.isRecording) DictationPanel(
                level = dictation.micLevel,
                label = if (dictation.isFinishing) "Transcribing…" else dictation.status ?: "Listening",
                languages = if (speech?.canSwitchLanguage == true) speech else null,
                colors = com.allternit.feature.chat.voice.rememberDictationLineColors(dictationBot?.first, dictationBot?.second, c.fillNeutral.compositeOver(c.bgPrimary)),
                onCancel = { dictationDiscarded = true; dictation.cancel(); text = dictationBase },
                onStop = { dictation.stop() },
                onKeepMine = { dictationKept = true; dictation.stop() },
            )
            if (undoVisible && !dictation.isRecording) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                UndoDictationPill { dictationDiscarded = true; undoVisible = false; text = dictationBase }
            }
            if (!rest) Box(Modifier.fillMaxWidth().padding(horizontal = 8.dp).height(1.dp).background(c.borderSubtle))
            // Expanded composer line: add, Tools, dictation/voice and the turn controls.
            if (!rest) Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ComposerPlusButton(open = plusOpen) { plusOpen = true }
                // Guidance lives in the + sheet; the tag shows only when it isn't Full.
                com.allternit.feature.chat.LocalGuidance.current?.let { com.allternit.feature.chat.GuidanceTag(it) }
                Spacer(Modifier.weight(1f))
                if (deck != ComposerDeck.None) ControlGlyph(DesignR.drawable.ph_sliders_horizontal,
                    if (deckOpen) "Hide tools" else "Show tools", "composerTools") { setDeckFolded(!deckFolded) }
                // Plain chat: the usage meter sits in this row, before the mic (web ComposerUsageMeter slot).
                if (agentChips == null) com.allternit.feature.code.CodeUsageMeter(usageFraction) { usageSheet = true }
                if (dictationAvailable) ControlGlyph(
                    if (dictation.isRecording) DesignR.drawable.ph_microphone_fill else DesignR.drawable.ph_microphone,
                    if (dictation.isRecording) "Stop dictation" else "Dictate", "composerMic",
                    tint = if (dictation.isRecording) c.accentPrimary else null,
                ) { toggleDictation() }
                // The waiting games' Play button is never drawn (N20); it stays composed so it can tell an open game the reply is ready.
                com.allternit.feature.chat.games.WaitingGamesPlayButton(busy = isStreaming, anytime = false, hidden = true) // N20: no gamepad button on any composer (Home's composer is the standard)
                if (isStreaming) {
                    StreamingBars()
                    // Stop while a reply runs (iOS: square.fill on the neutral circle, label "Stop").
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .clip(CircleShape)
                            .background(c.fillNeutral)
                            .border(1.dp, c.borderSubtle, CircleShape)
                            .testTag("composerStop")
                            .clickable(role = Role.Button, onClickLabel = "Stop") {
                                Haptics.perform(view, Haptics.Kind.Tap)
                                onStop()
                            }
                            .semantics { contentDescription = "Stop" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(Modifier.size(12.dp).clip(RoundedCornerShape(2.dp)).background(c.textPrimary))
                    }
                } else if (hasDraft) {
                    // R68: Live stays visible beside Send while text is typed (Desktop ThreadComposer).
                    if (onVoiceMode != null) Box(
                        modifier = Modifier
                            .size(44.dp)
                            .clip(CircleShape)
                            .background(c.fillNeutral)
                            .border(1.dp, c.borderSubtle, CircleShape)
                            .testTag("composerVoice")
                            .clickable(role = Role.Button, onClickLabel = "Live") {
                                Haptics.perform(view, Haptics.Kind.Tap)
                                voiceOptionsOpen = true
                            }
                            .semantics { contentDescription = "Live" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_waveform), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
                    }
                    // One dark end slot (web): the call button while the box is empty, the send arrow once there is text.
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .alpha(if (canSend) 1f else 0.7f)
                            .clip(CircleShape)
                            .background(c.textPrimary)
                            .testTag("composerSend")
                            .clickable(role = Role.Button, onClickLabel = "Send message") { send() }
                            .semantics { contentDescription = "Send message" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_arrow_up), contentDescription = null, tint = c.bgPrimary, modifier = Modifier.size(18.dp))
                    }
                } else {
                    // The same slot, empty box: start a call (what the voice button did; look only).
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .alpha(if (onVoiceMode != null) 1f else 0.4f)
                            .clip(CircleShape)
                            .background(c.textPrimary)
                            .testTag("composerVoice")
                            .clickable(enabled = onVoiceMode != null, role = Role.Button, onClickLabel = "Start a call") {
                                Haptics.perform(view, Haptics.Kind.Tap)
                                voiceOptionsOpen = true
                            }
                            .semantics { contentDescription = "Start a call" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_waveform), contentDescription = null, tint = c.bgPrimary, modifier = Modifier.size(18.dp))
                    }
                }
            }
        }
        // Tools changes in place; reduced motion never animates the composer's height.
        if (armedMode != null && armedMode.startsSession && onStartArtifact != null && itCan.isNotEmpty()) {
            ItCanRow(itCan, onToggle = { k -> Haptics.perform(view, Haptics.Kind.Tap); itCan = itCan + (k to (itCan[k] != true)) }, modifier = Modifier.fillMaxWidth().padding(start = 4.dp, bottom = 2.dp))
        }
        if (deckOpen) {
            DeckBand(
                onHide = { setDeckFolded(true) },
                full = deck == ComposerDeck.Full,
                cardCorner = cardCorner,
                onTemplates = onTemplates,
                armed = armedMode,
                showPdf = onPickPdf != null,
                onPickMode = { m ->
                    Haptics.perform(view, Haptics.Kind.Tap)
                    if (m != null && m.picksFile) {
                        onPickPdf?.invoke()
                    } else {
                        agentMode = m?.id
                        itCan = if (m != null && m.startsSession) m.itCanDefaults() else emptyMap()
                    }
                },
            )
        }
    }

    if (dictationOnboarding) {
        com.allternit.feature.chat.voice.DictationOnboardingSheet(onDismiss = { dictationOnboarding = false }) {
            dictationOnboarding = false
            dictateWithPermission()
        }
    }

    // Enter language assistance from voice, without starting another pipeline.
    if (voiceOptionsOpen) androidx.compose.material3.AlertDialog(
        onDismissRequest = { voiceOptionsOpen = false },
        title = { Text(com.allternit.feature.chat.voice.SpeechCatalog.name) },
        text = { Text("Talk to Allternit or get help across languages.") },
        confirmButton = {
            androidx.compose.material3.TextButton(onClick = {
                voiceOptionsOpen = false
                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("allternit://interpret")).setPackage(context.packageName))
            }) { Text(com.allternit.feature.chat.voice.SpeechCatalog.modes.getValue("translation")) }
        },
        dismissButton = {
            androidx.compose.material3.TextButton(onClick = { voiceOptionsOpen = false; startVoice() }) { Text(com.allternit.feature.chat.voice.SpeechCatalog.modes.getValue("conversation")) }
        },
    )

    if (watchSheet) WatchEventSheet(watchSessionId, onDismiss = { watchSheet = false })
    if (usageSheet) com.allternit.feature.settings.UsageHybridSheet(onDismiss = { usageSheet = false })
    if (plusOpen) {
        PlusSheet(
            showWatch = true,
            driveSessionId = watchSessionId?.takeIf { !it.startsWith("android-local-") && !com.allternit.feature.chat.PlanThreadClient.isThreadId(it) },
            onWatchEvent = { plusOpen = false; watchSheet = true },
            onBotTemplates = if (onCreateBot != null) onTemplates?.let { t -> { plusOpen = false; t() } } else null,
            onCreateBot = onCreateBot?.let { cb -> { plusOpen = false; cb() } },
            noComputer = noComputer,
            webSearch = webSearch,
            research = research,
            onWebSearch = {
                webSearch = it
                prefs.edit().putBoolean("composer-web-search", it).apply()
            },
            onResearch = {
                research = it
                prefs.edit().putBoolean("composer-research", it).apply()
            },
            attachBlockedHint = if (runtimeTarget != null) RUNTIME_TEXT_ONLY_HINT else null,
            onAttach = { a ->
                attachments += a
                onStageAttachment(a, models.selectedId)
            },
            // + > Use rows go into the message as @ (A17): Skills, Connectors and Artifacts open the @ picker on
            // that tab. Plugins still opens its page (no plugin source for the picker yet).
            onServerSkills = if (skillsOn && skills.isNotEmpty()) ({
                plusOpen = false
                openAt(AtTab.Skills)
            }) else null,
            onOpenSection = { row ->
                plusOpen = false
                when (row.id) {
                    "connectors" -> openAt(AtTab.Connectors)
                    "artifacts-library" -> openAt(AtTab.Artifacts)
                    else -> onOpenSection(row)
                }
            },
            onDismiss = { plusOpen = false },
        )
    }
    if (pickerOpen) {
        ModelPickerSheet(models = models, onOpenSection = { row ->
            pickerOpen = false
            onOpenSection(row)
        }, onDismiss = { pickerOpen = false })
    }
}

/**
 * The bot a message goes to (web ComposerAgentChip): its name, the main bot's A:// drawn as the pixel mark,
 * and a ✕ that is always visible with its own 32dp hit area.
 */
@Composable
private fun ComposerBotChip(name: String, modifier: Modifier = Modifier, onRemove: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier.height(28.dp).clip(CircleShape).background(c.fillNeutral).border(1.dp, c.borderSubtle, CircleShape)
            .padding(start = 10.dp).testTag("composerBotChip").semantics(mergeDescendants = true) { contentDescription = "To $name" },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        com.allternit.core.design.BotNameText(name, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.widthIn(max = 140.dp))
        Box(
            Modifier.size(32.dp, 28.dp).clickable(role = Role.Button, onClickLabel = "Remove $name", onClick = onRemove).testTag("composerBotChipRemove"),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(DesignR.drawable.ph_x), contentDescription = "Remove $name", tint = c.textSecondary, modifier = Modifier.size(11.dp)) }
    }
}

/** A 44dp glyph button in the controls row (iOS micButton / voiceButton). */
@Composable
private fun ControlGlyph(icon: Int, label: String, testTag: String, enabled: Boolean = true, tint: Color? = null, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        modifier = Modifier
            .size(44.dp)
            .clip(CircleShape)
            .testTag(testTag)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = label, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = tint ?: c.textSecondary.copy(alpha = if (enabled) 1f else 0.4f), modifier = Modifier.size(20.dp))
    }
}

/** Model chip: the matrix mark, the model's short name or "Pick a brain", and ▾ (iOS modelChip). */
@Composable
private fun ModelChip(models: ModelStore, open: Boolean, iconOnly: Boolean = false, runtimeName: String? = null, runtimeId: String? = null, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val turn by animateFloatAsState(if (open) 180f else 0f, tween(180), label = "chipTurn")
    // A runtime target (To: Claude Code) brings its own model: the chip names the runtime and has no picker.
    val label = runtimeName ?: models.chipLabel
    Row(
        modifier = Modifier
            .heightIn(min = 44.dp)
            .widthIn(min = if (iconOnly) 44.dp else 0.dp)
            .clip(RoundedCornerShape(10.dp))
            .testTag("composerModelChip")
            .then(if (runtimeName == null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .semantics(mergeDescendants = true) { contentDescription = if (runtimeName != null) "$runtimeName uses its own model" else "Model: $label" }
            .padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally),
    ) {
        if (runtimeName != null) {
            // The runtime's own logo (Claude Code = Claude mark); no official logo = the neutral terminal glyph.
            com.allternit.core.design.ProviderLogoMark(vendorBotLogoKeyOf(runtimeId ?: runtimeName), 18.dp)
            if (!iconOnly) Text(label, color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 150.dp))
        } else if (models.isLoading && models.chatModels.isEmpty()) {
            CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
            if (!iconOnly) Text("Loading...", color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
        } else {
            Box(
                Modifier
                    .size(20.dp)
                    .clip(RoundedCornerShape(6.dp))
                    .background(c.fillNeutral)
                    .border(1.dp, c.borderSubtle, RoundedCornerShape(6.dp)),
                contentAlignment = Alignment.Center,
            ) { MatrixLogo(size = 18.dp) }
            if (!iconOnly) Text(label, color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 150.dp))
        }
        if (!iconOnly && runtimeName == null) Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_down), contentDescription = null, tint = c.textSecondary.copy(alpha = 0.8f), modifier = Modifier.size(10.dp).rotate(turn))
    }
}

/** The grey card above the composer: the swipe tip, or the no-computer chip (one at a time). */
@Composable
private fun NoticeCard(
    icon: Int, title: String, detail: String?, testTag: String, dismissLabel: String, onDismiss: () -> Unit,
    /** The main composer's card (item 57): a full 1dp BorderSubtle outline and 8dp to the row below. The Code composer keeps the plain card. */
    outlined: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(bottom = if (outlined) 8.dp else 6.dp)
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(c.fillNeutral)
            .then(if (outlined) Modifier.border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)) else Modifier)
            .testTag(testTag)
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // Panel A: the glyph sits in a circle.
        Box(Modifier.size(28.dp).clip(CircleShape).background(c.bgPrimary), contentAlignment = Alignment.Center) {
            Icon(painterResource(icon), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
        }
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Text(title, color = c.textPrimary, fontSize = 14.sp, lineHeight = 18.sp, maxLines = 2, fontWeight = if (detail != null) FontWeight.SemiBold else FontWeight.Normal)
            if (detail != null) Text(detail, color = c.textSecondary, fontSize = 13.sp, lineHeight = 17.sp)
        }
        Box(
            modifier = Modifier
                .size(44.dp)
                .clickable(role = Role.Button, onClickLabel = dismissLabel, onClick = onDismiss)
                .semantics { contentDescription = dismissLabel },
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
        }
    }
}

/** "On <phone>" with ✕ (iOS PhoneArmedChip): the next send runs on this phone. */
@Composable
private fun PhoneArmedChip(onClear: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier
            .clip(CircleShape)
            .background(c.fillNeutral)
            .testTag("composerPhoneChip")
            .padding(start = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(painterResource(com.allternit.core.design.R.drawable.ph_device_mobile), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(12.dp))
        Text("On this phone", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        Box(Modifier.size(32.dp).clickable(role = Role.Button, onClickLabel = "Don't run on this phone", onClick = onClear), contentAlignment = Alignment.Center) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), contentDescription = "Don't run on this phone", tint = c.textPrimary, modifier = Modifier.size(10.dp))
        }
    }
}

/** The official icon a runtime id draws: a vendor bot wears its vendor pack's mark when it has none of its own. */
private fun vendorBotLogoKeyOf(id: String): String {
    val e = com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.firstOrNull { it.id == id }
    return com.allternit.core.design.vendorBotLogoKey(id, e?.gatewayPack, e?.vendor)
}

/** Contract E: "To: <runtime> ✕". The target stays until the X clears it, then sends go to the chat's own assistant again. */
@Composable
private fun RuntimeTargetChip(id: String, name: String, onClear: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier
            .clip(CircleShape)
            .background(c.fillNeutral)
            .testTag("composerRuntimeChip")
            .padding(start = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        com.allternit.core.design.ProviderLogoMark(vendorBotLogoKeyOf(id), 16.dp)
        Text("To: $name", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
        Box(Modifier.size(32.dp).clickable(role = Role.Button, onClickLabel = "Send to Allternit again", onClick = onClear), contentAlignment = Alignment.Center) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), contentDescription = "Clear runtime target", tint = c.textPrimary, modifier = Modifier.size(10.dp))
        }
    }
}

/**
 * The bottom half of the deck tray (Desktop ComposerDeck DECK_TRAY_SURFACE): card width, the card's fill and
 * border, rounded bottom 18, no top border, tucked 1.5 radii (27) under the card with DeckVisible (40 dp) showing (the same on the
 * full Home composer). Row: "Agent mode" + its description | "Templates", both opening upward.
 */
@Composable
private fun DeckBand(
    /** With no tab while open, TalkBack folds the band from here (iOS accessibilityAction "Hide tools"). */
    onHide: () -> Unit,
    /** The Home full composer: a 16 inset (else 12). Both decks show the same DeckVisible. */
    full: Boolean,
    /** The live card corner in dp; the band's tuck derives from it. */
    cardCorner: Int,
    armed: DeckMode?,
    onPickMode: (DeckMode?) -> Unit,
    onTemplates: (() -> Unit)?,
    /** PDF opens a file picker; hidden when the host cannot provide one. */
    showPdf: Boolean,
) {
    val c = AllternitTheme.colors
    var menu by remember { mutableStateOf(false) }
    var templates by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(bottomStart = 18.dp, bottomEnd = 18.dp)
    val border = c.borderSubtle
    val tuck = deckTuckDp(cardCorner)
    // With no mode armed the deck shows Agent (auto), what a send uses.
    val shown = armed ?: DeckModes.firstOrNull { it.id == "agent" } ?: DeckModes.firstOrNull()
    val inset = if (full) 16.dp else 12.dp
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .layout { m, cs ->
                val t = tuck.dp.roundToPx()
                val p = m.measure(cs)
                layout(p.width, (p.height - t).coerceAtLeast(0)) { p.place(0, -t) }
            }
            .zIndex(0f)
            .clip(shape)
            .background(c.bgPanel)
            .drawBehindOutline(border, 18.dp)
            .height(tuck.dp + DeckVisible)
            .padding(start = inset, end = inset, top = tuck.dp)
            .semantics { customActions = listOf(CustomAccessibilityAction("Hide tools") { onHide(); true }) }
            .testTag("composerDeck"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (shown != null) {
            val (detail, tag) = shown.deckLine
            Box(Modifier.weight(1f, fill = false)) {
                Row(
                    modifier = Modifier
                        .heightIn(min = 26.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .testTag("deckMode")
                        .clickable(role = Role.Button, onClickLabel = "Change mode") { menu = true }
                        .semantics(mergeDescendants = true) { contentDescription = "Agent mode: ${shown.label}, $detail, makes $tag. Change mode" }
                        .padding(horizontal = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (shown.id == "agent") Icon(painterResource(DesignR.drawable.ph_diamond_fill), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(12.dp))
                    else androidx.compose.foundation.Image(painterResource(shown.icon), contentDescription = null, modifier = Modifier.size(14.dp))
                    Text(if (shown.id == "agent") "Agent mode" else shown.label, color = if (armed == null) c.textPrimary else (armed.color ?: c.textPrimary), fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
                    Icon(painterResource(DesignR.drawable.ph_caret_up), contentDescription = null, tint = c.textSecondary.copy(alpha = 0.6f), modifier = Modifier.size(8.dp))
                    Text(detail, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                }
                if (menu) DeckModeMenu(armed, showPdf, onDismiss = { menu = false }, onPickMode = onPickMode)
            }
            Text("|", color = c.textSecondary.copy(alpha = 0.4f), fontSize = 11.sp, modifier = Modifier.heightIn(min = 26.dp).wrapContentHeight(Alignment.CenterVertically))
            Box {
                Row(
                    modifier = Modifier
                        .heightIn(min = 26.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .testTag("deckTemplates")
                        .clickable(role = Role.Button, onClickLabel = "Templates") { if (onTemplates != null) onTemplates() else templates = true }
                        .padding(horizontal = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_squares_four), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(12.dp))
                    Text("Templates", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, softWrap = false)
                    Icon(painterResource(DesignR.drawable.ph_caret_up), contentDescription = null, tint = c.textSecondary.copy(alpha = 0.6f), modifier = Modifier.size(8.dp))
                }
                if (templates) androidx.compose.ui.window.Popup(
                    popupPositionProvider = DeckMenuUp,
                    onDismissRequest = { templates = false },
                    properties = androidx.compose.ui.window.PopupProperties(focusable = true),
                ) {
                    val menuShape = RoundedCornerShape(16.dp)
                    Column(
                        Modifier.padding(bottom = 6.dp).width(240.dp).shadow(8.dp, menuShape).clip(menuShape)
                            .background(c.bgPrimary).border(1.dp, c.borderSubtle, menuShape).padding(16.dp).testTag("deckTemplatesMenu"),
                    ) {
                        Text("No templates for ${shown.label} yet", color = c.textSecondary, fontSize = 13.sp)
                    }
                }
            }
        }
    }
}

/**
 * The top half of the tray (Desktop TOP_DECK_JOIN), only in an open bot session: card width, the card's fill and
 * border, rounded top 18, no bottom border, tucked 27 behind the card's top with DeckVisible (40 dp) showing.
 * Padding 6 bottom, 8 sides, 6 top.
 */
@Composable
private fun DeckTopTray(cardCorner: Int, content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    val tuck = deckTuckDp(cardCorner)
    val shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .layout { m, cs ->
                val t = tuck.dp.roundToPx()
                val p = m.measure(cs)
                layout(p.width, (p.height - t).coerceAtLeast(0)) { p.place(0, 0) }
            }
            .zIndex(0f)
            .clip(shape)
            .background(c.bgPanel)
            .drawBehindTopOutline(c.borderSubtle, 18.dp)
            .height(tuck.dp + DeckVisible)
            // The tab row sits above the model chip, which rises 12 dp over the card's top edge.
            .padding(start = 8.dp, end = 8.dp, top = 2.dp, bottom = tuck.dp + DeckChipRise)
            .testTag("composerTopDeck"),
        contentAlignment = Alignment.CenterStart,
    ) { content() }
}

/** The one visible height of both tray halves (iOS DeckGeometry.visible); the tuck sits behind the card on top of it. */
internal val DeckVisible = 40.dp

/** How far the model chip rises over the card's top edge; the top tabs clear it. */
private val DeckChipRise = 14.dp

/** Opens the popup above its anchor (the chip), kept inside the window. */
private object DeckMenuUp : androidx.compose.ui.window.PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: androidx.compose.ui.unit.IntRect,
        windowSize: androidx.compose.ui.unit.IntSize,
        layoutDirection: androidx.compose.ui.unit.LayoutDirection,
        popupContentSize: androidx.compose.ui.unit.IntSize,
    ): androidx.compose.ui.unit.IntOffset {
        val x = anchorBounds.left.coerceIn(0, (windowSize.width - popupContentSize.width).coerceAtLeast(0))
        val y = (anchorBounds.top - popupContentSize.height).coerceAtLeast(0)
        return androidx.compose.ui.unit.IntOffset(x, y)
    }
}

/** The Agent mode menu: opens UP from the chip; each row has the label, its detail and the artifact it makes. */
@Composable
private fun DeckModeMenu(armed: DeckMode?, showPdf: Boolean, onDismiss: () -> Unit, onPickMode: (DeckMode?) -> Unit) {
    val c = AllternitTheme.colors
    val menuShape = RoundedCornerShape(16.dp)
    androidx.compose.ui.window.Popup(
        popupPositionProvider = DeckMenuUp,
        onDismissRequest = onDismiss,
        properties = androidx.compose.ui.window.PopupProperties(focusable = true),
    ) {
        Column(
            Modifier
                .padding(bottom = 6.dp)
                .width(300.dp)
                .heightIn(max = 320.dp)
                .shadow(8.dp, menuShape)
                .clip(menuShape)
                .background(c.bgPrimary)
                .border(1.dp, c.borderSubtle, menuShape)
                .verticalScroll(rememberScrollState())
                .padding(vertical = 6.dp)
                .testTag("deckModeMenu"),
        ) {
            DeckModes.filter { !it.picksFile || showPdf }.forEach { m ->
                val checked = if (m.id == "agent") armed == null else armed?.id == m.id
                val (detail, tag) = m.deckLine
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("deckMode${m.id}")
                        .clickable(role = Role.Button) {
                            onDismiss()
                            onPickMode(if (m.id == "agent") null else m)
                        }
                        .heightIn(min = 48.dp)
                        .padding(horizontal = 16.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    androidx.compose.foundation.Image(painterResource(m.icon), contentDescription = null, modifier = Modifier.size(24.dp))
                    Column(Modifier.weight(1f)) {
                        Text(m.label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1)
                        Text("$detail \u00B7 $tag", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (checked) Icon(painterResource(DesignR.drawable.ph_check), contentDescription = "On", tint = c.textPrimary, modifier = Modifier.size(14.dp))
                }
            }
        }
    }
}

/** The composer card's corner radius in dp: pill-like at rest, 18 once expanded. The one source for the card and the deck tuck. */
internal fun composerCardCornerDp(rest: Boolean): Int = if (rest) 28 else 18

/** How far the deck band tucks under the card: 1.5 card radii, rounded up, so no corner notch shows. */
internal fun deckTuckDp(cardCorner: Int): Int = kotlin.math.ceil(cardCorner * 1.5).toInt()

/** The band is as wide as the card: no side inset (the old mockup's 6dp inset was the gap). */
internal const val deckBandHorizontalInsetDp: Int = 0

/** The card outline with no bottom edge (the deck band continues it): sides and rounded top. */
private fun Modifier.drawBehindTopOutline(color: Color, corner: androidx.compose.ui.unit.Dp): Modifier = this.then(
    Modifier.drawBehind {
        val r = corner.toPx()
        val w = 1.dp.toPx()
        val path = androidx.compose.ui.graphics.Path().apply {
            moveTo(w / 2, size.height)
            lineTo(w / 2, r)
            arcTo(androidx.compose.ui.geometry.Rect(w / 2, w / 2, 2 * r, 2 * r), 180f, 90f, false)
            lineTo(size.width - r, w / 2)
            arcTo(androidx.compose.ui.geometry.Rect(size.width - 2 * r, w / 2, size.width - w / 2, 2 * r), 270f, 90f, false)
            lineTo(size.width - w / 2, size.height)
        }
        drawPath(path, color, style = androidx.compose.ui.graphics.drawscope.Stroke(width = w))
    },
)

/** The band's outline: both sides and the rounded bottom, no top edge (iOS DeckOutline). */
private fun Modifier.drawBehindOutline(color: Color, radius: androidx.compose.ui.unit.Dp): Modifier = this.then(
    Modifier.drawBehind {
        val r = radius.toPx()
        val w = 1.dp.toPx()
        val path = androidx.compose.ui.graphics.Path().apply {
            moveTo(w / 2, 0f)
            lineTo(w / 2, size.height - r)
            arcTo(androidx.compose.ui.geometry.Rect(w / 2, size.height - 2 * r, 2 * r, size.height - w / 2), 180f, -90f, false)
            lineTo(size.width - r, size.height - w / 2)
            arcTo(androidx.compose.ui.geometry.Rect(size.width - 2 * r, size.height - 2 * r, size.width - w / 2, size.height - w / 2), 90f, -90f, false)
            lineTo(size.width - w / 2, 0f)
        }
        drawPath(path, color, style = androidx.compose.ui.graphics.drawscope.Stroke(width = w))
    },
)

/** One filled add control, shared by the rest and open composer. */
@Composable
private fun ComposerPlusButton(open: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    // Polish 6.6: the plus turns 45 degrees into an x while the sheet is open (instant with animations off).
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val reduced = remember(ctx) { android.provider.Settings.Global.getFloat(ctx.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    val turn by animateFloatAsState(if (open) 45f else 0f, if (reduced) tween(0) else tween(250), label = "plusTurn")
    Box(Modifier.padding(6.dp).size(44.dp).clip(CircleShape).background(c.textPrimary)
        .testTag("composerPlus").clickable(role = Role.Button, onClickLabel = "Add to chat", onClick = onClick),
        contentAlignment = Alignment.Center) {
        Icon(painterResource(DesignR.drawable.ph_plus), "Add to chat", tint = c.bgPrimary, modifier = Modifier.size(20.dp).graphicsLayer { rotationZ = turn })
    }
}

/** Three small bars beside Stop while a turn runs (iOS StreamingBars). */
@Composable
private fun StreamingBars() {
    val c = AllternitTheme.colors
    val t = rememberInfiniteTransition(label = "bars")
    Row(Modifier.height(16.dp), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        repeat(3) { i ->
            val h by t.animateFloat(6f, 16f, infiniteRepeatable(tween(500, delayMillis = i * 180), RepeatMode.Reverse), label = "bar$i")
            Box(Modifier.width(2.dp).height(h.dp).clip(CircleShape).background(c.textPrimary))
        }
    }
}


/** What the Code composer's deck row opens (iOS CodeDeckRow): the computer, the usage screen, the shell, the file attach. */
internal class CodeComposerActions(
    val host: com.allternit.feature.code.CodeHost,
    val onTerminal: () -> Unit,
    val onFiles: () -> Unit,
    val onComputer: () -> Unit,
    val onUsage: () -> Unit,
)

private val CodeCoral = Color(0xFFD97757)

/**
 * The Code launch composer (iOS CodeLaunchComposer): the computer chip, the prompt edge (dashed
 * rules with the model ▾ and a status dot), the `❯` prompt in monospace with + · voice · Return,
 * a dashed hairline, then the deck row (environment · folder · terminal). No card, no deck band.
 */
@Composable
internal fun CodeLaunchComposer(
    models: ModelStore,
    noComputer: Boolean,
    actions: CodeComposerActions,
    onSend: (ComposerDraft) -> Unit,
    onOpenSection: (RailRow) -> Unit,
) {
    val inputMode = LocalInputModeManager.current
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val view = LocalView.current
    var text by rememberSaveable { mutableStateOf("") }
    var focused by remember { mutableStateOf(false) }
    var pickerOpen by remember { mutableStateOf(false) }
    val bannerDismissal = com.allternit.core.design.rememberComputerBannerDismissed(noComputer)
    val chipDismissed = bannerDismissal.dismissed
    val trimmed = text.trim()
    val deck = com.allternit.feature.code.rememberCodeDeck(actions.host)
    LaunchedEffect(Unit) { models.load() }
    // The plan window the deck's usage meter fills from (iOS UsageStore, `GET /api/v1/me/usage`).
    var planFraction by remember { mutableStateOf<Double?>(null) }
    LaunchedEffect(Unit) {
        com.allternit.feature.billing.StoreBillingClient.usage()?.let { u ->
            planFraction = if (u.weeklyLimit > 0) u.weeklyUsed / u.weeklyLimit else 0.0
        }
    }
    val dictation = rememberDraftListener(actions.host)
    var dictationOriginal by remember { mutableStateOf("") }
    var dictationBase by remember { mutableStateOf("") }
    androidx.compose.runtime.DisposableEffect(dictation) { onDispose { dictation.cancel() } }
    LaunchedEffect(dictation) {
        androidx.compose.runtime.snapshotFlow { dictation.transcript }.collect { t -> if (t.isNotEmpty()) text = dictationBase + t }
    }
    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            dictationOriginal = text
            dictationBase = if (text.isEmpty() || text.endsWith(" ")) text else "$text "
            dictation.start()
        }
    }
    fun toggleDictation() {
        Haptics.perform(view, Haptics.Kind.Tap)
        if (dictation.isRecording) dictation.stop()
        else if (com.allternit.feature.chat.voice.hasMicPermission(context)) {
            com.allternit.feature.chat.voice.VoicePrefs.load(context)
            dictationOriginal = text
            dictationBase = if (text.isEmpty() || text.endsWith(" ")) text else "$text "
            dictation.start()
        } else micPermission.launch(android.Manifest.permission.RECORD_AUDIO)
    }
    fun send() {
        if (trimmed.isEmpty()) return
        if (models.selectedId.isNullOrEmpty()) { pickerOpen = true; return }
        dictation.cancel()
        Haptics.perform(view, Haptics.Kind.Tap)
        val draft = ComposerDraft(text = trimmed, modelId = com.allternit.feature.bots.runtimes.runtimeChatModelId(com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId, models.selectedId), modelLabel = models.chipLabel, effort = models.selected?.let { models.level(it) })
        text = ""
        onSend(draft)
    }
    val border = if (focused && inputMode.inputMode == InputMode.Keyboard) c.borderStrong else c.borderSubtle
    Column(
        Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .imePadding()
            .padding(start = ComposerPlacement.side, end = ComposerPlacement.side, top = ComposerPlacement.top, bottom = ComposerPlacement.bottom)
            .testTag("codeComposer"),
    ) {
        AnimatedVisibility(visible = noComputer && !chipDismissed && !focused, enter = fadeIn(), exit = fadeOut()) {
            NoticeCard(
                icon = DesignR.drawable.ph_desktop,
                title = NoComputerCopy.TITLE,
                detail = NoComputerCopy.DETAIL,
                testTag = "composerComputerChip",
                dismissLabel = "Dismiss",
                onDismiss = { bannerDismissal.dismiss() },
            )
        }
        DraftAudioRecovery(dictation.replayable(), text, dictationBase, dictationOriginal)
        LocalComposerOrbs.current(false, false, null)
        // The prompt edge: rules, the model ▾, the status dot.
        Row(Modifier.fillMaxWidth().height(36.dp).zIndex(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            // B1: the context meter on the rule, left; the model and This computer on the right.
            com.allternit.feature.code.CodeUsageMeter(planFraction, actions.onUsage)
            DashedRule(border, Modifier.weight(1f))
            // The same Runtime·Brain sheet as the main chat chip; this look is only its trigger.
            PlainChatRuntimeChip(models, codeTarget = true, trigger = { onClick ->
                Row(
                    Modifier
                        .heightIn(min = 36.dp)
                        .testTag("codeModelChip")
                        .clickable(role = Role.Button, onClickLabel = "Model: ${models.chipLabel}") { onClick() },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    MatrixLogo(size = 14.dp)
                    Text(models.chipLabel, color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.Medium, fontFamily = FontFamily.Monospace, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 200.dp))
                    Icon(painterResource(DesignR.drawable.ph_caret_down), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(9.dp))
                }
            })
            com.allternit.feature.code.CodeComputerChip(deck)
            DashedRule(border, Modifier.width(10.dp))
        }
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 6.dp),
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Box(
                Modifier.padding(vertical = 6.dp).size(44.dp).clip(CircleShape).background(c.textPrimary).testTag("codeAttach")
                    .clickable(role = Role.Button, onClickLabel = "Add to chat") { deck.openPlus() },
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(DesignR.drawable.ph_plus), contentDescription = "Add to chat", tint = c.bgPrimary, modifier = Modifier.size(18.dp)) }
            Row(Modifier.weight(1f).padding(start = 12.dp, end = 4.dp, top = 9.dp, bottom = 9.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("❯", color = CodeCoral, fontSize = 15.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace, lineHeight = 22.sp)
                Box(Modifier.weight(1f)) {
                    if (text.isEmpty()) Text("Describe a task...", color = c.textTertiary, fontSize = 16.sp, lineHeight = 22.sp, fontFamily = FontFamily.Monospace)
                    BasicTextField(
                        value = text,
                        onValueChange = { text = it },
                        textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp, lineHeight = 22.sp, fontFamily = FontFamily.Monospace),
                        cursorBrush = SolidColor(CodeCoral),
                        maxLines = 6,
                        modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }.testTag("composerInput").semantics { contentDescription = "Describe a task" },
                    )
                }
            }
            Row(Modifier.padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                // Code's + has no This chat group, so the icon stays here.
                com.allternit.feature.chat.GuidanceTag(remember { com.allternit.feature.chat.GuidanceHost(null) }, always = true, short = true)
                Box(
                    Modifier.size(40.dp).testTag("codeVoice").clickable(role = Role.Button, onClickLabel = if (dictation.isRecording) "Stop voice input" else "Start voice mode") { toggleDictation() },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_waveform), contentDescription = null, tint = if (dictation.isRecording) CodeCoral else c.textSecondary, modifier = Modifier.size(16.dp)) }
                // Play shows before typing starts, never over a draft (iOS CodeLaunchComposer). Nothing runs on the launch screen.
                com.allternit.feature.chat.games.WaitingGamesPlayButton(busy = false, anytime = true, hidden = trimmed.isNotEmpty())
                if (trimmed.isNotEmpty()) {
                    // A terminal runs on Enter: the run key is the Return key.
                    Box(
                        Modifier.size(40.dp).clip(RoundedCornerShape(6.dp)).background(CodeCoral).testTag("composerSend")
                            .clickable(role = Role.Button, onClickLabel = "Send") { send() },
                        contentAlignment = Alignment.Center,
                    ) { Icon(painterResource(DesignR.drawable.ph_arrow_elbow_down_left), contentDescription = "Send", tint = Color.White, modifier = Modifier.size(16.dp)) }
                }
            }
        }
        // B1: folder · branch · worktree and usage show under the composer only while typing or focused.
        com.allternit.feature.code.CodeContextLine(deck, planFraction, visible = focused || trimmed.isNotEmpty())
    }
    com.allternit.feature.code.CodeDeckSheets(deck, onOpenTerminal = actions.onTerminal, onConnect = actions.onComputer, onFiles = actions.onFiles)
    if (pickerOpen) {
        ModelPickerSheet(models = models, onOpenSection = { row -> pickerOpen = false; onOpenSection(row) }, onDismiss = { pickerOpen = false })
    }
}

/** A 1dp dashed rule, 3 on 3 off (iOS DashedHairline). */
@Composable
private fun DashedRule(color: Color, modifier: Modifier) {
    Canvas(modifier.height(1.dp)) {
        drawLine(color, androidx.compose.ui.geometry.Offset(0f, 0.5f), androidx.compose.ui.geometry.Offset(size.width, 0.5f), strokeWidth = 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 3.dp.toPx())))
    }
}

/** The display name of a content Uri (OpenableColumns), else its last path segment. */
internal fun displayName(context: Context, uri: Uri): String {
    runCatching {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0)?.takeIf { it.isNotBlank() }?.let { return it }
        }
    }
    return uri.lastPathSegment ?: "File"
}

// MARK: - Inline tokens (A16, mirrors iOS #3365)

/** A + sheet Turn on toggle, shown as a pill at the start of the text while it is on. */
internal enum class ComposerToggle(val label: String, val icon: Int) {
    WebSearch("Web search", DesignR.drawable.ph_globe),
    Research("Research", DesignR.drawable.ph_magnifying_glass),
    Memory("Memory", DesignR.drawable.ph_brain),
}

/** An @ mention picked from the @ picker or + Use. On send it is the same "@Name" text the backend already reads. */
internal data class ComposerMention(val kind: Kind, val id: String, val name: String) {
    enum class Kind { Connector, Skill, Plugin, Artifact, Bot }

    val icon: Int
        get() = when (kind) {
            Kind.Connector -> DesignR.drawable.ph_plugs_connected
            Kind.Skill -> DesignR.drawable.ph_graduation_cap
            Kind.Plugin -> DesignR.drawable.ph_puzzle_piece
            Kind.Artifact -> DesignR.drawable.ph_file_text
            Kind.Bot -> DesignR.drawable.ph_user_circle
        }

    val wireText: String get() = "@$name"
}

/** One pill inside the composer text. */
internal sealed interface ComposerToken {
    val label: String
    val icon: Int

    data class Toggle(val toggle: ComposerToggle) : ComposerToken {
        override val label get() = toggle.label
        override val icon get() = toggle.icon
    }

    data class Mention(val mention: ComposerMention) : ComposerToken {
        override val label get() = mention.name
        override val icon get() = mention.icon
    }

    /** A staged attachment: an attached artifact (sent as its text line) or a photo, file or GitHub link (uploaded). */
    data class Attached(val attachment: ComposerAttachment) : ComposerToken {
        override val label get() = attachment.name
        override val icon: Int
            get() = when (attachment.kind) {
                "photo", "camera" -> DesignR.drawable.ph_image
                "github" -> DesignR.drawable.ph_link
                "artifact" -> com.allternit.feature.artifacts.ArtifactKinds.icon(attachment.artifactKind.orEmpty())
                else -> DesignR.drawable.ph_file_text
            }
    }
}

/**
 * The editor's text model. Each pill is one private-use character in the field's [TextFieldValue], so a single
 * backspace removes the whole pill and the keyboard never edits inside one. Toggles and attachments are kept at the
 * start of the text ("pinned"); mentions sit where they were picked. [wire] gives the plain text the composer has
 * always sent: pinned pills dropped (they travel as flags and the artifact line), each mention as "@Name".
 */
internal object ComposerTokenText {
    private const val TOGGLE = ''
    private const val ATTACHED = ''
    private const val MENTION = ''
    private const val END = ''

    fun isMarker(c: Char) = c in TOGGLE until END
    private fun isPinned(c: Char) = c in TOGGLE until MENTION

    fun marker(token: ComposerToken, attachments: List<ComposerAttachment>, mentions: List<ComposerMention>): Char? = when (token) {
        is ComposerToken.Toggle -> TOGGLE + token.toggle.ordinal
        is ComposerToken.Attached -> attachments.indexOfFirst { it === token.attachment }.takeIf { it in 0 until 0x300 }?.let { ATTACHED + it }
        is ComposerToken.Mention -> mentions.indexOf(token.mention).takeIf { it in 0 until 0x400 }?.let { MENTION + it }
    }

    fun token(c: Char, attachments: List<ComposerAttachment>, mentions: List<ComposerMention>): ComposerToken? = when (c) {
        in TOGGLE until ATTACHED -> ComposerToggle.entries.getOrNull(c - TOGGLE)?.let { ComposerToken.Toggle(it) }
        in ATTACHED until MENTION -> attachments.getOrNull(c - ATTACHED)?.let { ComposerToken.Attached(it) }
        in MENTION until END -> mentions.getOrNull(c - MENTION)?.let { ComposerToken.Mention(it) }
        else -> null
    }

    /** The text a send carries. */
    fun wire(text: String, mentions: List<ComposerMention>): String {
        if (text.none(::isMarker)) return text
        val out = StringBuilder()
        for (c in text) when {
            !isMarker(c) -> out.append(c)
            c >= MENTION -> mentions.getOrNull(c - MENTION)?.let { out.append(it.wireText) }
        }
        return out.toString()
    }

    /** Plain text (a prefill, dictation, a failed send) as editor text: each "@Name" of a known mention becomes its pill; caret at the end. */
    fun fromWire(text: String, mentions: List<ComposerMention>): TextFieldValue {
        var out = text.filterNot(::isMarker)
        mentions.withIndex().sortedByDescending { it.value.name.length }.forEach { (i, m) ->
            val needle = m.wireText
            var from = 0
            while (true) {
                val at = out.indexOf(needle, from)
                if (at < 0) break
                val end = at + needle.length
                if (end >= out.length || !out[end].isLetterOrDigit()) {
                    out = out.substring(0, at) + (MENTION + i) + out.substring(end)
                    from = at + 1
                } else {
                    from = end
                }
            }
        }
        return TextFieldValue(out, TextRange(out.length))
    }

    /** Makes the pinned pills at the start of [value] match [pinned] (in order), keeping the caret where it was. */
    fun reconcile(value: TextFieldValue, pinned: String): TextFieldValue {
        val text = value.text
        val current = text.filter(::isPinned)
        if (current == pinned && text.startsWith(pinned)) return value
        fun shift(offset: Int): Int = pinned.length + offset - text.take(offset).count(::isPinned)
        val body = text.filterNot(::isPinned)
        return TextFieldValue(
            pinned + body,
            TextRange(shift(value.selection.start), shift(value.selection.end)),
            value.composition?.let { TextRange(shift(it.start), shift(it.end)) },
        )
    }

    /** Removes the pill at [index] (a mention takes its trailing space too). */
    fun remove(value: TextFieldValue, index: Int): TextFieldValue {
        val text = value.text
        if (index !in text.indices || !isMarker(text[index])) return value
        val end = if (text[index] >= MENTION && index + 1 < text.length && text[index + 1] == ' ') index + 2 else index + 1
        val gone = end - index
        fun shift(o: Int) = if (o <= index) o else if (o >= end) o - gone else index
        return TextFieldValue(text.removeRange(index, end), TextRange(shift(value.selection.start), shift(value.selection.end)))
    }

    /** A mention pill at the caret (replacing [replace], e.g. a typed "@query"), then a space so typing goes on. */
    fun insert(value: TextFieldValue, marker: Char, replace: TextRange? = null): TextFieldValue {
        val text = value.text
        val range = replace ?: TextRange(value.selection.min, value.selection.max)
        val start = range.start.coerceIn(0, text.length)
        val end = range.end.coerceIn(start, text.length)
        val lead = if (start > 0 && !text[start - 1].isWhitespace() && !isMarker(text[start - 1])) " " else ""
        val piece = "$lead$marker "
        return TextFieldValue(text.substring(0, start) + piece + text.substring(end), TextRange(start + piece.length))
    }
}

/** One pill in the visual text: where it starts, its icon and ✕ slots, and where its outline ends. */
internal class PillRun(val index: Int, val start: Int, val iconAt: Int, val closeAt: Int, val end: Int, val token: ComposerToken)

/** The latest visual text and its pills, plus the field's layout, for drawing the pills and hit-testing ✕. */
internal class PillLayout {
    var runs: List<PillRun> = emptyList()
    var visual: TransformedText = TransformedText(AnnotatedString(""), OffsetMapping.Identity)
    var layout by mutableStateOf<TextLayoutResult?>(null)

    /** The layout, if it is of the current visual text. */
    fun current(): TextLayoutResult? = layout?.takeIf { it.layoutInput.text.text == visual.text.text }

    /** Vertical centre of the line that holds [offset]. */
    fun centerY(l: TextLayoutResult, offset: Int): Float {
        val line = l.getLineForOffset(offset)
        return (l.getLineTop(line) + l.getLineBottom(line)) / 2f
    }

    /** The pill whose ✕ is under [p] (field coordinates), with some slop for a thumb. */
    fun closeHit(p: androidx.compose.ui.geometry.Offset, slopX: Float, halfHeight: Float): PillRun? {
        val l = current() ?: return null
        return runs.firstOrNull { run ->
            if (run.end - 1 >= l.layoutInput.text.length) return@firstOrNull false
            val close = l.getBoundingBox(run.closeAt)
            val right = l.getBoundingBox(run.end - 1).right
            val cy = centerY(l, run.closeAt)
            p.x >= close.left - slopX && p.x <= right + slopX / 2 && p.y >= cy - halfHeight && p.y <= cy + halfHeight
        }
    }
}

private const val NBSP = ' '
private const val NNBSP = ' '

/**
 * Builds the visual text: every pill character becomes a run of no-break characters (pad, icon slot, label, ✕
 * slot, pad, then a thin gap after the outline), so it never wraps mid-pill. The outline and icons are drawn
 * behind the text from [PillLayout]; the slots are blank space sized for them.
 */
internal fun pillTransform(
    text: String,
    tokenFor: (Char) -> ComposerToken?,
    pillStyle: SpanStyle,
    into: PillLayout,
): TransformedText {
    val out = AnnotatedString.Builder()
    val o2t = IntArray(text.length + 1)
    val t2o = ArrayList<Int>(text.length + 16)
    val runs = ArrayList<PillRun>()
    val slot = SpanStyle(letterSpacing = 11.sp)
    text.forEachIndexed { i, c ->
        o2t[i] = out.length
        val token = if (ComposerTokenText.isMarker(c)) tokenFor(c) else null
        if (token == null) {
            // A marker with no token (a stale paste) shows as nothing.
            if (!ComposerTokenText.isMarker(c)) { out.append(c); t2o += i }
            return@forEachIndexed
        }
        val start = out.length
        out.pushStyle(pillStyle)
        out.append(NBSP)
        if (token is ComposerToken.Mention) out.append("@$NNBSP")
        val iconAt = out.length
        out.withStyle(slot) { append(NBSP) }
        out.append(NNBSP)
        val label = token.label.let { if (it.length > 24) it.take(23) + "…" else it }.replace(' ', NBSP)
        out.append(label)
        out.append(NNBSP)
        val closeAt = out.length
        out.withStyle(slot) { append(NBSP) }
        out.append(NBSP)
        val end = out.length
        out.append(NNBSP) // clear space after the outline, before the next pill or the text
        out.pop()
        val mid = start + (out.length - start) / 2
        for (t in start until out.length) t2o += if (t < mid) i else i + 1
        runs += PillRun(i, start, iconAt, closeAt, end, token)
    }
    o2t[text.length] = out.length
    t2o += text.length
    val visual = out.toAnnotatedString()
    val total = visual.length
    val mapping = object : OffsetMapping {
        override fun originalToTransformed(offset: Int): Int = o2t[offset.coerceIn(0, text.length)].coerceIn(0, total)
        override fun transformedToOriginal(offset: Int): Int = t2o[offset.coerceIn(0, t2o.size - 1)].coerceIn(0, text.length)
    }
    into.runs = runs
    into.visual = TransformedText(visual, mapping)
    return into.visual
}

/** Draws each pill: neutral fill, hairline border, icon, ✕ (iOS ComposerTokenAttachment). */
internal fun Modifier.drawPills(
    pills: PillLayout,
    painters: Map<Int, androidx.compose.ui.graphics.painter.Painter>,
    closePainter: androidx.compose.ui.graphics.painter.Painter,
    fill: Color,
    border: Color,
    tint: Color,
    secondary: Color,
): Modifier = drawBehind {
    val l = pills.current() ?: return@drawBehind
    val length = l.layoutInput.text.length
    val h = 22.dp.toPx()
    val icon = 13.dp.toPx()
    val close = 9.dp.toPx()
    pills.runs.forEach { run ->
        if (run.end - 1 >= length) return@forEach
        if (l.getLineForOffset(run.start) != l.getLineForOffset(run.end - 1)) return@forEach
        val left = l.getBoundingBox(run.start).left
        val right = l.getBoundingBox(run.end - 1).right
        val cy = pills.centerY(l, run.start)
        val topLeft = androidx.compose.ui.geometry.Offset(left + 0.5f, cy - h / 2 + 0.5f)
        val size = androidx.compose.ui.geometry.Size(right - left - 1f, h - 1f)
        val radius = androidx.compose.ui.geometry.CornerRadius(h / 2, h / 2)
        drawRoundRect(fill, topLeft, size, radius)
        drawRoundRect(border, topLeft, size, radius, style = androidx.compose.ui.graphics.drawscope.Stroke(1.dp.toPx()))
        painters[run.token.icon]?.let { p ->
            val box = l.getBoundingBox(run.iconAt)
            translate(box.center.x - icon / 2, cy - icon / 2) {
                with(p) { draw(androidx.compose.ui.geometry.Size(icon, icon), colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(tint)) }
            }
        }
        val box = l.getBoundingBox(run.closeAt)
        translate(box.center.x - close / 2, cy - close / 2) {
            with(closePainter) { draw(androidx.compose.ui.geometry.Size(close, close), colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(secondary)) }
        }
    }
}

// MARK: - @ picker (A17, mirrors iOS I18)

/**
 * The @ picker's tabs. Plugins is left out on purpose: Android has no plugin list it can read quickly (the
 * Settings Plugins page scans the computer's plugin folders through the files API, one call per folder), so a
 * Plugins tab would always be empty. Add it here when a plugin source exists.
 */
/**
 * Chat mode runs as the main bot (web chatBotGate): another bot can't take a chat message, so the @ list
 * says so and opens that bot in Bots instead. Null outside Chat mode (every bot is pickable there).
 */
internal class ComposerBotGate(val openInBots: (botId: String?) -> Unit) {
    companion object {
        const val NOTICE = "Chats run as your main bot. Other bots answer in Bot mode."
        const val ACTION = "Switch to Bot mode"
    }
}

internal val LocalComposerBotGate = androidx.compose.runtime.staticCompositionLocalOf<ComposerBotGate?> { null }

internal enum class AtTab(val label: String) { All("All"), Connectors("Connectors"), Skills("Skills"), Artifacts("Artifacts"), Bots("Bots"), Runtimes("Runtimes") }

/** One row in the @ picker. An artifact row attaches the artifact; every other row inserts an @ mention. */
internal data class AtItem(val tab: AtTab, val id: String, val name: String, val detail: String?, val icon: Int, val artifactKind: String? = null, val main: Boolean = false, val connect: Boolean = false) {
    fun mention(): ComposerMention? = when (tab) {
        AtTab.Connectors -> ComposerMention(ComposerMention.Kind.Connector, id, name)
        AtTab.Skills -> ComposerMention(ComposerMention.Kind.Skill, id, name)
        AtTab.Bots -> ComposerMention(ComposerMention.Kind.Bot, id, name)
        // A runtime row is not text: it sets the composer's sticky "To:" target (contract E).
        AtTab.Runtimes, AtTab.Artifacts, AtTab.All -> null
    }
}

/** Web atItemPicture: the Artifacts tile for a make-kind name; null keeps the row's own icon. */
private fun atItemPicture(kind: String): Int? = when (kind.trim().lowercase()) {
    "image" -> DesignR.drawable.deck_image
    "video" -> DesignR.drawable.deck_video
    "slides" -> DesignR.drawable.deck_slides
    "website" -> DesignR.drawable.deck_page
    "research" -> DesignR.drawable.deck_research
    "data" -> DesignR.drawable.deck_sheets
    else -> null
}

/** The "@query" typed right before the caret (an @ at the start, or after a space or a pill, then no spaces), and its range. */
internal fun mentionQuery(value: TextFieldValue): Pair<String, TextRange>? {
    val sel = value.selection
    if (!sel.collapsed) return null
    val text = value.text
    val caret = sel.start.coerceIn(0, text.length)
    var i = caret
    while (i > 0 && caret - i <= 40) {
        val ch = text[i - 1]
        if (ch == '@') {
            val before = if (i >= 2) text[i - 2] else null
            if (before != null && !before.isWhitespace() && !ComposerTokenText.isMarker(before)) return null
            return text.substring(i, caret) to TextRange(i - 1, caret)
        }
        if (ch.isWhitespace() || ComposerTokenText.isMarker(ch)) return null
        i--
    }
    return null
}

/**
 * What the @ picker lists, loaded when it opens and kept for a minute. Each source fails soft: a failure or no
 * computer reads as an empty list with a note, never an error dialog.
 * - Connectors: `GET /api/v1/connectors` (the endpoint the web app and Settings > Connectors use), connected rows first.
 * - Skills: the enabled server skills (`GET /api/v1/mcp/skills`, cached by [com.allternit.feature.chat.ServerSkillsRepository]).
 * - Artifacts: the library's first page (`ArtifactsV2Client.list`).
 * - Bots: the account's agents (`BotsApi.listAgents`).
 */
internal class AtSources {
    var connectors by mutableStateOf<List<AtItem>?>(null); private set
    var skills by mutableStateOf<List<AtItem>?>(null); private set
    var artifacts by mutableStateOf<List<AtItem>?>(null); private set
    var bots by mutableStateOf<List<AtItem>?>(null); private set
    /** Runtimes (contract E): installed ones first, then the "Set up" group. */
    var runtimes by mutableStateOf<List<AtItem>?>(null); private set
    var notes by mutableStateOf<Map<AtTab, String>>(emptyMap()); private set
    private var loadedAt = 0L

    private fun note(tab: AtTab, text: String) { notes = notes + (tab to text) }

    /** Reads every source again now, keeping the rows on screen until the new ones arrive. */
    suspend fun refresh(skillsOn: Boolean, context: android.content.Context? = null) {
        loadedAt = 0L
        load(skillsOn, context)
    }

    suspend fun load(skillsOn: Boolean, context: android.content.Context? = null): Unit = kotlinx.coroutines.coroutineScope {
        if (connectors != null && System.currentTimeMillis() - loadedAt < 60_000) return@coroutineScope
        loadedAt = System.currentTimeMillis()
        notes = emptyMap()
        launch {
            connectors = when (val r = com.allternit.feature.artifacts.LibraryNet.get("connectors")) {
                is com.allternit.core.api.ApiResult.Ok -> {
                    val rows = ((r.value as? kotlinx.serialization.json.JsonObject)?.get("connectors") as? kotlinx.serialization.json.JsonArray).orEmpty()
                    rows.mapNotNull { e ->
                        val o = e as? kotlinx.serialization.json.JsonObject ?: return@mapNotNull null
                        fun s(o: kotlinx.serialization.json.JsonObject?, k: String) = (o?.get(k) as? kotlinx.serialization.json.JsonPrimitive)?.takeIf { it.isString }?.content
                        val id = s(o, "id") ?: return@mapNotNull null
                        val connected = s(o["connection"] as? kotlinx.serialization.json.JsonObject, "status") == "connected"
                        val connectable = !connected && (o["connectable"] as? kotlinx.serialization.json.JsonPrimitive)?.content != "false"
                        connected to AtItem(AtTab.Connectors, id, s(o, "name") ?: id, if (connected) "Connected" else if (connectable) "Not connected" else s(o, "category"),
                            DesignR.drawable.ph_plugs_connected, connect = connectable)
                    }.sortedByDescending { it.first }.map { it.second }  // connected first, like iOS
                        .also { if (it.isEmpty()) note(AtTab.Connectors, "No connectors.") }
                }
                else -> emptyList<AtItem>().also { note(AtTab.Connectors, "Couldn't load connectors.") }
            }
        }
        launch {
            skills = if (!skillsOn) emptyList<AtItem>().also { note(AtTab.Skills, "Skills are off.") }
            else com.allternit.feature.chat.ServerSkillsRepository.enabled()
                .map { AtItem(AtTab.Skills, it.id, it.name.ifBlank { it.id }, it.description.ifBlank { null }, DesignR.drawable.ph_graduation_cap) }
                .also { if (it.isEmpty()) note(AtTab.Skills, "No skills on. Turn some on in Settings > Skills.") }
        }
        launch {
            artifacts = when (val r = com.allternit.feature.artifacts.ArtifactsV2Client.list("all", null, null, null, false)) {
                is com.allternit.core.api.ApiResult.Ok -> r.value.items.map { a ->
                    AtItem(AtTab.Artifacts, a.id, a.title, com.allternit.feature.artifacts.ArtifactKinds.label(a.kind),
                        com.allternit.feature.artifacts.ArtifactKinds.icon(a.kind), artifactKind = a.kind)
                }.also { if (it.isEmpty()) note(AtTab.Artifacts, "No artifacts yet.") }
                else -> emptyList<AtItem>().also { note(AtTab.Artifacts, "Couldn't load artifacts.") }
            }
        }
        launch {
            if (context != null) runCatching { com.allternit.feature.bots.runtimes.RuntimeRegistry.load(context) }
            val installed = com.allternit.feature.bots.runtimes.RuntimeRegistry.installed.value
            val all = com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.filter { it.id != "allternit" && it.category != "native" }
            // Vendor bots (Grok Bot, dots, Claude Duet, Muse, ...) are rows in this group too; they are not CLIs, so no install step.
            val (ready, setUp) = all.partition { it.id in installed || it.isVendorBot }
            runtimes = (ready.map { AtItem(AtTab.Runtimes, it.id, it.name, if (it.isVendorBot) "Vendor bot" else "Installed", DesignR.drawable.ph_desktop) } +
                setUp.map { AtItem(AtTab.Runtimes, it.id, it.name, "Set up", DesignR.drawable.ph_desktop) })
                .also { if (it.isEmpty()) note(AtTab.Runtimes, "No runtimes yet.") }
        }
        launch {
            bots = when (val r = com.allternit.feature.bots.BotsApi.listAgents()) {
                is com.allternit.feature.bots.BotsResult.Ok -> r.value.filter { it.id.isNotBlank() }
                    .map { AtItem(AtTab.Bots, it.id, it.name, it.description, DesignR.drawable.ph_user_circle, main = it.isMainBot) }
                    .also { if (it.isEmpty()) note(AtTab.Bots, "No bots yet.") }
                is com.allternit.feature.bots.BotsResult.Failed -> emptyList<AtItem>().also { note(AtTab.Bots, "Couldn't load bots.") }
            }
        }
    }

    fun items(tab: AtTab): List<AtItem>? = when (tab) {
        AtTab.Connectors -> connectors
        AtTab.Skills -> skills
        AtTab.Artifacts -> artifacts
        AtTab.Bots -> bots
        AtTab.Runtimes -> runtimes
        AtTab.All -> listOf(connectors, skills, artifacts, bots, runtimes).let { all -> if (all.all { it == null }) null else all.flatMap { it.orEmpty() } }
    }

    /** All at rest shows the first three of each kind (iOS I18); a query searches every row. */
    fun shown(tab: AtTab, query: String): List<AtItem>? {
        if (tab == AtTab.All && query.isBlank()) {
            val all = listOf(connectors, skills, artifacts, bots, runtimes)
            return if (all.all { it == null }) null else all.flatMap { it.orEmpty().take(3) }
        }
        return items(tab)?.filter { query.isBlank() || it.name.contains(query, ignoreCase = true) }?.take(60)
    }
}

/**
 * The @ picker card above the composer (iOS I18): tabs, then rows filtered by what is typed after the @. It sits in
 * the composer column above the card, so it grows up and never covers the field.
 */
@Composable
private fun AtPicker(sources: AtSources, query: String, tab: AtTab, onTab: (AtTab) -> Unit, onPick: (AtItem) -> Unit, onClose: () -> Unit, gate: ComposerBotGate? = null, onConnect: (AtItem) -> Unit = {}) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    val all = sources.items(tab)
    val rows = sources.shown(tab, query)
    fun gated(item: AtItem) = gate != null && item.tab == AtTab.Bots && !item.main
    Column(
        Modifier.fillMaxWidth().padding(bottom = 8.dp).clip(shape).background(c.bgPanel)
            .border(BorderStroke(1.dp, c.borderSubtle), shape).testTag("atPicker"),
    ) {
        Row(Modifier.fillMaxWidth().padding(start = 8.dp, top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                AtTab.entries.forEach { t ->
                    val on = t == tab
                    Text(
                        t.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp,
                        fontWeight = if (on) FontWeight.SemiBold else FontWeight.Medium, maxLines = 1,
                        modifier = Modifier
                            .heightIn(min = 36.dp)
                            .clip(CircleShape)
                            .background(if (on) c.fillNeutral else Color.Transparent)
                            .testTag("atTab${t.name}")
                            .clickable(role = Role.Tab, onClickLabel = t.label) { onTab(t) }
                            .padding(horizontal = 12.dp, vertical = 9.dp),
                    )
                }
            }
            Box(
                Modifier.size(40.dp).clickable(role = Role.Button, onClickLabel = "Close", onClick = onClose).semantics { contentDescription = "Close" },
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(DesignR.drawable.ph_x), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(12.dp)) }
        }
        // Chat mode: why other bots are greyed, with the switch that fixes it (web AtPicker botNotice).
        if (gate != null && (tab == AtTab.Bots || rows.orEmpty().any(::gated))) Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                .padding(start = 10.dp, end = 6.dp, top = 6.dp, bottom = 6.dp).testTag("atPickerBotNotice"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(ComposerBotGate.NOTICE, color = c.textSecondary, fontSize = 12.sp, lineHeight = 16.sp, modifier = Modifier.weight(1f))
            Text(
                ComposerBotGate.ACTION, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
                modifier = Modifier.heightIn(min = 32.dp).clip(CircleShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CircleShape)
                    .clickable(role = Role.Button, onClickLabel = ComposerBotGate.ACTION) { gate.openInBots(null) }
                    .padding(horizontal = 10.dp, vertical = 7.dp).testTag("atPickerSwitchToBots"),
            )
        }
        Column(Modifier.fillMaxWidth().height(240.dp).verticalScroll(rememberScrollState()).padding(bottom = 6.dp)) {
            when {
                rows == null -> Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
                    Text("Loading…", color = c.textSecondary, fontSize = 13.sp)
                }
                rows.isEmpty() -> Column(
                    Modifier.fillMaxWidth().height(228.dp).padding(horizontal = 16.dp),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
                ) {
                    // Animated magnifier (EmptyArt stills itself under reduce motion).
                    com.allternit.core.design.EmptyArt(com.allternit.core.design.EmptyArtKind.Search, size = 64.dp, paper = c.bgPanel)
                    Text(
                        if (query.isNotBlank() && !all.isNullOrEmpty()) "Nothing matches “$query”." else sources.notes[tab] ?: "Nothing here yet.",
                        color = c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 6.dp),
                    )
                }
                else -> rows.forEach { item ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp)
                            .clickable(role = Role.Button, onClickLabel = when {
                                item.tab == AtTab.Artifacts -> "Attach ${item.name}"
                                gated(item) -> "Open ${item.name} in Bot mode"
                                item.tab == AtTab.Runtimes -> "Send to ${item.name}"
                                else -> "Mention ${item.name}"
                            }) { onPick(item) }
                            .padding(horizontal = 14.dp, vertical = 8.dp).testTag("atRow_${item.tab.name}_${item.id}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        // Web atItemPicture: only skill and plugin rows named image, video, slides, website, research or data get the Artifacts tile.
                        val pic = if (item.tab == AtTab.Skills || item.tab == AtTab.Connectors) atItemPicture(item.name) else null
                        if (pic != null) {
                            androidx.compose.foundation.Image(painterResource(pic), contentDescription = null, modifier = Modifier.size(28.dp))
                        } else if (item.tab == AtTab.Runtimes) {
                            // Runtime rows carry the runtime's own logo (web/iOS @ list); none = the neutral terminal glyph.
                            com.allternit.core.design.ProviderLogoMark(vendorBotLogoKeyOf(item.id), 28.dp)
                        } else Box(Modifier.size(28.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                            Icon(painterResource(item.icon), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                        }
                        Column(Modifier.weight(1f)) {
                            if (item.tab == AtTab.Bots) com.allternit.core.design.BotNameText(item.name, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1,
                                color = if (gated(item)) c.textSecondary else c.textPrimary)
                            else Text(item.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (!item.detail.isNullOrBlank()) Text(item.detail, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                        // Its own button: the row still mentions the app.
                        if (item.connect) Box(
                            Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = "Connect ${item.name}") { onConnect(item) }
                                .testTag("atConnect_${item.id}").semantics { contentDescription = "Connect ${item.name}" },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text("Connect", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
                                modifier = Modifier.clip(CircleShape).background(c.fillNeutral).border(1.dp, c.borderSubtle, CircleShape).padding(horizontal = 12.dp, vertical = 6.dp))
                        } else if (tab == AtTab.All) Text(item.tab.label, color = c.textTertiary, fontSize = 11.sp, maxLines = 1)
                    }
                }
            }
        }
    }
}

/** The Connectors screen over the chat, already connecting [connectorId] (iOS `ConnectorsListView(initialConnectorId:)`). */
@Composable
private fun AtConnectDialog(connectorId: String, onDone: () -> Unit) {
    androidx.compose.ui.window.Dialog(
        onDismissRequest = onDone,
        properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) { com.allternit.feature.settings.ConnectorsRoot(onBack = onDone, initialConnectorId = connectorId) }
}

@Composable
private fun rememberDraftListener(scope: Any?): com.allternit.feature.chat.voice.VoiceListener {
    val context = LocalContext.current
    // Only an explicitly selected, installed English pack exposes replayable PCM.
    val voicePrefs = com.allternit.feature.chat.voice.VoicePrefs
    remember(context) { voicePrefs.load(context) }
    if (com.allternit.feature.chat.voice.TinyAsr.enabled) {
        // The composer is the first screen, so this is also what starts the one-time language download.
        LaunchedEffect(voicePrefs.speechLanguage) { com.allternit.feature.chat.voice.TinyAsrPacks.prepare(context) }
        // Not keyed on the language: the panel changes it while a dictation runs.
        return remember(scope) { com.allternit.feature.chat.voice.SpeechListener(context, conversation = false) }
    }
    return remember(scope, voicePrefs.listening, voicePrefs.locale()) {
        if (voicePrefs.listening == voicePrefs.LISTENING_ALLTERNIT && voicePrefs.locale().language == "en" &&
            com.allternit.feature.chat.voice.DeviceVoice.linked &&
            com.allternit.feature.chat.voice.VoicePackManager.listening.listeningPaths(context) != null
        ) com.allternit.feature.chat.voice.LocalListener(context, draft = true)
        else com.allternit.feature.chat.voice.Dictation(context)
    }
}

/** The listener that keeps a failed phrase for a retry, when one is in use. */
private fun com.allternit.feature.chat.voice.VoiceListener.replayable(): com.allternit.feature.chat.voice.LocalListener? =
    this as? com.allternit.feature.chat.voice.LocalListener ?: (this as? com.allternit.feature.chat.voice.SpeechListener)?.moonshine

@Composable
private fun DraftAudioRecovery(
    localDraft: com.allternit.feature.chat.voice.LocalListener?,
    text: String,
    dictationBase: String,
    dictationOriginal: String,
) {
    if (localDraft?.canRetry == true) {
        LaunchedEffect(localDraft) {
            delay(300_000)
            localDraft.discardRetry()
        }
        Row {
            androidx.compose.material3.TextButton(
                enabled = text == dictationBase + localDraft.transcript ||
                    (localDraft.transcript.isEmpty() && text == dictationOriginal),
                onClick = { localDraft.retry() }
            ) { Text("Retry locally") }
            androidx.compose.material3.TextButton(onClick = { localDraft.discardRetry() }) { Text("Discard audio") }
        }
    }
}
