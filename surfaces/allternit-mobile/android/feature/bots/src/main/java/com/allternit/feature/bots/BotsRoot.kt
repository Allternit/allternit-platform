package com.allternit.feature.bots

import androidx.compose.foundation.layout.ime
import com.allternit.core.design.AllternitSerif
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.core.spring
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.PixelWordmark
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryTopSearch
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.str
import com.allternit.feature.artifacts.glassSurface
import com.allternit.feature.chat.ArtifactRecord
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ChatSendRequest
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/**
 * A launch-composer send aimed at a runtime ("To:" chip): the thread is created and opened first, then the open chat takes
 * this request and routes it through [ChatViewModel.send] (its runtime-session path), so the bubble and the card appear.
 */
internal object PendingRuntimeSend {
    var sessionId: String? = null
    var request: ChatSendRequest? = null

    fun take(sid: String): ChatSendRequest? {
        val r = request
        if (sessionId != sid || r == null) return null
        sessionId = null; request = null
        return r
    }
}

/**
 * The generic project page's "To: <runtime>" send (shell callback): creates the project thread with the first team bot
 * (fallback: the main bot) and queues the send for its chat. Returns (bot id, session id) to open, or null on failure.
 */
suspend fun BotModeStore.startProjectRuntimeThread(projectId: String, runtimeId: String, runtimeName: String?, text: String): Pair<String, String>? {
    if (projects.none { it.id == projectId }) refreshProjects()
    val bot = projects.firstOrNull { it.id == projectId }?.botIds?.firstNotNullOfOrNull { bot(it) } ?: agents.firstOrNull { it.isMainBot } ?: return null
    val title = BotModeStore.projectTitle(text)
    val sid = (newThreadSession(bot, title) as? BotsResult.Ok)?.value ?: return null
    com.allternit.feature.artifacts.LibraryNet.send("POST", "threads", buildJsonObject {
        put("botId", bot.id); put("title", title); put("sessionId", sid); put("createdBy", "user"); put("projectId", projectId)
    })
    PendingRuntimeSend.sessionId = sid
    PendingRuntimeSend.request = ChatSendRequest(text = text, runtimeTargetId = runtimeId, runtimeTargetName = runtimeName)
    return bot.id to sid
}

/** What the composer slot gets from a Bots screen (iOS ComposerView with placeholderOverride / accentBorder). */
data class BotComposerSpec(
    val placeholder: String,
    val isStreaming: Boolean = false,
    val sendDisabled: Boolean = false,
    val prefill: String? = null,
    val onPrefillConsumed: () -> Unit = {},
    val onSend: (ChatSendRequest) -> Unit,
    /** A failed send's files, handed back so the composer shows them again beside the restored text; call [onAttachmentsRestored] once taken. */
    val restoreAttachments: List<com.allternit.feature.chat.ChatAttachmentInput>? = null,
    val onAttachmentsRestored: () -> Unit = {},
    val onStop: () -> Unit = {},
    /** Bumped to open the model picker (a `no_brain` send, "Choose a model"). */
    val pickerRequest: Int = 0,
    /** The composer's voice button (iOS ComposerView onVoiceMode in a bot's ChatView); null leaves it disabled. */
    val onVoiceMode: (() -> Unit)? = null,
    /** A bot chat's Runtime · Brain · Bot state: the composer shows the three agent chips in place of the model chip. */
    val agent: com.allternit.feature.bots.runtimes.BotAgentState? = null,
    val sessionOpen: Boolean = false,
    val onNewThread: (() -> Unit)? = null,
    /** The open bot session's top deck row (Main chat, Threads, Tasks, Bot), the tray's top half; null elsewhere. */
    val topDeck: (@Composable () -> Unit)? = null,
    /** The deck's Templates button; null opens the composer's own menu. */
    val onTemplates: (() -> Unit)? = null,
    /** True while the composer has text (the Bots home gallery opens when typing starts). */
    val onTyping: ((Boolean) -> Unit)? = null,
    /** The Bots home To: row owns the runtime target (id to name); the composer draws no chip when [onRuntimeTarget] is set. */
    val runtimeTarget: Pair<String, String>? = null,
    val onRuntimeTarget: ((Pair<String, String>?) -> Unit)? = null,
    /** Bots home: the + menu's Create a bot (null elsewhere hides the Bots group). */
    val onCreateBot: (() -> Unit)? = null,
    /** The bot this composer talks to, for the dictation line's Live mode colour; null in groups and rooms. */
    val bot: BotRecord? = null,
)

/**
 * What Bots mode needs from the shell: the shell's chat backend (sessions, relay), its menu button,
 * its composer (model picker, attachments, dictation), the StageBackdrop and a few cross-section links.
 */
class BotsHost(
    val signedIn: Boolean,
    val backend: ChatBackend,
    val menuButton: @Composable () -> Unit,
    val composer: @Composable (BotComposerSpec) -> Unit,
    /** The composer's picked model and effort, for the chat's error cards (ChatCallbacks.currentModel). */
    val currentModel: () -> Pair<String?, String?>,
    /** The stage backdrop behind a bot chat (iOS StageBackdropView, bot scope): the bot's look (`botProfile.stage`), else Settings; "plain" draws the washed page. */
    val backdrop: @Composable (bot: BotRecord) -> Unit,
    val openConnections: () -> Unit,
    /** Opens the chat (host session id) that holds a runtime card: a card's `allternit://runtime-card/<id>` link and "Open live card". */
    val openSession: (String) -> Unit = {},
    val openSignIn: () -> Unit,
    val openArtifact: (ArtifactRecord) -> Unit,
    /** Opens a bot project in the Projects section's normal project detail (since #2629). */
    val openProjectInLibrary: (projectId: String) -> Unit,
    /** The Inbox phone-hold Review (wave C), reused by the decisions deck. */
    val openInbox: () -> Unit,
    /** The bots' Office floor (iOS OfficeFloorView), from :feature:office, which depends on this module: the store, the chat backend, open a bot's chat, back, and the Bots views its thread sheet reuses ([BotsOfficeKit]). Null hides the entry. */
    val officeFloor: (@Composable (store: BotModeStore, backend: ChatBackend, openBot: (String) -> Unit, onBack: () -> Unit, kit: BotsOfficeKit) -> Unit)? = null,
    /**
     * The shell's main-bot picker (first run's "Who leads your team?" step in a sheet), for the Office's "Pick your main
     * bot" ([BotsOfficeKit.MainBotSetup]). [onDone] runs after the choice was applied. Null falls back to [NewBotSheet].
     */
    val mainBotPicker: (@Composable (onDismiss: () -> Unit, onDone: () -> Unit) -> Unit)? = null,
    /** The shell's sign-in for a CLI subscription: a second login (accountId null), or an existing signed-out one. */
    val accountSignIn: (@Composable (provider: String, vendor: String, accountId: String?, onDone: () -> Unit, onDismiss: () -> Unit) -> Unit)? = null,
    /** Settings › Connections, for accounts [accountSignIn] can't add (web subscriptions). */
    val openAccountSettings: () -> Unit = {},
    /** The account has no computer: the Bots home shows the one small chip above the composer; the composer draws no banner there. */
    val noComputer: () -> Boolean = { false },
    /** A runtime card's `allternit://code/terminal/<id>` link: the shell attaches the Code terminal and switches to Code. */
    val openTerminal: ((String) -> Unit)? = null,
    /** Pages menu "Replay intro": the shell shows Bots mode's intro sheet again. */
    val replayIntro: () -> Unit = {},
    /** The background colour (hex) the bot's look draws behind its chat, null for the theme colour; the chat picks readable text for it. */
    val lookColorHex: @Composable (bot: BotRecord) -> String? = { it.stageColor },
    /** Opens a Settings page by id (`notifications` for the account's quiet hours, `memory-drive`), from bot settings and the bot Memory page. */
    val openSettingsPage: (String) -> Unit = {},
    /** The bot Memory page's and Reflect's "Add a computer" (no running computer): opens Computers. Null hides the action. */
    val openComputers: (() -> Unit)? = null,
    /** For a bot computer's Setup: the agents signed in on it and its own page, looked up by any of its ids. Null hides both. */
    val computerExtras: (suspend (computerIds: List<String>) -> BotComputerExtras?)? = null,
    /** The company pages Office opens on, from :feature:office like [officeFloor]. */
    val officeCompany: (@Composable (store: BotModeStore, onBack: () -> Unit, kit: BotsOfficeKit) -> Unit)? = null,
    /** Office's Pages / 3D switch, over a room or a bot's computer that Office opened: the place's kind and id, and going back to Office. */
    val officeSwitch: (@Composable (kind: String, id: String, toOffice: () -> Unit) -> Unit)? = null,
)

/**
 * The Bots views the Office floor's thread sheet (step 26, iOS OfficeThreadSheet) embeds instead of rebuilding them:
 * the bot's main chat ([ChatScreen] on the bot's [ChatViewModel] with the shell composer, the same stack as
 * [BotChatSessionScreen], tool steps and ask cards included) and its computer ([BotComputerScreen] with Take over /
 * Hand back). Made by Bots mode, which owns the host and the navigator these need.
 */
class BotsOfficeKit internal constructor(private val host: BotsHost, private val store: BotModeStore, private val nav: BotNavigator) {
    val backend: ChatBackend get() = host.backend

    /** Pushes the bot's full chat screen over the floor. */
    fun openFullChat(botId: String) = nav.open(BotRoute.Chat(botId, null))

    /** The bot's settings (iOS AgentDetailView: Behavior, trust tier), the chief dock's Autopilot sheet links here. */
    fun openBotSettings(botId: String) = nav.open(BotRoute.Settings(botId))

    /** The shell's sign-in (Settings), for the chief dock's signed-out state. */
    fun openSignIn() = host.openSignIn()

    /** The Office's company pages ([BotsHost.officeCompany]), over the floor. */
    val hasCompany: Boolean get() = host.officeCompany != null
    fun openCompany() = nav.open(BotRoute.OfficeCompany)

    /** A job, a room and a bot's computer, on the screens Bots mode already has. */
    fun openThread(thread: BotThread) = nav.openThread(thread)
    fun openGroup(groupId: String) = nav.open(BotRoute.Group(groupId))
    fun openComputer(botId: String) = nav.open(BotRoute.Computer(botId))

    /** Puts words in a room as the room's own message box does ([GroupChatRounds]). Null when they are in it. */
    suspend fun say(text: String, groupId: String): GroupNotSaid? = GroupChatRounds.say(store, host.backend, groupId, text)
    /** The room's bots are at work on what was said last. */
    fun inSession(groupId: String): Boolean = GroupChatRounds.isRunning(groupId)
    val openComputers: (() -> Unit)? get() = host.openComputers
    fun openConnections() = host.openConnections()

    /** The new group chat sheet. [onCreated] gets the room's id once it exists. */
    @Composable
    fun NewRoom(onDismiss: () -> Unit, onCreated: (groupId: String) -> Unit) = NewGroupChatSheet(store, onDismiss) { onCreated(it.id) }

    /** The shell's existing main-bot picker ([BotsHost.mainBotPicker]), or null when the shell didn't provide one. */
    val mainBotPicker: (@Composable (onDismiss: () -> Unit, onDone: () -> Unit) -> Unit)? get() = host.mainBotPicker

    /**
     * "Pick your main bot" (step 27, iOS MainBotSetupSheet). An account with bots chooses one in the shell's picker
     * ([mainBotPicker]: existing bots, A:// and its looks); an account with no bots (or no picker) gets Bots mode's
     * new-bot sheet ([NewBotSheet]), where the first bot made becomes the main bot ([BotFormData.needsMain]).
     * [onDone] runs after the roster is refreshed.
     */
    @Composable
    fun MainBotSetup(onDismiss: () -> Unit, onDone: () -> Unit) {
        val scope = rememberCoroutineScope()
        val picker = host.mainBotPicker
        if (picker != null && store.bots.isNotEmpty()) {
            picker(onDismiss) { scope.launch { store.refreshAll(); onDone() } }
        } else {
            NewBotSheet(
                store = store, host = host, onBrowseTemplates = null, onDismiss = onDismiss,
                onCreated = { scope.launch { store.refreshAll(); onDone() } },
            )
        }
    }

    /**
     * The bot's main chat, embedded. [refreshKey] re-reads the session's permission asks (bump it after an approval
     * from the sheet's card so the chat's own card closes too).
     */
    @Composable
    fun Thread(botId: String, refreshKey: Int = 0, modifier: Modifier = Modifier) {
        val bot = store.bot(botId) ?: return
        val scope = rememberCoroutineScope()
        val vm = rememberBotChat(host, bot)
        var sessionId by remember(bot.id) { mutableStateOf<String?>(null) }
        var error by remember(bot.id) { mutableStateOf<String?>(null) }
        var prefill by remember { mutableStateOf<String?>(null) }
        var editingId by remember { mutableStateOf<String?>(null) }
        var pickerRequest by remember { mutableStateOf(0) }
        suspend fun resolve() {
            error = null
            when (val r = store.mainChatSessionId(bot)) {
                is BotsResult.Ok -> sessionId = r.value
                is BotsResult.Failed -> error = r.message
            }
        }
        LaunchedEffect(bot.id) { resolve() }
        LaunchedEffect(sessionId) { sessionId?.let { vm.loadSession(it) } }
        LaunchedEffect(refreshKey) { if (refreshKey > 0) vm.refreshPermissions() }
        val callbacks = remember(vm) {
            com.allternit.feature.chat.ChatCallbacks(
                onChooseModel = { pickerRequest += 1 },
                currentModel = host.currentModel,
                onEdit = { m -> editingId = vm.lastUserMessageId; prefill = com.allternit.feature.chat.ChatViewModel.strippedText(m.content) },
                onOpenSettings = host.openConnections,
                onConnectConnector = { host.openConnections() },
                onOpenArtifact = host.openArtifact,
                onOpenTerminal = host.openTerminal,
                onOpenConnect = { host.openConnections() },
                onOpenSession = { id -> host.openSession(id) },
                isKnownPack = { pack -> com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.any { it.isVendorBot && it.gatewayPack == pack } },
            )
        }
        Box(modifier.testTag("officeSheetThread")) {
            when {
                sessionId != null -> com.allternit.feature.chat.ChatScreen(
                    viewModel = vm, backend = host.backend, callbacks = callbacks,
                    editing = editingId != null, onCancelEdit = { editingId = null; prefill = "" },
                    greeting = {},
                    composer = {
                        host.composer(BotComposerSpec(
                            bot = bot, sessionOpen = true, onNewThread = { nav.open(BotRoute.Chat(bot.id, null, newThread = true)) },
                            placeholder = "Message ${bot.displayName}…", isStreaming = vm.isStreaming, sendDisabled = vm.isCreatingSession,
                            prefill = prefill, onPrefillConsumed = { prefill = null }, pickerRequest = pickerRequest, onStop = vm::stopStreaming,
                            onSend = { req -> val e = editingId; if (e != null) { editingId = null; vm.resendEdited(e, req) } else vm.send(req) },
                        ))
                    },
                    modifier = Modifier.fillMaxSize(),
                )
                error != null -> FriendlyState(FriendlyStyle.Error, "Couldn't open ${bot.displayName}", error.orEmpty(), actionTitle = "Try again", onAction = { scope.launch { resolve() } }) {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_chat_circle), null, tint = AllternitStatic.StatusError, modifier = Modifier.size(28.dp))
                }
                else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { LibrarySpinnerBox() }
            }
        }
    }

    /** The bot's computer: its desktop (View desktop, Take over / Hand back) and assigned computers. */
    @Composable
    fun Screen(botId: String, modifier: Modifier = Modifier) {
        val bot = store.bot(botId) ?: return
        Box(modifier) { BotComputerScreen(bot, host, store, nav, embedded = true) }
    }
}

/** Every screen Bots mode can push (iOS BotRoute, cut to the wave E screens). */
sealed interface BotRoute {
    data class Chat(val botId: String, val sessionId: String?, val newThread: Boolean = false) : BotRoute
    data class Page(val botId: String) : BotRoute
    data class Threads(val botId: String?) : BotRoute
    data class Project(val project: BotProjectSummary) : BotRoute
    data class Tasks(val botId: String) : BotRoute
    data class Channels(val botId: String) : BotRoute
    data class Computer(val botId: String) : BotRoute
    data class Stage(val botId: String) : BotRoute
    /** The full Bot Home dashboard (iOS BotHomeView). */
    data class Home(val botId: String) : BotRoute
    /** The agent editor (iOS AgentDetailView). */
    data class Settings(val botId: String) : BotRoute
    data class BotHome(val botId: String, val tab: BotHomeTab) : BotRoute
    data class Group(val groupId: String) : BotRoute
    /** A chat with coding agents (rooms/). */
    data class AgentRoom(val roomId: String) : BotRoute
    /** Group chats (iOS GroupsListView). */
    data object Groups : BotRoute
    data class ProjectThread(val thread: BotThread) : BotRoute
    data object Hub : BotRoute
    data object Marketplace : BotRoute
    data class Listing(val id: String) : BotRoute
    data class FileEditor(val botId: String, val file: WorkspaceFileInfo) : BotRoute
    data object Activity : BotRoute
    data object TeamReplay : BotRoute
    data class ActivityDetail(val thread: AgentActivityThread) : BotRoute
    data object Decisions : BotRoute
    /** The bots' Office floor (iOS BotRoute.office). */
    data object Office : BotRoute
    /** The Office's company pages. */
    data object OfficeCompany : BotRoute
}

/** The bot a pushed route is about, for the mode orb's face; null for team-level routes. */
internal fun BotRoute.focusedBotId(): String? = when (this) {
    is BotRoute.Chat -> botId
    is BotRoute.Page -> botId
    is BotRoute.Threads -> botId
    is BotRoute.Tasks -> botId
    is BotRoute.Channels -> botId
    is BotRoute.Computer -> botId
    is BotRoute.Stage -> botId
    is BotRoute.Home -> botId
    is BotRoute.Settings -> botId
    is BotRoute.BotHome -> botId
    is BotRoute.FileEditor -> botId
    else -> null
}

/** Bots mode's back stack (iOS BotNavigator). */
class BotNavigator {
    val path = mutableStateListOf<BotRoute>()
    fun open(route: BotRoute) { path.add(route) }
    fun back() { if (path.isNotEmpty()) path.removeAt(path.lastIndex) }
    fun reset(route: BotRoute? = null) { path.clear(); route?.let { path.add(it) } }
    /** iOS openThread: its chat, or its thread page while it has no session or its result waits on the owner's approval (Approve + Open chat there). */
    fun openThread(thread: BotThread) {
        val sid = thread.currentSessionId
        if (sid != null && !thread.needsApproval) open(BotRoute.Chat(thread.botId, sid)) else open(BotRoute.ProjectThread(thread))
    }
}

/** Bots mode pause (iOS BotPauseModel): `GET/PUT /api/v1/bots/pause` on the computer. */
internal class BotPauseModel(private val backend: ChatBackend) {
    var paused by mutableStateOf(false); private set

    suspend fun refresh() {
        (backend.runtimeResult("GET", "/api/v1/bots/pause", doing = "check pause").orNull() as? kotlinx.serialization.json.JsonObject)
            ?.get("paused")?.let { paused = (it as? JsonPrimitive)?.booleanOrNull ?: paused }
    }

    suspend fun toggle() {
        val body = "{\"paused\":${!paused},\"by\":\"android\"}"
        (backend.runtimeResult("PUT", "/api/v1/bots/pause", body, "pause your bots").orNull() as? kotlinx.serialization.json.JsonObject)
            ?.get("paused")?.let { paused = (it as? JsonPrimitive)?.booleanOrNull ?: paused }
    }
}

/** The roster layouts (iOS OverviewLayout list / grid / deck). */
enum class RosterLayout(val raw: String, val label: String) { List("list", "List"), Grid("grid", "Grid"), Deck("deck", "Deck") }

/** Where the shell asks Bots mode to go on open (iOS BotModeStore.pendingOpenBotId / pendingRoute). */
class BotsLaunch(val openBotId: String? = null, val route: BotRoute? = null, val projectId: String? = null, val openMain: Boolean = false, val openSessionId: String? = null, val resetRoot: Boolean = false, val createBot: Boolean = false, val templateIds: List<String>? = null)

/**
 * Bots mode root (iOS BotsModeRootView): header "Bots" with search and the options sheet, the
 * paused banner, then the launchpad; every pushed screen draws over it from [BotNavigator].
 */
@Composable
fun BotsModeRoot(host: BotsHost, store: BotModeStore, launch: BotsLaunch = BotsLaunch()) {
    val c = AllternitTheme.colors
    val look = com.allternit.core.design.LocalLookChrome.current
    val scope = rememberCoroutineScope()
    val nav = remember { BotNavigator() }
    val pause = remember { BotPauseModel(host.backend) }
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var optionsOpen by remember { mutableStateOf(false) }
    var threadsOpen by remember { mutableStateOf(false) }
    var newProjectOpen by remember { mutableStateOf(false) }
    var projectsOpen by remember { mutableStateOf(false) }
    // The drawer rail's "+" (and New pill > Create bot) asks the launchpad to open its new-bot sheet.
    var createBotTick by remember { mutableStateOf(0) }
    // A gift-email link opens the template sheet (launch.templateIds, picked first known id).
    var templateTick by remember { mutableStateOf(0) }

    LaunchedEffect(launch) {
        if (launch.resetRoot || launch.createBot) nav.reset()
        if (launch.createBot) createBotTick++
        if (launch.templateIds != null) { nav.reset(); templateTick++ }
        launch.openBotId?.let { nav.reset(BotRoute.Chat(it, launch.openSessionId)) }
        launch.route?.let { nav.reset(it) }
        // allternit://call/main (iOS .callMain): the main bot's chat, or the bots list when there is none.
        if (launch.openMain) {
            store.refreshAgents()
            store.agents.firstOrNull { it.isMainBot }?.let { nav.reset(BotRoute.Chat(it.id, null)) }
        }
        // A bot project from Projects or search (iOS pendingRoute .project).
        launch.projectId?.let { id ->
            store.refreshProjects()
            store.projects.firstOrNull { it.id == id }?.let { nav.reset(BotRoute.Project(it)) }
        }
    }
    LaunchedEffect(host.signedIn) { if (host.signedIn) pause.refresh() }
    BackHandler(enabled = nav.path.isNotEmpty()) { nav.back() }

    val top = nav.path.lastOrNull()
    // The shell's mode orb shows this bot's face; the team page (and leaving Bots mode) clears it.
    val focusId = top?.focusedBotId()
    LaunchedEffect(focusId) { store.focusedBotId = focusId }
    DisposableEffect(store) { onDispose { store.focusedBotId = null } }
    if (top != null) {
        // Chats and group rooms show the Look's wallpaper; every other pushed page stays solid.
        val page = if (top is BotRoute.Chat || top is BotRoute.Group) look.pageFill(c.bgPrimary) else c.bgPrimary
        Box(Modifier.fillMaxSize().background(page)) { BotRouteDestination(top, host, store, nav) }
        return
    }

    Column(Modifier.fillMaxSize().background(look.pageFill(c.bgPrimary)).statusBarsPadding().testTag("botsModeRoot")) {
        // Item 9: the search field drops in at the very top in place of the bar; Cancel clears and closes it.
        if (searching) LibraryTopSearch(true, query, "Search bots", "botsSearchField", onCancel = { query = ""; searching = false }) { query = it }
        else LibraryHeader(
            title = "Bots", onBack = null, leading = host.menuButton,
            // The BOTS wordmark left-aligned, the word alone (iOS ShellWordmark); no pages menu behind it.
            titleContent = { PixelWordmark(height = 16.dp, suffix = "BOTS", wordOnly = true) },
            trailing = {
                // SPEC batch 2 table 2: Sessions · Pages, no Search and no Filter on a mode home. Sessions opens the bot
                // sessions view; Bots options (Office, Threads, Pause and the rest) sit under the Pages menu.
                Box {
                    LibraryIconButton(
                        DesignR.drawable.ph_list_checks,
                        if (store.waitingCount > 0) "Bot sessions · ${store.waitingCount} waiting on you" else "Bot sessions", "botsSessionsButton",
                        iconSize = 20,
                    ) { nav.open(BotRoute.Threads(null)) }
                    if (store.waitingCount > 0) Box(Modifier.align(Alignment.TopEnd).padding(top = 10.dp, end = 10.dp)) { Dot(AllternitStatic.StatusWarning, 7.dp) }
                }
                // RAIL-SPEC section 5: Office, Pause/Resume all, Connections, Replay intro, Projects, Group chats, then the
                // Android-only rows (Threads, Agent hub, Decisions, Agent activity, Team messages). Every row closes the menu first.
                com.allternit.feature.artifacts.ModePagesButton(extra = { dismiss ->
                    @Composable
                    fun item(label: String, icon: Int, tag: String, onClick: () -> Unit) = androidx.compose.material3.DropdownMenuItem(
                        text = { Text(label, color = c.textPrimary, fontSize = 15.sp) },
                        leadingIcon = { Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp)) },
                        onClick = { dismiss(); onClick() },
                        modifier = Modifier.testTag(tag),
                    )
                    if (host.officeCompany != null) item("Office", com.allternit.core.design.R.drawable.ph_house, "botsMenuOffice") { nav.open(BotRoute.Office) }
                    item(
                        if (pause.paused) "Resume all bots" else "Pause all bots",
                        if (pause.paused) DesignR.drawable.ph_play_fill else com.allternit.core.design.R.drawable.ph_stop_fill, "botsMenuPause",
                    ) { scope.launch { pause.toggle() } }
                    item("Connections", DesignR.drawable.ph_plugs_connected, "botsMenuConnections") { host.openConnections() }
                    item("Replay intro", DesignR.drawable.ph_clock_counter_clockwise, "botsMenuReplayIntro") { host.replayIntro() }
                    item("Projects", DesignR.drawable.ph_folder, "botsMenuProjects") { scope.launch { store.refreshProjects() }; projectsOpen = true }
                    item("Group chats", com.allternit.core.design.R.drawable.ph_chat_circle, "botsMenuGroups") { nav.open(BotRoute.Groups) }
                    androidx.compose.material3.DropdownMenuItem(
                        text = { Text(if (store.waitingCount > 0) "More · ${store.waitingCount} waiting" else "More", color = c.textPrimary, fontSize = 15.sp) },
                        leadingIcon = { Icon(painterResource(DesignR.drawable.ph_sliders_horizontal), null, tint = c.textPrimary, modifier = Modifier.size(20.dp)) },
                        onClick = { dismiss(); optionsOpen = true },
                        modifier = Modifier.testTag("botsOptions"),
                    )
                })
            },
        )
        if (pause.paused) PausedBanner()
        if (!host.signedIn) {
            FriendlyState(
                FriendlyStyle.Empty, "Sign in to meet your bots", "Your bots, their threads and group chats live in your account.",
                actionTitle = "Sign in", onAction = host.openSignIn,
            ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_house), null, tint = c.accentPrimary, modifier = Modifier.size(28.dp)) }
        } else {
            BotLaunchpad(host, store, nav, query, Modifier.weight(1f), createBotTick, templateTick, launch.templateIds.orEmpty())
        }
    }

    if (optionsOpen) BotsOptionsSheet(
        waiting = store.waitingCount,
        onDismiss = { optionsOpen = false },
        onThreads = { optionsOpen = false; threadsOpen = true },
        onHub = { optionsOpen = false; nav.open(BotRoute.Hub) },
        onDecisions = { optionsOpen = false; nav.open(BotRoute.Decisions) },
        onActivity = { optionsOpen = false; nav.open(BotRoute.Activity) },
        onTeamReplay = { optionsOpen = false; nav.open(BotRoute.TeamReplay) },
    )
    // SPEC batch 2 section 6: Bots New project is the regular New project sheet; the create call is BotsApi.createProject
    // (kind bot), and the project opens by its id.
    if (newProjectOpen) com.allternit.feature.projects.NewProjectSheet(onDismiss = { newProjectOpen = false }, modes = listOf(com.allternit.feature.projects.ProjectMode.Bot)) { _, title, description ->
        when (val r = BotsApi.createProject(BotsApi.NewProjectKind.Bot, title, description)) {
            is BotsResult.Ok -> {
                store.refreshProjects()
                store.projects.firstOrNull { it.id == r.value }?.let { nav.open(BotRoute.Project(it)) }
                Result.success(Unit)
            }
            is BotsResult.Failed -> Result.failure(IllegalStateException(r.message))
        }
    }
    if (projectsOpen) LibrarySheet(title = "Projects", testTag = "botsProjectsSheet", onDismiss = { projectsOpen = false }, trailing = LibrarySheetAction("Done", bold = true) { projectsOpen = false }) {
        RowGroup(Modifier.padding(vertical = 8.dp)) {
            NavRow("New project", DesignR.drawable.ph_plus, null, "botsProjectsNew", last = store.projects.isEmpty()) { projectsOpen = false; newProjectOpen = true }
            store.projects.forEachIndexed { i, p ->
                NavRow(p.title, DesignR.drawable.ph_folder, null, "botsProject_${p.id}", last = i == store.projects.lastIndex) { projectsOpen = false; nav.open(BotRoute.Project(p)) }
            }
        }
    }
    if (threadsOpen) LibrarySheet(title = "Threads", testTag = "botsThreadsSheet", onDismiss = { threadsOpen = false }, trailing = LibrarySheetAction("Done", bold = true) { threadsOpen = false }) {
        BotThreadsOverview(store, botId = null, title = "Welcome back.", modifier = Modifier.heightIn(max = 620.dp)) { t -> threadsOpen = false; nav.openThread(t) }
    }
}

/** iOS PausedBanner. */
@Composable
private fun PausedBanner() {
    Text(
        "All bots are paused. Routines and automatic replies are on hold. Your own messages still run.",
        color = AllternitTheme.colors.textPrimary, fontSize = 13.sp,
        modifier = Modifier.fillMaxWidth().background(AllternitStatic.StatusWarning.copy(alpha = 0.16f)).padding(horizontal = 16.dp, vertical = 10.dp).testTag("botsPausedBanner"),
    )
}

/** iOS BotsOptionsPopover as a sheet (no menus): Threads, Agent hub, Decisions, Activity, Pause, Connections. */
@Composable
private fun BotsOptionsSheet(
    waiting: Int, onDismiss: () -> Unit, onThreads: () -> Unit, onHub: () -> Unit, onDecisions: () -> Unit,
    onActivity: () -> Unit, onTeamReplay: () -> Unit,
) {
    LibrarySheet(title = "More", testTag = "botsOptionsSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        RowGroup(Modifier.padding(vertical = 8.dp)) {
            NavRow("Threads", com.allternit.core.design.R.drawable.ph_list, if (waiting > 0) "$waiting waiting" else null, "botsOptionsThreads", last = false, onClick = onThreads)
            NavRow("Agent hub", com.allternit.core.design.R.drawable.ph_squares_four, null, "botsOptionsHub", last = false, onClick = onHub)
            NavRow("Decisions", com.allternit.core.design.R.drawable.ph_question, null, "botsOptionsDecisions", last = false, onClick = onDecisions)
            NavRow("Agent activity", com.allternit.core.design.R.drawable.ph_chat_circle, null, "botsOptionsActivity", last = false, onClick = onActivity)
            NavRow("Team messages", com.allternit.core.design.R.drawable.ph_chat_circle, null, "botsOptionsTeamReplay", onClick = onTeamReplay)
        }
        Gap(16.dp)
    }
}

/**
 * The Bots home (iOS BotLaunchpadView, I25 option E): a session overview with the main bot big on top, the bots
 * grouped (group chats, else projects, then Unassigned), one row per bot, one New bot row, and the launch composer
 * with its To: line. A send to one bot starts a thread for it; a send to the team starts a bot project the main bot
 * coordinates.
 */
@Composable
private fun BotLaunchpad(host: BotsHost, store: BotModeStore, nav: BotNavigator, query: String, modifier: Modifier, createBotTick: Int = 0, templateTick: Int = 0, templateIds: List<String> = emptyList()) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var selectedBotId by remember { mutableStateOf<String?>(null) }
    // "@ > Runtimes" or the To: sheet: the runtime (id to name) the next send goes to; × returns to the bot/project target.
    var runtimeTo by remember { mutableStateOf<Pair<String, String>?>(null) }
    val rtContext = androidx.compose.ui.platform.LocalContext.current.applicationContext
    LaunchedEffect(Unit) { runCatching { com.allternit.feature.bots.runtimes.RuntimeRegistry.load(rtContext) } }
    val runtimeRegistry by com.allternit.feature.bots.runtimes.RuntimeRegistry.installed.collectAsState()
    var busy by remember { mutableStateOf(false) }
    var hint by remember { mutableStateOf<String?>(null) }
    var newBotOpen by remember { mutableStateOf(false) }
    // Harness & Bots 2.0: the empty state opens the form on the Runtime · Brain · Bot picker.
    var newBotPicker by remember { mutableStateOf(false) }
    var templatesOpen by remember { mutableStateOf(false) }
    var mainSetupOpen by remember { mutableStateOf(false) }
    var toPickerOpen by remember { mutableStateOf(false) }
    var templateError by remember { mutableStateOf<String?>(null) }
    /** An account bot's page (no computer): what it is, and that it runs once a computer connects. */
    var accountPage by remember { mutableStateOf<AccountBot?>(null) }
    var prefill by remember { mutableStateOf<String?>(null) }
    var collapsed by remember { mutableStateOf(setOf<String>()) }
    var templates by remember { mutableStateOf<List<AgentTemplate>>(emptyList()) }
    var routines by remember { mutableStateOf<List<AutomationRoutine>>(emptyList()) }
    var teams by remember { mutableStateOf<List<TeamTemplate>>(emptyList()) }
    // The 69 gallery: the deck's Templates button toggles it, typing opens it (Desktop galleryIsOpen).
    var galleryPinned by remember { mutableStateOf(false) }
    var typing by remember { mutableStateOf(false) }
    var galleryTab by remember { mutableStateOf(GalleryTab.BotTemplates) }
    var vendorOpen by remember { mutableStateOf(false) }
    // 75: the gallery closes by the Templates chip again or the visible close button; typing reopens it.
    var galleryHidden by remember { mutableStateOf(false) }
    // 77: a tapped bot template opens its detail card; a tapped team opens the team sheet.
    var detailTemplate by remember { mutableStateOf<AgentTemplate?>(null) }
    var openTeam by remember { mutableStateOf<TeamTemplate?>(null) }
    // 68 drag: the dragged bot, its pointer position in root coordinates and each slot's bounds.
    var dragId by remember { mutableStateOf<String?>(null) }
    var dragPos by remember { mutableStateOf(Offset.Zero) }
    val slotBounds = remember { mutableStateMapOf<Int, Rect>() }
    val appContext = LocalContext.current.applicationContext

    val bots = store.bots
    LaunchedEffect(createBotTick) { if (createBotTick > 0) { newBotPicker = bots.isEmpty(); newBotOpen = true } }
    LaunchedEffect(templateTick) { if (templateTick > 0) templatesOpen = true }
    val mainBot = bots.firstOrNull { it.isMainBot }
    val mainName = mainBot?.displayName ?: "Gizzi"
    // 68: with no main-bot record after a good load, the 65 setup opens once on its own (Desktop BotModeRail.tsx:150-153).
    var sawLoad by remember { mutableStateOf(false) }
    var autoOffered by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(store.agentsLoading) { if (store.agentsLoading) sawLoad = true }
    LaunchedEffect(sawLoad, store.agentsLoading, store.agentsError, mainBot == null) {
        if (sawLoad && !store.agentsLoading && store.agentsError == null && mainBot == null && !autoOffered) { autoOffered = true; mainSetupOpen = true }
    }
    val selected = selectedBotId?.let { id -> bots.firstOrNull { it.id == id } }

    fun statusOf(b: BotRecord): RosterStatus = when {
        store.waitingCount(b.id) > 0 -> RosterStatus.Waiting
        store.workingCount(b.id) > 0 -> RosterStatus.Working
        else -> RosterStatus.Idle
    }

    LaunchedEffect(Unit) {
        store.refreshAll()
        // iOS polls threads and projects every 20 s while the launchpad is up.
        while (true) {
            delay(20_000)
            if (store.noComputer) continue // no computer: every call answers 428, so the poll stays quiet
            store.refreshThreads()
            store.refreshProjects()
        }
    }

    val needle = query.trim().lowercase()
    fun matches(b: BotRecord) = needle.isEmpty() || b.displayName.lowercase().contains(needle)
    fun latestThread(b: BotRecord) = store.threads(b.id).maxByOrNull { it.lastActivityAt }
    fun createFromTemplate(t: AgentTemplate) {
        scope.launch {
            when (val r = BotsApi.createFromTemplate(t.id)) {
                is BotsResult.Ok -> store.refreshAgents()
                is BotsResult.Failed -> if (r.status == 428 || isNoComputerMessage(r.message)) {
                    // No computer: a template saves an account bot and shows its page.
                    when (val a = BotsApi.saveAccountBot(t.name, t.description)) {
                        is BotsResult.Ok -> { store.refreshAgents(); accountPage = a.value }
                        is BotsResult.Failed -> templateError = a.message
                    }
                } else templateError = r.message
            }
        }
    }
    // Bots home E always: with no session rows the page shows one calm row and the templates, never a whole-page empty state.
    val showsEmpty = bots.none { !it.isMainBot } && !store.agentsLoading && needle.isEmpty()
    val galleryOpen = !galleryHidden && (galleryPinned || typing)
    LaunchedEffect(showsEmpty, galleryOpen) {
        if ((showsEmpty || galleryOpen) && templates.isEmpty()) {
            // Offline or an empty answer: the bundled template catalog, so the gallery never shows no rows.
            templates = (BotsApi.listTemplates() as? BotsResult.Ok)?.value?.takeIf { it.isNotEmpty() }
                ?: BundledTemplates.get(appContext).bots.map { AgentTemplate(BundledTemplates.ID_PREFIX + it.id, it.name, it.tagline, it.category) }
        }
        if (galleryOpen) {
            teams = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { BundledTemplates.get(appContext).teams }
            (BotsApi.listRoutines() as? BotsResult.Ok)?.let { routines = it.value }
        }
    }
    // Group chats, else projects, then Unassigned; a bot sits in the first group that has it.
    val others = bots.filter { !it.isMainBot && matches(it) }
    fun recent(l: List<BotRecord>) = l.sortedByDescending { b -> latestThread(b)?.lastActivityAt.orEmpty() }
    val sections = buildList<Pair<Pair<String, String>, List<BotRecord>>> {
        val placed = mutableSetOf<String>()
        if (store.groups.isNotEmpty()) {
            store.groups.sortedBy { it.name.lowercase() }.forEach { g ->
                val members = others.filter { it.id in g.memberIds && it.id !in placed }
                placed += members.map { it.id }
                if (members.isNotEmpty()) add(("group-${g.id}" to g.name) to recent(members))
            }
        } else {
            store.projects.forEach { p ->
                val members = others.filter { it.id in p.botIds && it.id !in placed }
                placed += members.map { it.id }
                if (members.isNotEmpty()) add(("project-${p.id}" to p.title) to recent(members))
            }
        }
        val rest = others.filter { it.id !in placed }
        if (rest.isNotEmpty()) add(("unassigned" to "Unassigned") to recent(rest))
    }

    val resolver = androidx.compose.ui.platform.LocalContext.current.contentResolver
    var restore by remember { mutableStateOf<List<com.allternit.feature.chat.ChatAttachmentInput>?>(null) }
    fun send(req: ChatSendRequest) {
        val text = req.text.trim()
        if (text.isEmpty() || busy) return
        hint = null
        busy = true
        scope.launch {
            // Upload first: a failed upload stops here before any thread or project exists, and the files go back to the composer.
            val refs = when (val u = BotAttachments.upload(host.backend, resolver, req.attachments)) {
                is BotsResult.Ok -> u.value
                is BotsResult.Failed -> { hint = u.message; prefill = text; restore = req.attachments; busy = false; return@launch }
            }
            val bot = selected ?: mainBot.takeIf { req.runtimeTargetId != null }
            if (bot != null) {
                val sid = store.newThreadSession(bot, BotModeStore.projectTitle(text))
                // A runtime target: open the thread and let its chat send into the runtime session (bubble + card), not a plain message.
                val toRuntime = req.runtimeTargetId != null && sid is BotsResult.Ok
                if (toRuntime) { PendingRuntimeSend.sessionId = (sid as BotsResult.Ok).value; PendingRuntimeSend.request = req.copy(text = text, attachments = emptyList()) }
                val sent = if (toRuntime) sid else (sid as? BotsResult.Ok)?.let { BotsApi.sendUserMessage(it.value, text, refs) }
                if (sid is BotsResult.Ok && sent is BotsResult.Ok) {
                    if (toRuntime) runtimeTo = null
                    nav.open(BotRoute.Chat(bot.id, sid.value))
                    store.refreshThreads()
                } else {
                    hint = "${bot.displayName} couldn't start that. Try again."
                    prefill = text; restore = req.attachments
                }
            } else {
                val pid = BotsApi.createBotProject(BotModeStore.projectTitle(text))
                val sent = (pid as? BotsResult.Ok)?.let { BotsApi.sendToCoordinator(it.value, text, refs) }
                if (pid is BotsResult.Ok && sent is BotsResult.Ok) {
                    store.refreshProjects()
                    store.projects.firstOrNull { it.id == pid.value }?.let { nav.open(BotRoute.Project(it)) }
                } else {
                    hint = "$mainName couldn't start that project. Try again."
                    prefill = text; restore = req.attachments
                }
            }
            busy = false
        }
    }

    Column(modifier.fillMaxWidth()) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(top = 8.dp, bottom = 12.dp).testTag("botsOverview"), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            val gizzi = "gizzi".contains(needle)
            if (mainBot != null) { if (matches(mainBot)) MainBotHeader(mainBot, statusOf(mainBot), latestThread(mainBot)?.let { t -> t.statusLine?.takeIf { l -> l.isNotEmpty() } ?: t.displayTitle } ?: mainBot.tagline) { nav.open(BotRoute.Chat(mainBot.id, null)) } }
            else if (needle.isEmpty() || gizzi) DefaultMainBotHeader { mainSetupOpen = true }
            if (needle.isEmpty()) PromotedSlots(
                store, bots.filter { !it.isMainBot }, dragging = dragId, dragPos = dragPos, slotBounds = slotBounds,
                onOpen = { nav.open(BotRoute.Chat(it, null)) }, onUnpromote = { store.togglePin(it) },
            )
            AnimatedVisibility(galleryOpen && needle.isEmpty(), enter = expandVertically(spring(dampingRatio = 0.8f, stiffness = 380f)), exit = shrinkVertically()) {
                BotsHomeGallery(
                    tab = galleryTab, onTab = { galleryTab = it },
                    botTemplates = templates, teams = teams, routines = routines.filter { it.isEnabled },
                    botName = { id -> bots.firstOrNull { it.id == id }?.displayName },
                    onBotTemplate = { detailTemplate = it },
                    onTeam = { openTeam = it },
                    onConnectedBot = { vendorOpen = true },
                    onClose = { galleryPinned = false; galleryHidden = true },
                    onRoutine = { r -> r.agentId?.let { nav.open(BotRoute.Chat(it, null)) } },
                )
            }
            if (!(galleryOpen && needle.isEmpty())) sections.forEach { (head, list) ->
                val (key, title) = head
                val folded = key in collapsed
                Column {
                    val view = LocalView.current
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 36.dp).testTag("botsGroup$key")
                            .clickable(role = Role.Button, onClickLabel = if (folded) "Expand $title" else "Collapse $title") { Haptics.perform(view, Haptics.Kind.Tap); collapsed = if (folded) collapsed - key else collapsed + key }
                            .padding(horizontal = 20.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(title, color = c.textTertiary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_down), null, tint = c.textTertiary, modifier = Modifier.size(11.dp).rotate(if (folded) -90f else 0f))
                    }
                    if (!folded) list.forEach { b ->
                        SessionRow(
                            b, runtimeTag(b), latestThread(b), statusOf(b),
                            dragged = dragId == b.id,
                            onTogglePin = { hint = store.togglePin(b.id) },
                            onDragStart = { pos -> dragId = b.id; dragPos = pos },
                            onDrag = { delta -> dragPos += delta },
                            onDragEnd = {
                                val slot = slotBounds.entries.firstOrNull { dragPos in it.value }?.key
                                if (slot != null) hint = store.placePromoted(b.id, slot)
                                dragId = null
                            },
                            onDragCancel = { dragId = null },
                        ) { nav.open(BotRoute.Chat(b.id, null)) }
                    }
                }
            }
            if (sections.isEmpty() && needle.isEmpty() && !galleryOpen) {
                EmptyRow(if (store.agentsLoading) "Loading your bots\u2026" else "No bot sessions yet")
                if (showsEmpty) BotsHomeGallery(
                    tab = GalleryTab.BotTemplates, onTab = {}, botTemplates = templates.take(3), teams = emptyList(), routines = emptyList(),
                    botName = { null }, onBotTemplate = ::createFromTemplate, onTeam = {}, onRoutine = {}, showTabs = false,
                )
            }
            if (store.noComputer) store.accountBots.forEach { b ->
                SessionRow(b.title.let { t -> BotRecord(JsonObject(mapOf("id" to JsonPrimitive(b.id), "name" to JsonPrimitive(t)))) }, "Runs when a computer connects", null, RosterStatus.Idle) { accountPage = b }
            }
            NewBotRow { newBotPicker = bots.isEmpty(); newBotOpen = true }
        }
        // One small chip above the composer, never a second full-width banner (the composer's own no-computer card is off on this page).
        // N14: hidden while the keyboard is up (the composer is focused) so it never covers content.
        val imeUp = androidx.compose.foundation.layout.WindowInsets.ime.getBottom(androidx.compose.ui.platform.LocalDensity.current) > 0
        if (!imeUp && (store.agentsError?.isNotBlank() == true || host.noComputer())) ComputerChip("Can't reach your computer")
        // The launch composer (iOS BotLaunchComposer): the To: line, the card, the hint.
        Column(Modifier.fillMaxWidth().imePadding().navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(Modifier.padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("To:", color = c.textTertiary, fontSize = 12.5.sp)
                val view = LocalView.current
                Row(
                    Modifier.clip(CircleShape).testTag("botsLaunchTo").clickable(role = Role.Button, onClickLabel = "Choose who to send to") { Haptics.perform(view, Haptics.Kind.Tap); toPickerOpen = true }
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    if (runtimeTo != null) {
                        val (rid, rname) = runtimeTo!!
                        com.allternit.core.design.ProviderLogoMark(rid, 18.dp)
                        Text("$rname · new thread", color = c.textSecondary, fontSize = 12.5.sp, maxLines = 1)
                    } else if (selected != null) {
                        BotAvatar(selected, 18.dp)
                        com.allternit.core.design.BotNameText(selected.displayName, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 1)
                        Text("· ${statusOf(selected).word}", color = statusOf(selected).tone(), fontSize = 12.5.sp)
                    } else com.allternit.core.design.BotNameText("$mainName · new project", color = c.textSecondary, fontSize = 12.5.sp)
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_down), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
                }
                if (runtimeTo != null) Text("×", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.clip(CircleShape).testTag("botsLaunchToClear").clickable { runtimeTo = null }.padding(4.dp))
                else if (selected != null) Text("×", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.clip(CircleShape).testTag("botsLaunchToClear").clickable { selectedBotId = null }.padding(4.dp))
            }
            host.composer(
                BotComposerSpec(
                    bot = selected,
                    placeholder = selected?.let { "Ask ${it.displayName} to…" } ?: "e.g. Get the pricing page ready for Monday and check we still beat Lambda on H100s…",
                    sendDisabled = busy, prefill = prefill, onPrefillConsumed = { prefill = null }, onSend = ::send,
                    onTemplates = { if (galleryOpen) { galleryPinned = false; galleryHidden = true } else { galleryHidden = false; galleryPinned = true } },
                    onTyping = { typing = it; if (it) galleryHidden = false },
                    onCreateBot = { newBotPicker = bots.isEmpty(); newBotOpen = true },
                    restoreAttachments = restore, onAttachmentsRestored = { restore = null },
                    runtimeTarget = runtimeTo, onRuntimeTarget = { runtimeTo = it },
                ),
            )
            hint?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 18.dp).testTag("botsLaunchHint")) }
        }
    }

    if (mainSetupOpen) {
        val picker = host.mainBotPicker
        if (picker != null && bots.isNotEmpty()) picker({ mainSetupOpen = false }) { scope.launch { store.refreshAll(); mainSetupOpen = false } }
        else NewBotSheet(store = store, host = host, onBrowseTemplates = null, onDismiss = { mainSetupOpen = false }, onCreated = { scope.launch { store.refreshAll(); mainSetupOpen = false } })
    }
    if (toPickerOpen) LibrarySheet(title = "Send to", testTag = "botsToSheet", onDismiss = { toPickerOpen = false }, trailing = LibrarySheetAction("Done", bold = true) { toPickerOpen = false }) {
        RowGroup(Modifier.padding(vertical = 8.dp)) {
            NavRow("$mainName · new project", null, if (selected == null && runtimeTo == null) "✓" else null, "botsToTeam", last = bots.isEmpty()) { selectedBotId = null; runtimeTo = null; toPickerOpen = false }
        }
        if (bots.isNotEmpty()) {
            SectionHeader("Send it to one bot")
            RowGroup {
                bots.sortedByDescending { it.isMainBot }.forEachIndexed { i, b ->
                    NavRow(b.displayName, null, if (selected?.id == b.id && runtimeTo == null) "✓" else null, "botsTo${b.id}", last = i == bots.lastIndex) {
                        runtimeTo = null
                        selectedBotId = if (b.isMainBot) null else b.id
                        toPickerOpen = false
                    }
                }
            }
        }
        val pickable = com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.filter { it.id != "allternit" && it.category != "native" && it.id in runtimeRegistry }
        if (pickable.isNotEmpty()) {
            SectionHeader("Runtimes")
            RowGroup {
                pickable.forEachIndexed { i, r ->
                    NavRow("${r.name} · new thread", null, if (runtimeTo?.first == r.id) "✓" else null, "botsToRuntime${r.id}", last = i == pickable.lastIndex) { runtimeTo = r.id to r.name; toPickerOpen = false }
                }
            }
        }
        if (store.noComputer && store.accountBots.isNotEmpty()) {
            SectionHeader("Run when a computer connects")
            RowGroup { store.accountBots.forEachIndexed { i, b -> NavRow(b.title, null, null, "botsToAccount${b.id}", last = i == store.accountBots.lastIndex) { accountPage = b; toPickerOpen = false } } }
        }
        RowGroup(Modifier.padding(vertical = 12.dp)) {
            NavRow("New bot…", DesignR.drawable.ph_plus, null, "botsToVendor") { toPickerOpen = false; newBotOpen = true }
        }
    }
    if (newBotOpen) NewBotSheet(
        store = store,
        host = host,
        onBrowseTemplates = { newBotOpen = false; templatesOpen = true },
        onDismiss = { newBotOpen = false; newBotPicker = false },
        openPicker = newBotPicker,
        onCreated = { ids -> newBotOpen = false; newBotPicker = false; scope.launch {
            store.refreshAll()
            val first = ids.firstOrNull()
            if (first != null) nav.open(BotRoute.Chat(first, null))
            else BotsApi.lastSavedAccountBotId?.let { id -> BotsApi.lastSavedAccountBotId = null; accountPage = store.accountBots.firstOrNull { it.id == id } }
        } },
    )
    detailTemplate?.let { t ->
        BotTemplateDetailSheet(t, BundledTemplates.get(appContext).bots.firstOrNull { BundledTemplates.ID_PREFIX + it.id == t.id }, onDismiss = { detailTemplate = null }) { detailTemplate = null; createFromTemplate(t) }
    }
    openTeam?.let { t -> TeamTemplateSheet(t, BundledTemplates.get(appContext), remember(store) { TeamStarter { store.refreshAgents() } }, onDismiss = { openTeam = null }) }
    // Bring a Connected bot: the same sheet the New bot form uses (BotForm VendorConnectSheet), opened from the gallery.
    if (vendorOpen) VendorConnectSheet(offerMain = false, onDismiss = { vendorOpen = false }) { first, main ->
        vendorOpen = false
        scope.launch { store.refreshAll() }
        (main ?: first)?.let { nav.open(BotRoute.Chat(it, null)) }
    }
    if (templatesOpen) AgentTemplateSheet(onDismiss = { templatesOpen = false }, teamStarter = remember(store) { TeamStarter { store.refreshAgents() } }, preselectIds = templateIds) { t -> templatesOpen = false; createFromTemplate(t) }
    accountPage?.let { b ->
        LibrarySheet(title = b.title, testTag = "botsAccountPage", onDismiss = { accountPage = null }, trailing = LibrarySheetAction("Done", bold = true) { accountPage = null }) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("What it does", color = c.textTertiary, fontSize = 13.sp)
                Text(b.brief.ifBlank { "No brief yet. Add one in its settings once a computer runs it." }, color = if (b.brief.isBlank()) c.textTertiary else c.textPrimary, fontSize = 15.sp)
                if (store.noComputer) ConnectComputerRow() else Text("Your computer is picking this bot up. It shows in your bots in a moment.", color = c.textSecondary, fontSize = 13.sp)
            }
        }
    }
    templateError?.let { msg ->
        LibrarySheet(title = "Couldn't create the bot", testTag = "botsTemplateError", onDismiss = { templateError = null }, trailing = LibrarySheetAction("OK", bold = true) { templateError = null }) {
            Text(msg, color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.padding(20.dp))
        }
    }
}


/** Small badge text naming how the bot runs (its harness mode), else Allternit (iOS runtimeTag). */
private fun runtimeTag(b: BotRecord): String {
    val mode = b.raw.child("harness_config").str("mode").orEmpty()
    return if (mode.isEmpty()) "Allternit" else mode.replaceFirstChar { it.uppercase() }
}

/** The main bot, big at the top: 64 dp avatar, status dot, caption (iOS mainBotHeader). */
@Composable
private fun MainBotHeader(bot: BotRecord, status: RosterStatus, line: String, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Column(
        Modifier.fillMaxWidth().testTag("botsMainHeader")
            .clickable(role = Role.Button, onClickLabel = "Open ${bot.displayName}, ${status.word}") { Haptics.perform(view, Haptics.Kind.Tap); onOpen() }
            .padding(top = 4.dp, bottom = 2.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        val botId = bot.id
        DisposableEffect(botId) { onDispose { BotRosterPositions.faces.remove(botId) } }
        Box(Modifier.size(64.dp).onGloballyPositioned { BotRosterPositions.faces[botId] = it.boundsInRoot() }) {
            BotAvatar(bot, 64.dp)
            Box(Modifier.align(Alignment.BottomEnd).size(16.dp).clip(CircleShape).background(c.bgPrimary).padding(2.dp)) {
                Dot(if (status == RosterStatus.Idle) c.textTertiary else status.tone(), 12.dp)
            }
        }
        com.allternit.core.design.BotNameText(bot.displayName, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
        Text(line, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(horizontal = 24.dp))
    }
}

/** One row per bot: avatar, name, runtime badge, time, last line and the blue needs-you dot (iOS sessionRow). */
@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
private fun SessionRow(
    bot: BotRecord, runtime: String, latest: BotThread?, status: RosterStatus,
    dragged: Boolean = false, onTogglePin: (() -> Unit)? = null,
    onDragStart: ((Offset) -> Unit)? = null, onDrag: ((Offset) -> Unit)? = null, onDragEnd: (() -> Unit)? = null, onDragCancel: (() -> Unit)? = null,
    onOpen: () -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val line = latest?.let { it.statusLine?.takeIf { l -> l.isNotEmpty() } ?: it.displayTitle } ?: bot.tagline
    val botId = bot.id
    DisposableEffect(botId) { onDispose { BotRosterPositions.faces.remove(botId) } }
    // Long-press then drag the row onto a promoted slot (Desktop placeBot); the pin toggle stays as an accessibility action.
    var origin by remember { mutableStateOf(Offset.Zero) }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).testTag("botsRow$botId").alpha(if (dragged) 0.5f else 1f)
            .onGloballyPositioned { origin = it.boundsInRoot().topLeft }
            .semantics { if (onTogglePin != null) customActions = listOf(CustomAccessibilityAction("Promote or unpromote ${bot.displayName}") { onTogglePin(); true }) }
            .pointerInput(botId) {
                if (onDragStart != null) detectDragGesturesAfterLongPress(
                    onDragStart = { off -> Haptics.perform(view, Haptics.Kind.Tap); onDragStart(origin + off) },
                    onDrag = { change, amount -> change.consume(); onDrag?.invoke(amount) },
                    onDragEnd = { onDragEnd?.invoke() },
                    onDragCancel = { onDragCancel?.invoke() },
                )
            }
            .clickable(role = Role.Button, onClickLabel = "Open ${bot.displayName}, $runtime, ${status.word}") { Haptics.perform(view, Haptics.Kind.Tap); onOpen() }
            .padding(horizontal = 20.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(44.dp).onGloballyPositioned { BotRosterPositions.faces[botId] = it.boundsInRoot() }) { BotAvatar(bot, 44.dp) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                com.allternit.core.design.BotNameText(bot.displayName, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                Text(runtime, color = c.textTertiary, fontSize = 11.sp, maxLines = 1, modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 6.dp, vertical = 1.dp))
            }
            Text(line, color = c.textSecondary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(botTimeShort(latest?.lastActivityAt), color = c.textTertiary, fontSize = 12.sp)
            Box(Modifier.size(8.dp).clip(CircleShape).background(if (status == RosterStatus.Waiting) c.accentPrimary else Color.Transparent).semantics { if (status == RosterStatus.Waiting) contentDescription = "Needs you" })
        }
    }
}

/** The one New bot entry, the last row (iOS newBotRow). */
@Composable
private fun NewBotRow(onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).testTag("botsNewBot").clickable(role = Role.Button, onClickLabel = "New bot", onClick = onClick).padding(horizontal = 20.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(44.dp).border(BorderStroke(1.dp, c.borderStrong), CircleShape), contentAlignment = Alignment.Center) {
            Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
        }
        Text("New bot", color = c.textSecondary, fontSize = 16.sp)
    }
}

/**
 * Up to three promoted bots under the main bot (Desktop PromotedBotsRow, MAX_PROMOTED = 3): round avatar with its name,
 * a tap opens the bot's chat, its menu unpromotes. Empty slots stay as dashed circles. Saved per device in [BotModeStore.pinnedBotIds].
 */
@Composable
private fun PromotedSlots(
    store: BotModeStore, bots: List<BotRecord>, dragging: String?, dragPos: Offset, slotBounds: MutableMap<Int, Rect>,
    onOpen: (String) -> Unit, onUnpromote: (String) -> Unit,
) {
    val c = AllternitTheme.colors
    val promoted = store.pinnedBotIds.mapNotNull { id -> bots.firstOrNull { it.id == id } }.take(BotModeStore.MAX_PROMOTED)
    if (promoted.isEmpty() && dragging == null) return
    Row(Modifier.fillMaxWidth().testTag("botsPromoted"), horizontalArrangement = Arrangement.Center) {
        repeat(BotModeStore.MAX_PROMOTED) { i ->
            val b = promoted.getOrNull(i)
            var menu by remember { mutableStateOf(false) }
            val hot = dragging != null && slotBounds[i]?.contains(dragPos) == true
            Column(
                Modifier.width(92.dp).padding(horizontal = 6.dp).onGloballyPositioned { slotBounds[i] = it.boundsInRoot() }
                    .then(if (hot) Modifier.border(BorderStroke(2.dp, c.accentPrimary), RoundedCornerShape(16.dp)) else Modifier),
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (b != null) {
                    Box {
                        Box(Modifier.size(52.dp).clip(CircleShape).testTag("botsPromoted${b.id}").clickable(role = Role.Button, onClickLabel = "Open ${b.displayName}") { onOpen(b.id) }) { BotAvatar(b, 52.dp) }
                        Box(Modifier.align(Alignment.TopEnd).size(22.dp).clip(CircleShape).background(c.bgPanel).testTag("botsPromotedMenu${b.id}").clickable(role = Role.Button, onClickLabel = "Unpromote ${b.displayName}") { menu = true }, contentAlignment = Alignment.Center) {
                            Text("\u22EF", color = c.textSecondary, fontSize = 13.sp)
                        }
                        androidx.compose.material3.DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            androidx.compose.material3.DropdownMenuItem(text = { Text("Unpromote") }, onClick = { menu = false; onUnpromote(b.id) })
                        }
                    }
                    com.allternit.core.design.BotNameText(b.displayName, color = c.textSecondary, fontSize = 12.sp, maxLines = 1)
                } else {
                    Box(Modifier.size(52.dp).border(BorderStroke(1.dp, c.borderStrong), CircleShape), contentAlignment = Alignment.Center) {
                        Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textTertiary, modifier = Modifier.size(14.dp))
                    }
                    Text("Slot ${i + 1}", color = c.textTertiary, fontSize = 12.sp)
                }
            }
        }
    }
}

/** One calm row when there are no sessions (iOS emptyRow). */
@Composable
private fun EmptyRow(text: String) {
    Text(
        text, color = AllternitTheme.colors.textSecondary, fontSize = 15.sp,
        modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 20.dp, vertical = 14.dp).testTag("botsNoSessions"),
    )
}

internal enum class GalleryTab(val label: String) { BotTemplates("Bot templates"), Marketplace("Marketplace"), Routines("Routines") }

/**
 * The Bots home gallery (Desktop BotsHomeGallery, bots-home-gallery.ts): Bot templates (hub templates, else the bundled
 * catalog), Marketplace (team templates, "N bots · tagline") and Routines (enabled routines; a tap opens the bot's chat).
 * A 2-column grid; every card is real data, nothing invented.
 */
@Composable
private fun BotsHomeGallery(
    tab: GalleryTab, onTab: (GalleryTab) -> Unit,
    botTemplates: List<AgentTemplate>, teams: List<TeamTemplate>, routines: List<AutomationRoutine>,
    botName: (String) -> String?,
    onBotTemplate: (AgentTemplate) -> Unit, onTeam: (TeamTemplate) -> Unit, onRoutine: (AutomationRoutine) -> Unit,
    showTabs: Boolean = true,
    onConnectedBot: (() -> Unit)? = null,
    onClose: (() -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val bundled = BundledTemplates.cached()
    data class Card(val key: String, val title: String, val sub: String, val chip: String?, val color: Color?, val team: Boolean, val onClick: () -> Unit, val icon: Int? = null)
    val cards = when (tab) {
        GalleryTab.BotTemplates -> botTemplates.map { t ->
            val b = bundled?.bots?.firstOrNull { BundledTemplates.ID_PREFIX + it.id == t.id }
            Card("t${t.id}", t.name, t.description, t.category?.takeIf { it.isNotBlank() }, b?.color?.let(::parseHex), false, { onBotTemplate(t) })
        }
        GalleryTab.Marketplace -> listOfNotNull(
            onConnectedBot?.let { Card("connected", "Add a connected bot", "Bring a bot from a product your computer is signed in to", null, null, false, it, DesignR.drawable.ph_plugs_connected) },
        ) + teams.map { t -> Card("m${t.id}", t.title, "${t.botIds.size} bot${if (t.botIds.size == 1) "" else "s"} \u00B7 ${t.tagline}", null, null, true, { onTeam(t) }) }
        GalleryTab.Routines -> routines.map { r -> Card("r${r.id}", r.name, r.agentId?.let(botName) ?: "Routine", null, null, false, { onRoutine(r) }) }
    }
    Column(Modifier.fillMaxWidth().testTag("botsGallery").padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (showTabs) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
          Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.weight(1f).horizontalScroll(rememberScrollState())) {
            GalleryTab.values().forEach { t ->
                val on = t == tab
                Text(
                    t.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                    modifier = Modifier.heightIn(min = 36.dp).clip(CircleShape).background(if (on) c.fillNeutral else Color.Transparent).testTag("botsGalleryTab${t.name}")
                        .clickable(role = Role.Tab, onClickLabel = t.label) { onTab(t) }.padding(horizontal = 14.dp).wrapContentHeight(Alignment.CenterVertically),
                )
            }
          }
          if (onClose != null) Box(
            Modifier.size(44.dp).testTag("botsGalleryClose").clickable(role = Role.Button, onClickLabel = "Close templates", onClick = onClose),
            contentAlignment = Alignment.Center,
          ) { Icon(painterResource(DesignR.drawable.ph_x), null, tint = c.textSecondary, modifier = Modifier.size(16.dp)) }
        } else Text("Start from a template", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.heightIn(min = 36.dp).wrapContentHeight(Alignment.CenterVertically))
        if (cards.none { it.key != "connected" }) Text(
            when (tab) { GalleryTab.BotTemplates -> "No bot templates yet"; GalleryTab.Marketplace -> "No team templates yet"; GalleryTab.Routines -> "No routines are on yet" },
            color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(vertical = 14.dp).testTag("botsGalleryEmpty"),
        )
        cards.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                pair.forEach { card ->
                    val src = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
                    val pressed by src.collectIsPressedAsState()
                    Column(
                        Modifier.weight(1f).heightIn(min = 92.dp).clip(RoundedCornerShape(14.dp)).background(if (pressed) c.fillNeutral else c.bgPrimary)
                            .border(1.dp, c.borderSubtle, RoundedCornerShape(14.dp)).testTag("botsGalleryCard${card.key}")
                            .clickable(interactionSource = src, indication = null, role = Role.Button, onClickLabel = card.title, onClick = card.onClick).padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Box(Modifier.size(30.dp).clip(RoundedCornerShape(9.dp)).background(card.color ?: c.fillNeutral), contentAlignment = Alignment.Center) {
                            if (card.color != null) Text(card.title.take(1).uppercase(), color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                            else Icon(painterResource(card.icon ?: if (card.team) DesignR.drawable.ph_users_three else DesignR.drawable.ph_squares_four), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                        }
                        Text(card.title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (card.sub.isNotEmpty()) Text(card.sub, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        card.chip?.let { Text(it, color = c.textSecondary, fontSize = 11.sp, modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 2.dp)) }
                    }
                }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

/** No main bot record yet (no computer, or no bots): the default Gizzi identity and mascot, never "A://". */
@Composable
private fun DefaultMainBotHeader(onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        Modifier.fillMaxWidth().testTag("botsMainHeader").clickable(role = Role.Button, onClickLabel = "Set up your main bot", onClick = onOpen).padding(top = 4.dp, bottom = 2.dp).semantics(mergeDescendants = true) { contentDescription = "Gizzi, your main bot" },
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        androidx.compose.foundation.Image(painterResource(DesignR.drawable.gizzi_mascot), null, modifier = Modifier.size(64.dp))
        Text("Gizzi", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
        Text("Your main bot", color = c.textSecondary, fontSize = 13.sp)
    }
}

/** "Can't reach your computer" as a small chip above the composer (iOS ComputerChipSlot). */
@Composable
private fun ComputerChip(message: String) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp)) {
        Text(
            message, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 6.dp).testTag("botsComputerChip"),
        )
    }
}


/** A pushed screen's frame: a back header, then the content (iOS navigation bar on pushed screens). */
@Composable
internal fun BotScreen(title: String, nav: BotNavigator, subtitle: String? = null, testTag: String, trailing: @Composable () -> Unit = {}, dock: Boolean = false, content: @Composable () -> Unit) {
    if (dock) {
        BotDockFrame { dockContent -> Column(Modifier.fillMaxSize().statusBarsPadding().testTag(testTag)) {
            LibraryHeader(title = title, subtitle = subtitle, onBack = nav::back, backTag = "botsBack", trailing = trailing)
            Box(Modifier.weight(1f).fillMaxWidth().then(dockContent).padding(top = 48.dp)) { content() }
        } }
        return
    }
    Column(Modifier.fillMaxSize().statusBarsPadding().testTag(testTag)) {
        LibraryHeader(title = title, subtitle = subtitle, onBack = nav::back, backTag = "botsBack", trailing = trailing)
        Box(Modifier.weight(1f).fillMaxWidth()) { content() }
    }
}

/**
 * Docking title for a pushed Bots screen (UI feedback 11-25 A4/A6). The bar sits above the content, so the content's
 * scroller registers its real scroll in the frame's [com.allternit.core.design.DockScrollSlot]
 * (`rememberDockSourceScrollState()` / `rememberDockSourceLazyListState()`); that offset knows the scroll range, so a
 * page that overflows by less than the dock distance still docks at its bottom and one that fits never docks.
 * Content that registers nothing falls back to the scroll it consumes (nested scroll), in dp.
 */
@Composable
internal fun BotDockFrame(body: @Composable (Modifier) -> Unit) {
    val slot = androidx.compose.runtime.remember { com.allternit.core.design.DockScrollSlot() }
    val density = androidx.compose.ui.platform.LocalDensity.current.density
    val y = androidx.compose.runtime.remember { androidx.compose.runtime.mutableFloatStateOf(0f) }
    val connection = androidx.compose.runtime.remember(density) {
        object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
            override fun onPostScroll(consumed: androidx.compose.ui.geometry.Offset, available: androidx.compose.ui.geometry.Offset, source: androidx.compose.ui.input.nestedscroll.NestedScrollSource): androidx.compose.ui.geometry.Offset {
                y.floatValue = (y.floatValue - consumed.y / density).coerceAtLeast(0f)
                return androidx.compose.ui.geometry.Offset.Zero
            }
        }
    }
    val offset = androidx.compose.runtime.remember(slot) { { slot.source?.invoke() ?: y.floatValue } }
    androidx.compose.runtime.CompositionLocalProvider(com.allternit.core.design.LocalDockScrollSlot provides slot) {
        com.allternit.core.design.ProvideDockScroll(offset) {
            body(Modifier.nestedScroll(connection))
        }
    }
}

/** A room or a bot's computer. Opened from Office, Office's Pages / 3D switch sits above it. */
@Composable
private fun FromOffice(kind: String, id: String, host: BotsHost, nav: BotNavigator, content: @Composable () -> Unit) {
    fun isOffice(r: BotRoute) = r == BotRoute.Office || r == BotRoute.OfficeCompany
    val switch = host.officeSwitch
    if (switch == null || nav.path.none(::isOffice)) { content(); return }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        switch(kind, id) { while (nav.path.isNotEmpty() && !isOffice(nav.path.last())) nav.back() }
        Box(Modifier.weight(1f).fillMaxWidth()) { content() }
    }
}

/** iOS BotRouteDestination: each route's screen; a bot that is gone says so. */
@Composable
private fun BotRouteDestination(route: BotRoute, host: BotsHost, store: BotModeStore, nav: BotNavigator) {
    @Composable
    fun withBot(id: String, content: @Composable (BotRecord) -> Unit) {
        val bot = store.bot(id)
        LaunchedEffect(id) { if (bot == null && store.agents.isEmpty()) store.refreshAgents() }
        when {
            bot != null -> content(bot)
            store.agentsLoading -> BotScreen("", nav, testTag = "botsLoading") { LibrarySpinnerBox() }
            else -> BotScreen("", nav, testTag = "botsNotFound") {
                FriendlyState(FriendlyStyle.Empty, "Bot not found", "This bot was removed or isn't shared with you.") {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_question), null, tint = AllternitTheme.colors.accentPrimary, modifier = Modifier.size(28.dp))
                }
            }
        }
    }
    when (route) {
        is BotRoute.Chat -> withBot(route.botId) { BotChatSessionScreen(it, route.sessionId, host, store, nav, newThread = route.newThread) }
        is BotRoute.Page -> withBot(route.botId) { b -> BotScreen(b.displayName, nav, testTag = "botPageScreen", dock = true) { BotPageView(b, store, nav, backend = host.backend) } }
        is BotRoute.Threads ->
            if (route.botId == null) BotSessionsView(store, nav)
            else BotScreen("Threads", nav, subtitle = store.bot(route.botId)?.displayName, testTag = "botThreadsScreen", dock = true) {
                BotThreadsOverview(store, route.botId, showTitle = false) { nav.openThread(it) }
            }
        is BotRoute.Project -> BotProjectPage(route.project, host, store, nav)
        is BotRoute.ProjectThread -> BotProjectThreadPage(route.thread, store, nav)
        is BotRoute.Tasks -> withBot(route.botId) { b -> BotScreen("Tasks", nav, subtitle = b.displayName, testTag = "botTasksScreen", dock = true) { BotThreadTasks(store, b, null, showTitle = false) { nav.openThread(it) } } }
        is BotRoute.Channels -> withBot(route.botId) { b -> BotScreen("Channels", nav, subtitle = b.displayName, testTag = "botChannelsScreen", dock = true) { BotChannelsView(b) } }
        is BotRoute.Computer -> FromOffice("bot", route.botId, host, nav) { withBot(route.botId) { b -> BotComputerScreen(b, host, store, nav) } }
        is BotRoute.Stage -> withBot(route.botId) { BotLiveStageScreen(it, host, store, nav) }
        is BotRoute.Home -> withBot(route.botId) { BotHomeScreen(it, host, store, nav) }
        is BotRoute.Settings -> withBot(route.botId) { b -> BotScreen(b.displayName, nav, testTag = "agentDetailScreen", dock = true) { AgentDetailView(b, store, nav, host) } }
        is BotRoute.BotHome -> withBot(route.botId) { BotHomeTabsScreen(it, route.tab, host, store, nav) }
        is BotRoute.Group -> FromOffice("room", route.groupId, host, nav) { GroupRoomScreen(route.groupId, host, store, nav) }
        BotRoute.Groups -> GroupsListScreen(store, nav)
        is BotRoute.AgentRoom -> com.allternit.feature.bots.rooms.AgentRoomScreen(route.roomId, host, store, nav)
        // Office is the company pages, which draw their own header. The 3D office is one of them.
        BotRoute.Office -> host.officeCompany?.let { company ->
            Column(Modifier.fillMaxSize().statusBarsPadding().testTag("officeCompanyScreen")) {
                val kit = remember(host, store, nav) { BotsOfficeKit(host, store, nav) }
                company(store, nav::back, kit)
            }
        }
        BotRoute.OfficeCompany -> host.officeCompany?.let { company ->
            Column(Modifier.fillMaxSize().statusBarsPadding().testTag("officeCompanyScreen")) {
                val kit = remember(host, store, nav) { BotsOfficeKit(host, store, nav) }
                company(store, nav::back, kit)
            }
        }
        BotRoute.Hub -> AgentHubScreen(host, store, nav)
        BotRoute.Marketplace -> MarketplaceScreen(nav)
        is BotRoute.Listing -> MarketplaceListingScreen(route.id, store, nav)
        is BotRoute.FileEditor -> withBot(route.botId) { WorkspaceFileEditorScreen(it, route.file, host.backend, nav) }
        BotRoute.Activity -> AgentActivityListScreen(host.backend, nav)
        BotRoute.TeamReplay -> TeamReplayScreen(store, host.backend, nav)
        is BotRoute.ActivityDetail -> AgentActivityDetailScreen(route.thread, host.backend, nav)
        BotRoute.Decisions -> DecisionsScreen(host, store, nav)
    }
}

@Composable
internal fun LibrarySpinnerBox() = com.allternit.feature.artifacts.LibrarySpinner("Loading")

/**
 * Where each bot's face sits on the Bots home right now (window coordinates), written by the roster as it
 * lays out and removed when a face leaves the screen. The shell's team arrival lands on these spots; with
 * none registered the roster is not on screen and the arrival is skipped.
 */
object BotRosterPositions {
    val faces: SnapshotStateMap<String, androidx.compose.ui.geometry.Rect> = androidx.compose.runtime.mutableStateMapOf()
}

private fun parseHex(h: String): Color? = runCatching { Color(android.graphics.Color.parseColor(h)) }.getOrNull()

/** 77: the bot template's detail card (Desktop TemplateGallery detail): hero, what it does, tools, routines, example prompts, "Use template". */
@Composable
private fun BotTemplateDetailSheet(t: AgentTemplate, b: BundledBotTemplate?, onDismiss: () -> Unit, onUse: () -> Unit) {
    val c = AllternitTheme.colors
    LibrarySheet(title = t.name, testTag = "botTemplateDetail", onDismiss = onDismiss, leading = LibrarySheetAction("Close", onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 640.dp).verticalScroll(rememberScrollState()).padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Box(Modifier.size(72.dp).clip(RoundedCornerShape(22.dp)).background(b?.color?.let(::parseHex) ?: c.fillNeutral), contentAlignment = Alignment.Center) {
                    Text(t.name.take(1).uppercase(), color = if (b?.color != null) Color.White else c.textPrimary, fontSize = 30.sp, fontWeight = FontWeight.SemiBold)
                }
                Text(t.name, color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                if (t.description.isNotEmpty()) Text(t.description, color = c.textSecondary, fontSize = 14.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                t.category?.takeIf { it.isNotBlank() }?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 3.dp)) }
            }
            val detailSections = mutableListOf<Pair<String, List<String>>>()
            if (b != null) {
                if (b.routineLabels.isNotEmpty()) detailSections += "Routines" to b.routineLabels
                if (b.tools.isNotEmpty()) detailSections += "Tools" to b.tools.map { it.replace('_', ' ') }
                if (b.starterPrompts.isNotEmpty()) detailSections += "Try asking" to b.starterPrompts
            }
            detailSections.forEach { (head, lines) ->
                Text(head, color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 10.dp))
                lines.forEach { Text(it, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.padding(vertical = 2.dp)) }
            }
            Box(
                Modifier.padding(top = 16.dp).fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(14.dp)).background(c.textPrimary).testTag("botTemplateUse")
                    .clickable(role = Role.Button, onClickLabel = "Use template", onClick = onUse),
                contentAlignment = Alignment.Center,
            ) { Text("Use template", color = c.bgPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold) }
        }
    }
}
