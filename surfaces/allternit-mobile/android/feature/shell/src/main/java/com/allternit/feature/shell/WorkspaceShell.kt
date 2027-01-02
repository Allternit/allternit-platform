package com.allternit.feature.shell

import com.allternit.core.design.reportTapOff
import androidx.activity.compose.BackHandler
import com.allternit.feature.bots.startProjectRuntimeThread
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import com.allternit.feature.code.CodeActivity
import androidx.compose.foundation.gestures.AnchoredDraggableDefaults
import androidx.compose.foundation.gestures.AnchoredDraggableState
import androidx.compose.foundation.gestures.DraggableAnchors
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.anchoredDraggable
import androidx.compose.foundation.gestures.animateTo
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.material3.LocalTextStyle
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.auth.Account
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.IntroSeenStore
import com.allternit.core.design.LocalIntroSeenStore
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import androidx.compose.foundation.layout.size
import com.allternit.core.design.PolishHaptic
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatBackends
import com.allternit.feature.chat.ChatViewModel
import com.allternit.feature.chat.SessionContext
import com.allternit.feature.artifacts.ArtifactDetailsScreen
import com.allternit.feature.artifacts.ArtifactsLibraryScreen
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.projects.ProjectsListScreen
import com.allternit.feature.projects.ProjectsNav
import com.allternit.feature.shell.backdrop.BackdropScope
import com.allternit.feature.shell.backdrop.BackdropSurface
import com.allternit.feature.shell.backdrop.StageBackdrop
import com.allternit.feature.bots.botsDrawerRail
import com.allternit.feature.shell.backdrop.StageBackdrops
import com.allternit.feature.shell.backdrop.StageBackdropStore
import com.allternit.feature.shell.look.CustomizeSheet
import com.allternit.feature.shell.look.LookBaseScreen
import com.allternit.feature.shell.look.LookHost
import com.allternit.feature.shell.look.LookRuntime
import com.allternit.feature.shell.look.LookWallpaper
import com.allternit.feature.shell.look.PublishLookScreen
import kotlinx.coroutines.flow.first
import com.allternit.core.api.launchDeleteBound as launch

internal enum class DrawerValue { Closed, Open }

/** The contract's push spring (stiffness 380, damping 36): damping ratio = 36 / (2 * sqrt(380)). */
private val PushSpring = androidx.compose.animation.core.spring<Float>(dampingRatio = 0.9234f, stiffness = 380f)

/** The glass ☰ (panel A). The mode badge is gone (D1); the label still names the mode. */
@Composable
internal fun ShellMenuButton(mode: ShellMode, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    com.allternit.core.design.GlassCircleButton(
        onClick = onOpen,
        contentDescription = "Open menu. ${mode.label} mode",
        modifier = modifier.testTag("phoneMenuButton"),
    ) {
        androidx.compose.material3.Icon(
            androidx.compose.ui.res.painterResource(DesignR.drawable.ph_list),
            contentDescription = null,
            tint = AllternitTheme.colors.textPrimary,
            modifier = Modifier.size(22.dp),
        )
    }
}

/** What fills the page under the drawer. Chat, sections and settings are stubs until later steps. */
private sealed interface ShellPage {
    data object Home : ShellPage
    data class Chat(val session: AgentSession?, val draft: ComposerDraft) : ShellPage
    data class Section(val row: RailRow) : ShellPage
    data object Settings : ShellPage
    data object AllChats : ShellPage
    data object Search : ShellPage
    /** Wave D: a chat card's artifact (iOS ArtifactDetailsView sheet from ChatView). */
    data class Artifact(val record: com.allternit.feature.artifacts.ArtifactRecordInput, val back: ShellPage) : ShellPage
    /** Wave D: Projects opened on one project (search, a link). */
    data class Project(val projectId: String) : ShellPage
}

/**
 * The signed-in shell (iOS MainWorkspaceView, PWA PhoneShell): one page fills the screen, no
 * bottom bar. The drawer is min(80%, 360dp) wide (iOS sidebarWidth), springs in from the left (☰ tap or a pan from
 * the left edge), and the page pushes right with it at full size (no scale), keeping the phone corner radius, a thin edge and a light dim.
 * ☰ opens only the drawer; its mode orb opens the three-mode pill (Home · Code · ACI; Bots is a rail,
 * [ShellModeState.botsRail]). Only a hold on the composer (or ACI) mode orb opens the Shelves hub.
 *
 * [account] is null for the debug "Continue without signing in" path: no API calls then.
 * [openSettingsOnStart] opens Settings first (a first-run checklist fix).
 */
@Composable
internal fun WorkspaceShell(account: Account?, openSettingsOnStart: Boolean = false, launch: ShellLaunch = ShellLaunch()) {
    LookHost { WorkspaceShellContent(account, openSettingsOnStart, launch) }
}

@Composable
private fun WorkspaceShellContent(account: Account?, openSettingsOnStart: Boolean, launch: ShellLaunch) {
    val c = AllternitTheme.colors
    val look = LocalLookChrome.current
    val context = LocalContext.current
    val view = LocalView.current
    val density = LocalDensity.current
    // Tap anywhere outside a text field to hide the keyboard (iOS dismisses it the same way).
    val focusManager = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    val interpretPrefs = remember(account?.userId) { context.getSharedPreferences("interpret-${account?.userId ?: "signed-out"}", android.content.Context.MODE_PRIVATE) }
    var interpretOpen by remember(account?.userId) { mutableStateOf(interpretPrefs.getBoolean("returnToInterpret", false)) }
    val interpretState = remember(account?.userId) { com.allternit.feature.shell.interpret.InterpretState(context.applicationContext, account?.userId ?: "signed-out", scope) }
    DisposableEffect(interpretState) { onDispose { interpretState.close() } }
    LaunchedEffect(com.allternit.feature.shell.interpret.InterpretInbox.request) {
        if (com.allternit.feature.shell.interpret.InterpretInbox.request > 0) interpretOpen = true
    }
    LaunchedEffect(interpretOpen) { interpretPrefs.edit().putBoolean("returnToInterpret", interpretOpen).apply() }

    androidx.compose.runtime.LaunchedEffect(Unit) { com.allternit.feature.chat.ChatHooks.onNotificationsGranted = { com.allternit.feature.push.AllternitPush.registerIfAuthorized(context) } }

    // Shell IA 12-04: the shell state is { pickedMode, botsRail } (ShellModeState, iOS AppModeStore). `mode` is the
    // scope the drawer, pages and orbs follow: Bots while the Bots rail is open, else the picked mode.
    val shell = remember {
        ShellModeState(
            when {
                interpretOpen && launch.tab == null -> ShellState(ShellMode.Home)
                // What used to open Bots mode opens Home with the Bots rail (decision 2).
                launch.botsRail || launch.mode == ShellMode.Bots -> ShellState(ShellMode.Home, botsRail = true)
                launch.mode != null -> ShellState(launch.mode)
                account == null -> ShellState(ShellMode.Home)
                else -> ShellModePrefs.load(context)
            },
        ) { ShellModePrefs.save(context, it) }
    }
    val mode by remember { derivedStateOf { shell.mode } }
    // The home composer's voice button opens a new chat that starts voice mode once.
    var voiceOnOpen by remember { mutableStateOf(false) }
    /** A Settings page to open on top of the root ("subscriptions" = Connections); cleared when Settings closes. */
    var settingsStart by remember { mutableStateOf<String?>(null) }
    /** The last launch that named a Settings page: Settings starts over on that page, also when it is already open. */
    var settingsLaunch by remember { mutableStateOf(0L) }
    // A first-run checklist fix opens Settings once the workspace is up (iOS DeepLinkRouter);
    // a debug `open-tab` extra opens a section (iOS AppModeStore `-open-tab`).
    var page by remember {
        mutableStateOf(
            when {
                openSettingsOnStart || launch.tab == "settings" -> ShellPage.Settings
                launch.tab == "search" -> ShellPage.Search
                launch.tab == "chats" || launch.tab == "overview" -> ShellPage.AllChats
                launch.tab != null -> launchSection(launch.tab)?.let { ShellPage.Section(it) } ?: ShellPage.Home
                else -> ShellPage.Home
            },
        )
    }
    var interpretReturn by remember(account?.userId) { mutableStateOf<Pair<ShellMode, ShellPage>?>(null) }
    LaunchedEffect(com.allternit.feature.shell.interpret.InterpretInbox.request) {
        if (com.allternit.feature.shell.interpret.InterpretInbox.request > 0) {
            if (interpretReturn == null) interpretReturn = mode to page
            shell.pick(ShellMode.Home)
            page = ShellPage.Home
        }
    }
    LaunchedEffect(page) { if (page != ShellPage.Settings) settingsStart = null }
    val store = remember {
        ShellSessionsStore().also { it.seenPrefs = context.getSharedPreferences("allternit_shell", android.content.Context.MODE_PRIVATE) }
    }
    val models = remember { ModelStore(context) }
    // The one first-visit intro store for the signed-in app (every tab's intro reads it through
    // LocalIntroSeenStore). Null while signed out, so no intro shows then.
    val introStore = remember(account?.userId) {
        if (account == null) null else {
            val flags = com.allternit.core.api.MeFlagsClient(ShellApi.okHttp, com.allternit.core.api.ApiConfig().cloudBaseUrl)
            IntroSeenStore(context, fetch = { flags.read() }, push = { k, iso -> flags.write(k, iso) }, accountId = account.userId)
        }
    }
    // One chat for the shell (iOS keeps one ChatViewModel): a running reply survives a trip
    // to the home and back. It shares the shell's OkHttp client and API.
    val chatBackend = remember { ChatBackends.create(context, ShellApi.okHttp, ShellApi.api).also { com.allternit.feature.chat.ServerSkillsRepository.attach(it) } }
    var returnToChat by remember(account?.userId) { mutableStateOf<ShellPage?>(null) }
    val chatStates = androidx.compose.runtime.key(account?.userId) { androidx.compose.runtime.saveable.rememberSaveableStateHolder() }
    val runtime = com.allternit.feature.bots.runtimes.ChatRuntime
    var priorChatRuntime by remember(account?.userId) { mutableStateOf<String?>(null) }
    val mainChat = remember(account?.userId) { ChatViewModel(chatBackend, context.contentResolver).also { it.attachBrowserImages(context, account?.userId ?: "signed-out") } }
    // Keep the conversation alive while Code owns the phone screen.
    val paneChat = remember(account?.userId) { lazy { ChatViewModel(chatBackend, context.contentResolver) } }
    val chat = if (returnToChat == null) mainChat else paneChat.value
    val sideChat = remember(account?.userId, chat.currentSessionId) { lazy { ChatViewModel(chatBackend, context.contentResolver) } }
    var sideOpen by remember(sideChat) { mutableStateOf(false) }
    var deviceOpen by remember(sideChat) { mutableStateOf(false) }
    DisposableEffect(sideChat) { onDispose { if (sideChat.isInitialized()) sideChat.value.dispose() } }
    val homeUploads by chat.attachmentUploads.collectAsState()
    // An Allternit Cloud model the computer's catalog doesn't list goes straight to cloud-api (iOS routesDirect).
    chat.computerListsModel = { id -> models.models.any { it.id == id } }
    DisposableEffect(mainChat) { onDispose {
        mainChat.dispose()
        if (paneChat.isInitialized()) paneChat.value.dispose()
    } }
    com.allternit.feature.chat.BrowserImageHost(chat)
    var hubOpen by remember { mutableStateOf(false) }
    val drawer = remember { AnchoredDraggableState(if (launch.sidebar) DrawerValue.Open else DrawerValue.Closed) }
    // Wave C sheets: Inbox (drawer tray), Quick task and Continue CLI session (New pill hold).
    val inbox = remember { InboxStore(chatBackend) }
    val quickTasks = remember { QuickTaskRunner(chatBackend, context.contentResolver) }
    DisposableEffect(quickTasks) { onDispose { quickTasks.dispose() } }
    var inboxOpen by remember { mutableStateOf(launch.sheet == "inbox") }
    /** The kernel approval the Island strip opened (Shell IA D2-16j); cleared when the Inbox closes. */
    var inboxKernelFocus by remember { mutableStateOf<String?>(null) }
    var quickTaskOpen by remember { mutableStateOf(launch.sheet == "quick-task") }
    var cliPickerSurface by remember { mutableStateOf(if (launch.sheet == "continue-cli") (if (mode == ShellMode.Code) "code" else "chat") else null) }
    // A notification tap while the workspace is up (iOS DeepLinkRouter): open what it points at.
    // Agents wall P9: the chat's computer subagent line reads live status from the Computers module, and its Open
    // (AciNav.focusAgent) switches to ACI; the Computers pane scrolls to that agent's tile.
    remember { com.allternit.feature.chat.ComputerSubagents.source = com.allternit.feature.computer.ComputerAgentsHub }
    LaunchedEffect(com.allternit.feature.computer.AciNav.focusRunId) {
        if (com.allternit.feature.computer.AciNav.focusRunId != null && mode != ShellMode.Aci) {
            shell.pick(ShellMode.Aci)
            page = ShellPage.Home
        }
    }
    LaunchedEffect(launch.nonce) {
        if (launch.nonce == 0L) return@LaunchedEffect
        if (launch.botsRail || launch.mode == ShellMode.Bots) shell.openBotsRail(over = ShellMode.Home)
        else launch.mode?.let { shell.pick(it) }
        if (launch.tab == "settings") {
            if (launch.settingsPage != null) { settingsStart = launch.settingsPage; settingsLaunch = launch.nonce }
            page = ShellPage.Settings
        }
        if (launch.sheet == "inbox") inboxOpen = true
    }

    fun reload() {
        if (account != null) scope.launch { store.load() }
    }
    // A studio session's standing instructions ride on every turn (iOS ChatViewModel systemPrompt).
    chat.systemPromptFor = { sid -> com.allternit.feature.artifacts.ArtifactStudioPrompts.systemPrompt(context, sid) }
    // A new or deleted session shows in Recents right away.
    chat.onSessionsChanged = ::reload
    quickTasks.onSessionsChanged = ::reload
    chat.sessionContext = SessionContext(
        originSurface = when (mode) {
            ShellMode.Code -> "code"
            ShellMode.Aci -> "browser"
            else -> "chat"
        },
        // Harness & Bots 2.0: a chat started on another runtime carries it on the session create.
        botBrain = if (mode == ShellMode.Aci) null else com.allternit.feature.bots.runtimes.ChatRuntime.sessionBotBrain(),
    )

    fun openSession(session: AgentSession?) {
        if (session == null) chat.startNewSession() else chat.loadSession(session.id)
        page = ShellPage.Chat(session = session, draft = ComposerDraft())
    }
    // A Ready sequence glided home: refresh the Inbox, then pulse its badge once if something was skipped.
    LaunchedEffect(ReadySignals.refreshTick) {
        if (ReadySignals.refreshTick > 0 && account != null) {
            inbox.refresh()
            ReadySignals.refreshed()
        }
    }
    LaunchedEffect(account?.userId) {
        if (account != null) {
            store.load()
            // The drawer's Inbox count (iOS HistorySidebarView task: inbox.refresh()).
            inbox.refresh()
        }
    }
    // Shell IA D2-16j: the Island strip shows pending kernel approvals, so read them again while the app is in front
    // (on each return, then every KERNEL_POLL_MS). One cloud GET; the push still opens the Inbox right away.
    val lifecycleOwner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    var resumed by remember { mutableStateOf(lifecycleOwner.lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)) }
    DisposableEffect(lifecycleOwner) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            when (event) {
                androidx.lifecycle.Lifecycle.Event.ON_RESUME -> resumed = true
                androidx.lifecycle.Lifecycle.Event.ON_PAUSE -> resumed = false
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(account?.userId, resumed) {
        if (account == null || !resumed) return@LaunchedEffect
        while (true) {
            inbox.refreshKernel()
            kotlinx.coroutines.delay(KERNEL_POLL_MS)
        }
    }


    fun setDrawer(open: Boolean) {
        scope.launch { drawer.animateTo(if (open) DrawerValue.Open else DrawerValue.Closed, PushSpring) }
    }

    // One light haptic per open (any way of opening), the hub closes, and Recents refresh
    // each time the drawer is revealed (iOS onChange(isSidebarOpen)).
    LaunchedEffect(drawer.settledValue) {
        if (drawer.settledValue == DrawerValue.Open && drawer.targetValue == DrawerValue.Open) {
            PolishHaptic.perform(view, PolishHaptic.Kind.Light)
            hubOpen = false
            if (account != null) store.load()
        }
    }

    // A soft haptic when the drawer starts closing (the open haptic is above).
    var lastDrawerTarget by remember { mutableStateOf(drawer.targetValue) }
    LaunchedEffect(drawer.targetValue) {
        if (lastDrawerTarget == DrawerValue.Open && drawer.targetValue == DrawerValue.Closed) {
            PolishHaptic.perform(view, PolishHaptic.Kind.Soft)
        }
        lastDrawerTarget = drawer.targetValue
    }

    fun openPage(p: ShellPage) {
        page = p
        setDrawer(false)
    }

    /** A session from search, the overview, a quick task or a CLI pick-up: open it in its mode. */
    fun openInItsMode(session: AgentSession) {
        val owner = ShellMode.entries.firstOrNull { session.belongs(it) && it != ShellMode.Bots }
        if (owner != null && owner != mode && session.agentId == null) shell.pick(owner)
        openSession(session)
    }

    /** Opens a session by id once the list has it (a quick task, a picked-up CLI session). */
    fun openSessionId(id: String) {
        scope.launch {
            if (account != null) store.load()
            val s = store.sessions.firstOrNull { it.id == id } ?: AgentSession(id = id)
            openInItsMode(s)
            setDrawer(false)
        }
    }

    // Wave E: Bots mode (iOS BotsModeRootView), with the shell's chat backend, composer and backdrop.
    val botsStore = remember { com.allternit.feature.bots.BotModeStore(context).also { com.allternit.feature.bots.BotLive.store = it } }
    val nativeDeleteRevision by com.allternit.core.api.DeletionReceipts.revision.collectAsState()
    LaunchedEffect(nativeDeleteRevision, account?.userId) {
        if (account != null && nativeDeleteRevision > 0) { store.load(); botsStore.refreshAll() }
    }
    var botsLaunch by remember { mutableStateOf(com.allternit.feature.bots.BotsLaunch()) }
    // Wave I2: a widget, tile or shortcut link (allternit://bot/<id>/chat, allternit://routines) while the workspace is up.
    LaunchedEffect(launch.nonce) {
        if (launch.nonce == 0L) return@LaunchedEffect
        val bot = launch.botId
        if (launch.templateIds != null) {
            // A template link opens Home with the Bots rail (decision 2), on the templates.
            shell.openBotsRail(over = ShellMode.Home)
            botsLaunch = com.allternit.feature.bots.BotsLaunch(templateIds = launch.templateIds, resetRoot = true)
            page = ShellPage.Home
        } else if (launch.openMain) {
            // A link to a bot opens Home with the Bots rail (decision 2).
            shell.openBotsRail(over = ShellMode.Home)
            botsLaunch = com.allternit.feature.bots.BotsLaunch(openMain = true)
            page = ShellPage.Home
        } else if (bot != null) {
            shell.openBotsRail(over = ShellMode.Home)
            botsLaunch = com.allternit.feature.bots.BotsLaunch(openBotId = bot, openSessionId = launch.sessionId)
            page = ShellPage.Home
        } else if (launch.runId != null && launch.computerId != null) {
            shell.pick(ShellMode.Aci)
            com.allternit.feature.computer.AciNav.openRun(launch.computerId, launch.runId)
            page = ShellPage.Home
        } else if (launch.tab != null && launch.tab != "settings") {
            if (launch.computerId != null) com.allternit.feature.computer.AciNav.openComputer(launch.computerId)
            launchSection(launch.tab)?.let { page = ShellPage.Section(it) }
        }
    }
    /** Open a bot’s chat in the Bots rail, over the picked mode (closing the rail comes back to it, O6). */
    fun openBotChat(botId: String) {
        shell.openBotsRail()
        botsLaunch = com.allternit.feature.bots.BotsLaunch(openBotId = botId)
        page = ShellPage.Home
    }
    // Wave F4a: the live view of a linked phone (iOS ACIComputersPane fullScreenCover PhoneLiveView).
    var phoneLive by remember { mutableStateOf<com.allternit.feature.computer.CloudPhone?>(null) }
    // Catalog > MCP Apps > "Build and review apps": the full-screen manager over the Catalog.
    var mcpManager by remember { mutableStateOf(false) }

    // Wave F1: Code mode (iOS CodeModeView). The thread is this shell's chat screen on a code session;
    // the Code home, the tools and the terminal come from :feature:code.
    val codeStore = remember { com.allternit.feature.code.CodeStore(chatBackend) }
    var codeRoute by remember { mutableStateOf<com.allternit.feature.code.CodeRoute?>(null) }
    // The terminal's "/" > Set up row opens Apps & Extensions; Back from there returns to the route it came from.
    var codeReturnRoute by remember { mutableStateOf<com.allternit.feature.code.CodeRoute?>(null) }
    // A runtime card's `allternit://code/terminal/<id>` link: attach the Code terminal to that session and switch to Code.
    val openCodeTerminal: (String) -> Unit = { terminalId ->
        shell.pick(ShellMode.Code)
        page = ShellPage.Home
        codeStore.openTerminal(terminalId, "Terminal") { codeRoute = it }
    }
    // A first-party card's `allternit://connect/<pack>` link: the Connect kit sheet, opened on that pack's product so it signs in.
    // The ids are the registry's runtimes of the pack; the sheet matches them to its product list.
    var connectPackIds by remember { mutableStateOf<List<String>?>(null) }
    val openConnectForPack: (String) -> Unit = { pack ->
        connectPackIds = com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.filter { it.isVendorBot && it.gatewayPack == pack }.map { it.id }
    }
    // A pack the vendor catalog carries: a gateway runtime of the registry names it.
    val isKnownVendorPack: (String) -> Boolean = { pack ->
        com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.any { it.isVendorBot && it.gatewayPack == pack }
    }
    // C-H: the composer's usage meter opens the usage card as a sheet (it replaces the Code usage page entry).
    var codeUsageSheet by remember { mutableStateOf(false) }
    // A blocked Factory pane's push (data.openUrl): the terminal opens in Code; a Factory address opens
    // "On your computer" (the threads overview) with that row (iOS CodeModeView.openLiveTarget).
    LaunchedEffect(launch.nonce) {
        val target = com.allternit.feature.code.OnYourComputer.pushTarget(launch.liveUrl) ?: return@LaunchedEffect
        shell.pick(ShellMode.Code)
        page = ShellPage.Home
        when (target) {
            is com.allternit.feature.code.OnYourComputer.PushTarget.Terminal -> codeStore.openTerminal(target.id, "Terminal") { codeRoute = it }
            is com.allternit.feature.code.OnYourComputer.PushTarget.FactorySession -> {
                codeStore.sessions.pushTarget = target
                codeRoute = com.allternit.feature.code.CodeRoute.Overview
            }
        }
    }
    val codeTarget = if (mode == ShellMode.Code && page is ShellPage.Chat) (if (sideOpen) sideChat.value else chat) else null
    val codeId = codeTarget?.currentSessionId
    val savedHistory = codeId?.let { id -> store.of(ShellMode.Code).find { it.id == id }?.codeHistory(codeTarget?.messages.orEmpty().map { it.id }) }
    LaunchedEffect(codeTarget, codeId, savedHistory) {
        if (codeTarget != null) codeTarget.codeHistory = savedHistory.orEmpty()
    }
    DisposableEffect(codeTarget, codeId) {
        if (codeTarget != null && codeId != null) models.onBrainSelection = { before, after ->
            val rows = codeTarget.messages
            rows.lastOrNull()?.let { last ->
                val history = codeTarget.codeHistory
                codeTarget.codeHistory = history + (last.id to (history[last.id].orEmpty() + "Brain changed from $before to $after"))
                scope.launch {
                    val error = CodeActivity.brain(codeId, before, after, last.id, rows.size)
                    if (error != null) codeTarget.transientError = error else reload()
                }
            }
        }
        onDispose { models.onBrainSelection = null }
    }
    val codeHost = com.allternit.feature.code.CodeHost(
        backend = chatBackend,
        sessions = {
            store.of(ShellMode.Code).map { sn ->
                com.allternit.feature.code.CodeSessionRow(
                    id = sn.id,
                    title = sn.title,
                    snoozed = sn.snoozed,
                    settleRule = sn.settleRule,
                    completed = sn.completed,
                    updatedMillis = sn.timestampMillis,
                    model = sn.agentName,
                    messages = (sn.messageCount ?: 0L).toInt(),
                    status = when {
                        sn.archived -> com.allternit.feature.code.CodeSessionStatus.Archived
                        sn.needsInput -> com.allternit.feature.code.CodeSessionStatus.NeedsInput
                        chat.isStreaming && chat.currentSessionId == sn.id -> com.allternit.feature.code.CodeSessionStatus.Working
                        sn.readyForReview -> com.allternit.feature.code.CodeSessionStatus.ReadyForReview
                        sn.completed -> com.allternit.feature.code.CodeSessionStatus.Done
                        else -> com.allternit.feature.code.CodeSessionStatus.Idle
                    },
                )
            } + store.archivedOf(ShellMode.Code).map { sn ->
                com.allternit.feature.code.CodeSessionRow(sn.id, sn.title, sn.timestampMillis, com.allternit.feature.code.CodeSessionStatus.Archived, sn.agentName, (sn.messageCount ?: 0L).toInt())
            }
        },
        reloadSessions = { if (account != null) store.load() },
        openSession = { id -> codeRoute = null; openSessionId(id) },
        currentSessionId = { chat.currentSessionId },
        openConnections = {
            codeReturnRoute = codeRoute
            codeRoute = null
            page = ShellPage.Section(RailRow("connectors", "Apps & Extensions", DesignR.drawable.ph_plugs_connected))
        },
        runtimes = { com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes },
        installedRuntimes = { com.allternit.feature.bots.runtimes.RuntimeRegistry.installed.value },
        loadRuntimes = { com.allternit.feature.bots.runtimes.RuntimeRegistry.load(context) },
    )

    /**
     * Mode changes (the orb, the mode hub and the hub's sections) return to that mode's home, even for the current mode
     * (SPEC batch 2 section 3): the open session closes, a pushed page (a rail page, Code's sessions or terminal, a bot's
     * screen, an ACI page) is cleared, and the mode's home shows. Picking a mode leaves the Bots rail; a legacy
     * Bots pick (the composer's @bot gate) opens the Bots rail over the picked mode.
     */
    var linkedThread by remember(account?.userId) { mutableStateOf<Pair<String?, String>?>(null) }
    val openChatCode: (() -> Unit)? = if (mode == ShellMode.Home) ({
        priorChatRuntime = runtime.runtimeId
        returnToChat = page
        shell.pick(ShellMode.Code)
        page = ShellPage.Home
        codeRoute = null
    }) else null
    fun restoreChatRuntime() {
        priorChatRuntime?.let { runtime.runtimeId = it }
        priorChatRuntime = null
    }
    LaunchedEffect(returnToChat, chat.currentSessionId) {
        val saved = returnToChat ?: return@LaunchedEffect
        val owner = if (saved is ShellPage.Chat) mainChat.currentSessionId else null
        chat.currentSessionId?.let { linkedThread = owner to it }
    }
    fun backToChat() {
        val saved = returnToChat ?: return
        codeRoute = null
        restoreChatRuntime()
        page = saved
        shell.pick(ShellMode.Home)
        returnToChat = null
    }

    val linkedCode: Pair<String, () -> Unit>? = linkedThread?.let { (owner, id) ->
        if (openChatCode == null || owner != (if (page is ShellPage.Chat) mainChat.currentSessionId else null)) return@let null
        val title = store.of(ShellMode.Code).firstOrNull { it.id == id }?.title ?: return@let null
        title to {
            openChatCode()
            if (paneChat.value.currentSessionId != id) paneChat.value.loadSession(id)
            page = ShellPage.Chat(session = store.of(ShellMode.Code).firstOrNull { it.id == id }, draft = ComposerDraft())
        }
    }
    fun pickMode(m: ShellMode) {
        if (returnToChat != null) restoreChatRuntime()
        returnToChat = null
        shell.pick(m)
        if (page is ShellPage.Chat) chat.startNewSession()
        codeRoute = null
        if (m == ShellMode.Bots) botsLaunch = com.allternit.feature.bots.BotsLaunch(resetRoot = true)
        if (m == ShellMode.Aci) com.allternit.feature.computer.AciNav.goHome()
        page = ShellPage.Home
    }

    /** The A://BOTS row (A2/A3 wire it): open the Bots rail and its home over the picked mode; the orb lights no mode. */
    fun openBotsRail() = pickMode(ShellMode.Bots)

    /** Close the Bots rail and go back to the mode it was opened from (O6), on that mode's home. */
    fun closeBotsRail() {
        if (shell.botsRail) pickMode(shell.pickedMode)
    }

    /**
     * Opens an ACI view from ACI home or the drawer's ACI list (Shell IA 12-04 A5). Browser, Computers, Files,
     * ACI Extensions and Teach open inside ACI (ACI mode, its own page, Back returns to ACI home); the rest open their
     * existing page (RailViews.row), on top of ACI.
     */
    fun openAciView(id: String) {
        val aciTab = when (id) {
            "browser" -> com.allternit.feature.computer.AciTab.Agent
            "computers", "files" -> com.allternit.feature.computer.AciTab.Computers
            "extensions" -> com.allternit.feature.computer.AciTab.Extensions
            else -> null
        }
        if (aciTab != null || id == "teach") {
            if (mode != ShellMode.Aci) pickMode(ShellMode.Aci)
            page = ShellPage.Home
            if (aciTab != null) com.allternit.feature.computer.AciNav.open(aciTab) else com.allternit.feature.computer.AciNav.openTeach()
        } else {
            RailViews.row(id, mode)?.let { page = ShellPage.Section(it) }
        }
    }
    // Wave D: what the Projects and Artifacts screens need from the shell.
    val shellMenuButton: @Composable () -> Unit = {
        ShellMenuButton(mode = mode, onOpen = { setDrawer(true) })
    }
    fun openHubSection(m: ShellMode, section: HubSection) {
        pickMode(m)
        hubOpen = false
        setDrawer(false)
        when (val target = section.target) {
            HubTarget.AllChats -> page = ShellPage.AllChats
            // ACI's sections open inside ACI, like ACI home's cards, so Back lands on ACI home (A5).
            is HubTarget.Rail -> if (m == ShellMode.Aci) {
                openAciView(section.id)
            } else page = ShellPage.Section(RailRow(target.id, section.label, section.icon))
        }
    }
    fun newItem() {
        chat.startNewSession()
        if (mode == ShellMode.Bots) botsLaunch = com.allternit.feature.bots.BotsLaunch(resetRoot = true)
        if (mode == ShellMode.Aci) com.allternit.feature.computer.AciNav.open(com.allternit.feature.computer.AciTab.Agent)
        openPage(ShellPage.Home)
    }
    LaunchedEffect(hubOpen, account?.userId) {
        if (hubOpen && account != null) {
            store.load()
            runCatching { botsStore.refreshAll() }
        }
    }
    // Views that draw a composer host the orb in its row; every other view gets the shell's orb on the same line.
    val chatBotGate = remember {
        ComposerBotGate { botId -> if (botId != null) openBotChat(botId) else pickMode(ShellMode.Bots) }
    }
    // New orb › Incognito: a private thread with the main bot, opened in Bots (web startIncognitoThread).
    val incognitoBot = botsStore.agents.firstOrNull { it.isMainBot }
    val incognito: (() -> Unit)? = incognitoBot?.let { bot ->
        {
            scope.launch {
                when (val r = com.allternit.feature.bots.BotsApi.createIncognitoThread(bot.id)) {
                    is com.allternit.feature.bots.BotsResult.Ok -> {
                        shell.openBotsRail()
                        botsLaunch = com.allternit.feature.bots.BotsLaunch(openBotId = bot.id, openSessionId = r.value)
                        page = ShellPage.Home
                    }
                    is com.allternit.feature.bots.BotsResult.Failed ->
                        android.widget.Toast.makeText(context, "Couldn't start an incognito chat. ${r.message}".trim(), android.widget.Toast.LENGTH_LONG).show()
                }
            }
        }
    }
    var composerOrbHosts by remember { mutableIntStateOf(0) }
    val composerChrome: @Composable (Boolean, Boolean, (() -> Unit)?) -> Unit = { toolsOpen, sessionOpen, newAction ->
        DisposableEffect(Unit) {
            composerOrbHosts++
            onDispose { composerOrbHosts-- }
        }
        if (!hubOpen) {
            ComposerOrbs(mode, sessionOpen && !toolsOpen, botsStore.waitingCount,
                onPickMode = ::pickMode,
                onOpenHub = { focusManager.clearFocus(); hubOpen = true },
                onNew = newAction ?: ::newItem,
                onQuickTask = { focusManager.clearFocus(); quickTaskOpen = true },
                focusedBot = if (mode == ShellMode.Bots) botsStore.focusedBot else null,
                onIncognito = incognito)
        }
    }
    // Wave F3: ACI mode's host (iOS ACITabView): the relay for runs and workflows, ☰, sign-in.
    val aciHost = com.allternit.feature.computer.AciHost(
        signedIn = account != null,
        backend = chatBackend,
        menuButton = shellMenuButton,
        composerControls = { sessionOpen, onNew ->
            androidx.compose.foundation.layout.Box(Modifier.padding(horizontal = 16.dp)) { composerChrome(false, sessionOpen, onNew) }
        },
        openSignIn = { page = ShellPage.Settings },
        restorePoints = { done -> com.allternit.feature.settings.CloudBackupsPage(done) },
    )
    val projectsNav = remember {
        ProjectsNav(
            openSession = { id, sessionMode ->
                if (sessionMode == "code" && mode != ShellMode.Code) shell.pick(ShellMode.Code)
                openSessionId(id)
            },
            backdrop = { scopeId -> ProjectBackdrop(scopeId) },
            // The no-computer card's Connect opens Computers, the same place ChatRuntime.onPair and Meetings go.
            onConnect = { page = ShellPage.Section(RailRow("computers", "Computers", DesignR.drawable.ph_desktop)) },
            openConnections = { settingsStart = "subscriptions"; page = ShellPage.Settings },
            openRoutines = { page = ShellPage.Section(RailRow("automation-tasks", "Automation Tasks", DesignR.drawable.ph_clock)) },
            runtimes = {
                val installed = com.allternit.feature.bots.runtimes.RuntimeRegistry.installed.value
                com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.filter { it.id in installed }.map { com.allternit.feature.projects.ProjectRuntimeOption(it.id, it.name) }
            },
            onSendToRuntime = { projectId, runtimeId, text ->
                val name = com.allternit.feature.bots.runtimes.RuntimeRegistry.runtimes.firstOrNull { it.id == runtimeId }?.name
                scope.launch {
                    val opened = botsStore.startProjectRuntimeThread(projectId, runtimeId, name, text)
                    if (opened != null) {
                        shell.openBotsRail(over = ShellMode.Home)
                        botsLaunch = com.allternit.feature.bots.BotsLaunch(openBotId = opened.first, openSessionId = opened.second)
                        page = ShellPage.Home
                    } else {
                        android.widget.Toast.makeText(context, "Couldn't start a thread for ${name ?: "the runtime"}. Try again.", android.widget.Toast.LENGTH_SHORT).show()
                    }
                }
            },
            openBotProject = { id ->
                shell.openBotsRail()
                botsLaunch = com.allternit.feature.bots.BotsLaunch(projectId = id)
                page = ShellPage.Home
            },
            runtimeGet = { path ->
                when (val r = chatBackend.runtimeJson("GET", path)) {
                    is com.allternit.feature.chat.RuntimeCall.Ok -> Result.success(r.body)
                    com.allternit.feature.chat.RuntimeCall.NoComputer -> Result.failure(IllegalStateException("No computer is connected."))
                    is com.allternit.feature.chat.RuntimeCall.Http -> Result.failure(IllegalStateException(r.message ?: "HTTP ${r.status}"))
                    is com.allternit.feature.chat.RuntimeCall.Failed -> Result.failure(IllegalStateException(r.message))
                }
            },
        )
    }
    androidx.compose.runtime.DisposableEffect(chatBackend, account?.userId) {
        val transport: suspend (String, String, kotlinx.serialization.json.JsonElement?) -> com.allternit.core.api.ApiResult<kotlinx.serialization.json.JsonElement> = { method, path, body ->
            when (val r = chatBackend.runtimeJson(method, path, body?.toString())) {
                is com.allternit.feature.chat.RuntimeCall.Ok -> com.allternit.core.api.ApiResult.Ok(r.body)
                com.allternit.feature.chat.RuntimeCall.NoComputer -> com.allternit.core.api.ApiResult.HttpError(503, "no_runtime", "Connect and select a computer.")
                is com.allternit.feature.chat.RuntimeCall.Http -> com.allternit.core.api.ApiResult.HttpError(r.status, r.code, r.message)
                is com.allternit.feature.chat.RuntimeCall.Failed -> com.allternit.core.api.ApiResult.HttpError(503, "runtime_unavailable", r.message)
            }
        }
        val targeted: suspend (String, String, kotlinx.serialization.json.JsonElement?, String) -> com.allternit.core.api.ApiResult<kotlinx.serialization.json.JsonElement> = { method, path, body, runtimeId ->
            if (account == null) com.allternit.core.api.ApiResult.HttpError(401, "signed_out", "Sign in to continue.")
            else when (val r = chatBackend.runtimeJson(method, path, body?.toString(), runtimeId)) {
                is com.allternit.feature.chat.RuntimeCall.Ok -> com.allternit.core.api.ApiResult.Ok(r.body)
                com.allternit.feature.chat.RuntimeCall.NoComputer -> com.allternit.core.api.ApiResult.HttpError(503, "no_runtime", "Connect the owner computer.")
                is com.allternit.feature.chat.RuntimeCall.Http -> com.allternit.core.api.ApiResult.HttpError(r.status, r.code, r.message)
                is com.allternit.feature.chat.RuntimeCall.Failed -> com.allternit.core.api.ApiResult.HttpError(503, "runtime_unavailable", r.message)
            }
        }
        com.allternit.feature.artifacts.WorkspaceRuntime.call = if (account == null) { _, _, _ -> com.allternit.core.api.ApiResult.HttpError(401, "signed_out", "Sign in to continue.") } else transport
        com.allternit.feature.artifacts.WorkspaceRuntime.targetedCall = targeted
        com.allternit.core.api.DeferredDeleteContext.accountLookup = { (com.allternit.core.auth.AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account?.userId }
        com.allternit.core.api.DeferredDeleteContext.runtimeLookup = { com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId ?: chatBackend.relay.activeRuntimeId }
        com.allternit.feature.artifacts.WorkspaceRuntime.resolveRuntime = {
            if (account == null) com.allternit.core.api.ApiResult.HttpError(401, "signed_out", "Sign in to continue.")
            else when (val pick = chatBackend.relay.resolve()) {
                is com.allternit.feature.chat.RelayPick.Computer -> com.allternit.core.api.ApiResult.Ok(pick.runtimeId)
                else -> com.allternit.core.api.ApiResult.HttpError(503, "no_runtime", "Connect and select a computer.")
            }
        }
        onDispose {
            if (com.allternit.feature.artifacts.WorkspaceRuntime.targetedCall === targeted) com.allternit.feature.artifacts.WorkspaceRuntime.targetedCall = null
            com.allternit.feature.artifacts.WorkspaceRuntime.call = null
            com.allternit.feature.artifacts.WorkspaceRuntime.resolveRuntime = null
            com.allternit.core.api.DeferredDeleteContext.accountLookup = null
            com.allternit.core.api.DeferredDeleteContext.runtimeLookup = null
            com.allternit.core.api.DeletionReceipts.clear()
        }
    }
    androidx.compose.runtime.SideEffect {
        com.allternit.feature.artifacts.WorkspaceRuntime.accountKey = account?.userId
        com.allternit.feature.artifacts.WorkspaceRuntime.selection = com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId
        com.allternit.core.api.DeferredDeleteContext.current = com.allternit.core.api.DeleteOwner(account?.userId, com.allternit.feature.bots.runtimes.ChatRuntime.runtimeId ?: chatBackend.relay.activeRuntimeId, com.allternit.core.api.DeletionReceipts.epoch())
    }
    // Artifacts redesign 6.2: the composer's artifact mode + Send starts that kind's artifact session
    // (start, then send the text as its first message), and the library opens straight into it.
    var libraryStudio by remember { mutableStateOf<com.allternit.feature.artifacts.StudioSession?>(null) }
    var libraryOpenId by remember { mutableStateOf<String?>(null) }
    var libraryNonce by remember { mutableIntStateOf(0) }
    val libraryRow = RailRow("artifacts-library", "Artifacts", DesignR.drawable.ph_file_text)
    val startArtifact: (DeckMode, ComposerDraft, Map<String, Boolean>) -> Unit = { mode, draft, itCan ->
        val kind = com.allternit.feature.artifacts.StudioKind.forMode(mode.id)
        scope.launch {
            val launched = kind?.let { com.allternit.feature.artifacts.ArtifactStudioLauncher.launch(context, it, itCan, sessionKind = mode.id.takeIf { m -> m == "app" }) }
            val session = launched?.getOrNull()
            if (session == null) {
                android.widget.Toast.makeText(context, "Couldn't start a ${mode.label.lowercase()} session. ${launched?.exceptionOrNull()?.message.orEmpty()}".trim(), android.widget.Toast.LENGTH_LONG).show()
            } else {
                chat.loadSession(session.sessionId)
                androidx.compose.runtime.snapshotFlow { chat.isLoadingHistory }.first { !it }
                chat.send(draft.toChatRequest())
                libraryOpenId = null
                libraryStudio = session
                libraryNonce++
                page = ShellPage.Section(libraryRow)
            }
        }
    }
    // PDF: the same file picker as the Artifacts page (OpenDocument, application/pdf), then the upload opens in the library.
    val pickPdf = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch {
            com.allternit.feature.artifacts.uploadPdfToLibrary(context, uri)
                .onSuccess { id -> libraryStudio = null; libraryOpenId = id; libraryNonce++; page = ShellPage.Section(libraryRow) }
                .onFailure { android.widget.Toast.makeText(context, it.message ?: "Couldn't upload that PDF.", android.widget.Toast.LENGTH_LONG).show() }
        }
    }
    val onPickPdf: () -> Unit = { pickPdf.launch(arrayOf("application/pdf")) }
    // Catalog > MCP Apps > Make an MCP app: a new chat that sends the prompt, the same path as the home composer's send.
    val startChatWithPrompt: (String) -> Unit = { prompt ->
        val draft = ComposerDraft(text = prompt)
        chat.startNewSession()
        chat.send(draft.toChatRequest())
        page = ShellPage.Chat(session = null, draft = draft)
    }
    // The Catalog's host (the drawer's Catalog row, the mini-apps route): MCP Apps' "Build and review apps" opens the manager.
    fun catalogHost() = com.allternit.feature.settings.SettingsHost(
        account = account,
        backend = chatBackend,
        versionName = "",
        onClose = { page = ShellPage.Settings },
        connections = { _ -> },
        openPhoneControl = { page = ShellPage.Section(RailRow("phone-control", "Phone control", DesignR.drawable.ph_cpu)) },
        openModels = { page = ShellPage.Section(RailRow("models", "Models", DesignR.drawable.ph_cpu)) },
        startChat = startChatWithPrompt,
        openAppManager = { mcpManager = true },
    )
    // The deck Artifacts menu's Open: that artifact in the library.
    val openArtifactId: (String) -> Unit = { id -> libraryStudio = null; libraryOpenId = id; libraryNonce++; page = ShellPage.Section(libraryRow) }
    LaunchedEffect(launch.nonce, account?.userId) {
        if (account != null) launch.accountApp?.let(openArtifactId)
    }
    // The studio's Chat pane: the shell's one chat, on the studio's session (iOS ArtifactStudioView).
    val studioChat: @Composable (String) -> Unit = { sid ->
        LaunchedEffect(sid) {
            chat.loadSession(sid)
            // Make an app: the idea saved on the session (`artifactSession.brief`) goes out once as the first message, then is cleared.
            val got = (com.allternit.feature.artifacts.LibraryNet.get("agent-sessions/${com.allternit.feature.artifacts.LibraryNet.escape(sid)}") as? com.allternit.core.api.ApiResult.Ok)?.value as? kotlinx.serialization.json.JsonObject
            val sess = got?.get("session") as? kotlinx.serialization.json.JsonObject ?: got
            val art = (sess?.get("metadata") as? kotlinx.serialization.json.JsonObject)?.get("artifactSession") as? kotlinx.serialization.json.JsonObject
            val brief = (art?.get("brief") as? kotlinx.serialization.json.JsonPrimitive)?.takeIf { it !is kotlinx.serialization.json.JsonNull }?.content?.trim().orEmpty()
            if (brief.isNotEmpty()) {
                androidx.compose.runtime.snapshotFlow { chat.isLoadingHistory }.first { !it }
                chat.send(com.allternit.feature.chat.ChatSendRequest(text = brief, agentModeId = "app"))
                com.allternit.feature.artifacts.LibraryNet.send("PATCH", "agent-sessions/${com.allternit.feature.artifacts.LibraryNet.escape(sid)}", kotlinx.serialization.json.buildJsonObject {
                    put("metadata", kotlinx.serialization.json.buildJsonObject {
                        put("artifactSession", kotlinx.serialization.json.buildJsonObject {
                            put("kind", kotlinx.serialization.json.JsonPrimitive("app"))
                            art?.get("title")?.let { put("title", it) }
                        })
                    })
                })
            }
        }
        ChatPage(
            chat = chat,
            backend = chatBackend,
            store = store,
            models = models,
            menuButton = {},
            onNewChat = { chat.startNewSession(); page = ShellPage.Home },
            onDeleted = { page = ShellPage.Home },
            onOpenSection = { row -> page = ShellPage.Section(row) },
            onOpenSettings = { page = ShellPage.Settings },
            onOpenConnections = { settingsStart = "subscriptions"; page = ShellPage.Settings },
        )
    }

    val aciPreviews: Map<String, @Composable () -> Unit> = mapOf(
        "projects" to @Composable { ProjectsListScreen(signedIn = account != null, leading = shellMenuButton, nav = projectsNav) },
        "artifacts" to @Composable {
            ArtifactsLibraryScreen(
                signedIn = account != null, leading = shellMenuButton, studioChat = {}, onOpenChat = {}, onConnectors = {}, onSignIn = {},
            )
        },
        "automation" to @Composable {
            com.allternit.feature.automation.AutomationRoot(
                com.allternit.feature.automation.AutomationHost(
                    signedIn = account != null, backend = chatBackend, menuButton = shellMenuButton, openSignIn = {}, introStore = introStore,
                ),
            )
        },
        "catalog" to @Composable { com.allternit.feature.settings.CustomizeRoot(catalogHost(), onBack = {}) },
        "freeweights" to @Composable {
            com.allternit.feature.models.ModelsRoot(
                com.allternit.feature.models.ModelsHost(signedIn = account != null, backend = chatBackend, menuButton = shellMenuButton, onRun = {}),
            )
        },
        "meetings" to @Composable {
            com.allternit.feature.meetings.MeetingsScreen(
                com.allternit.feature.meetings.MeetingsHost(signedIn = account != null, onClose = {}, openComputers = {}, openMeetingsSettings = {}),
            )
        },
        // Browser is drawn as a browser window; Computers and Extensions live in feature:computer; Teach, Files and
        // Phones have no screen that is safe to draw twice (text cards).
    )
    // ACI home (A5): the live previews' screens (the same composables the Section pages draw, with no navigation
    // state: no initial ids, no-op callbacks), the inbox, the next scheduled runs and the mode orb.
    val aciHomeHost = com.allternit.feature.computer.AciHomeHost(
        openView = ::openAciView,
        previewOf = { id -> aciPreviews[id] },
        needsYou = {
            val waiting = inbox.readyItems + inbox.plainItems
            com.allternit.feature.computer.AciNeedsYou(
                loaded = inbox.hasLoaded || account == null,
                available = account != null && inbox.isAvailable,
                count = inbox.badgeCount,
                top = waiting.firstOrNull()?.let { item -> listOf(item.botName, item.summary).filter { it.isNotBlank() }.joinToString(": ") },
            )
        },
        openInbox = { inboxOpen = true },
        nextTask = { aciNextTask(chatBackend) },
        modeOrb = { onMenuOpenChange ->
            // Counts as a composer orb host, so the shell does not draw its own orb line over ACI home.
            DisposableEffect(Unit) {
                composerOrbHosts++
                onDispose { composerOrbHosts-- }
            }
            var orbOpen by remember(mode) { mutableStateOf(false) }
            androidx.activity.compose.BackHandler(enabled = orbOpen) { orbOpen = false }
            // ACI home hides its dock while this menu is open.
            LaunchedEffect(orbOpen) { onMenuOpenChange(orbOpen) }
            DisposableEffect(Unit) { onDispose { onMenuOpenChange(false) } }
            if (!hubOpen) {
                ModeOrb(
                    mode, orbOpen, { orbOpen = it },
                    onPick = { orbOpen = false; pickMode(it) },
                    onOpenHub = { orbOpen = false; focusManager.clearFocus(); hubOpen = true },
                    botsWaiting = botsStore.waitingCount,
                )
            } else androidx.compose.foundation.layout.Spacer(Modifier.size(ModeHubSpec.ORB_DP.dp))
        },
        keyLineOf = { id -> aciKeyLine(id, signedIn = account != null, context = context) },
        usageWeek = {
            when (val r = com.allternit.feature.settings.fetchUsageWeek()) {
                is com.allternit.feature.settings.UsageWeekResult.Ready -> com.allternit.feature.computer.AciUsage.Ready(r.week.requests, r.week.costUsd)
                com.allternit.feature.settings.UsageWeekResult.SignedOut -> com.allternit.feature.computer.AciUsage.SignedOut
                com.allternit.feature.settings.UsageWeekResult.Unavailable -> com.allternit.feature.computer.AciUsage.Unavailable("Usage isn’t available right now.")
            }
        },
        usageSheet = { onDismiss -> com.allternit.feature.settings.UsageHybridSheet(onDismiss = onDismiss) },
    )

    remember { com.allternit.feature.office.OfficeFeature.install() }
    // Harness & Bots 2.0: the plain chat's Runtime chip and Connections > Runtimes start chats here.
    val previousRuntime = runtime.runtimeId
    runtime.onStart = { entry ->
        if (entry.category == "coding" && openChatCode != null && (page is ShellPage.Chat || page == ShellPage.Home)) {
            openChatCode()
            priorChatRuntime = previousRuntime
        } else openSession(null)
    }
    com.allternit.feature.bots.runtimes.ChatRuntime.onOpenCard = { r -> chat.openRuntimeCard(r.id, r.name) }
    com.allternit.feature.bots.runtimes.ChatRuntime.onPair = { page = ShellPage.Section(RailRow("computers", "Computers", DesignR.drawable.ph_desktop)) }
    com.allternit.feature.bots.runtimes.ChatRuntime.check = { r -> runtimeCheck(chatBackend, r) }
    com.allternit.feature.office.OfficeFeature.selectedModel = { models.selectedId to models.selected?.let { models.level(it) } }
    com.allternit.feature.office.OfficeFeature.openChat = { id -> openSessionId(id) }
    val botsHost = com.allternit.feature.bots.BotsHost(
        signedIn = account != null,
        backend = chatBackend,
        menuButton = shellMenuButton,
        composer = { spec ->
            Composer(
                models = models,
                // The Bots home shows one small chip above the composer instead (BotsHost.noComputer); a bot chat keeps the card.
                noComputer = store.noComputer && spec.agent != null,
                phoneArmed = false,
                onClearPhone = {},
                onSend = { draft -> spec.onSend(draft.toChatRequest()) },
                onOpenSection = { row -> page = ShellPage.Section(row) },
                isStreaming = spec.isStreaming,
                sendDisabled = spec.sendDisabled,
                onStop = spec.onStop,
                prefill = spec.prefill,
                onPrefillConsumed = spec.onPrefillConsumed,
                restoreAttachments = spec.restoreAttachments?.map { ComposerAttachment(it.name, it.uri, it.kind, it.bytes, it.mediaType, id = it.id) },
                onAttachmentsRestored = spec.onAttachmentsRestored,
                pickerRequest = spec.pickerRequest,
                placeholderOverride = spec.placeholder,
                deck = ComposerDeck.Compact,
                topDeck = spec.topDeck,
                onTemplates = spec.onTemplates,
                onTyping = spec.onTyping,
                hostRuntimeTarget = spec.runtimeTarget,
                onHostRuntimeTarget = spec.onRuntimeTarget,
                onCreateBot = spec.onCreateBot,
                onVoiceMode = spec.onVoiceMode,
                // iOS bot composers pass playGamesAnytime: true.
                playGamesAnytime = true,
                sessionOpen = spec.sessionOpen,
                onNewItem = spec.onNewThread,
                dictationBot = spec.bot?.let { b -> b.id to b.accentHex?.takeIf { it.trim().lowercase() !in com.allternit.feature.bots.BotAccentPalette.neutralAccents } },
                agentChips = spec.agent?.let { agent ->
                    @Composable { iconOnly: Boolean -> BotAgentChips(models, agent, iconOnly = iconOnly, onOpenConnections = { page = ShellPage.Section(RailRow("models", "Models", DesignR.drawable.ph_brain)) }) }
                },
            )
        },
        currentModel = { models.selectedId to models.selected?.let { models.level(it) } },
        noComputer = { store.noComputer },
        openTerminal = { id -> openCodeTerminal(id) },
        backdrop = { bot -> com.allternit.feature.shell.backdrop.BotLookBackdrop(bot) },
        lookColorHex = { bot ->
            // The look's background colour as drawn (Look sheet draft, synced look, device fallback), for readable chat text.
            // The Look sets the theme and keeps its glass readable itself.
            val ctx = LocalContext.current
            val stores = remember(ctx) { StageBackdropStore.get(ctx) }
            if (LocalLookChrome.current.active) null else com.allternit.feature.shell.backdrop.BotLookStore.resolve(ctx, stores, bot).color
        },
        openConnections = { page = ShellPage.Section(RailRow("connectors", "Apps & Extensions", DesignR.drawable.ph_plugs_connected)) },
        openSession = { id -> openSessionId(id) },
        replayIntro = { ModeIntroGate.replay(ShellMode.Bots) },
        openSignIn = { page = ShellPage.Settings },
        openArtifact = { a -> page = ShellPage.Artifact(com.allternit.feature.artifacts.ArtifactRecordInput(a.id, a.kind, a.title, a.url, a.content), back = page) },
        openProjectInLibrary = { id -> page = ShellPage.Project(id) },
        openInbox = { inboxOpen = true },
        officeFloor = com.allternit.feature.office.OfficeFeature.floor,
        officeCompany = com.allternit.feature.office.OfficeFeature.company,
        officeSwitch = com.allternit.feature.office.OfficeFeature.switch,
        mainBotPicker = { onDismiss, onDone -> com.allternit.feature.shell.firstrun.MainBotPickerSheet(onDismiss, onDone) },
        accountSignIn = { provider, vendor, accountId, onDone, onDismiss -> com.allternit.feature.shell.firstrun.AddCliAccountSheet(provider, vendor, accountId, onDone, onDismiss) },
        openAccountSettings = { settingsStart = "subscriptions"; page = ShellPage.Settings },
        openSettingsPage = { id -> settingsStart = id; page = ShellPage.Settings },
        openComputers = { page = ShellPage.Section(RailRow("computers", "Computers", DesignR.drawable.ph_desktop)) },
        computerExtras = { ids ->
            com.allternit.feature.computer.findConsoleComputer(ids)?.let { row ->
                val active = (chatBackend.relay.resolve() as? com.allternit.feature.chat.RelayPick.Computer)?.runtimeId
                com.allternit.feature.bots.BotComputerExtras(
                    signIns = if (active != null && active == row.runtimeId) com.allternit.feature.shell.firstrun.agentSignIns(active) else emptyList(),
                    openDetails = if (!row.isCloud) null else ({
                        pickMode(ShellMode.Aci)
                        com.allternit.feature.computer.AciNav.openComputer(row.id)
                    }),
                )
            }
        },
    )

    /** The rail's "+" and the New pill's Create bot: the Bots home with its new-bot sheet open. */
    fun createBotFromDrawer() {
        setDrawer(false)
        shell.openBotsRail()
        botsLaunch = com.allternit.feature.bots.BotsLaunch(createBot = true)
        page = ShellPage.Home
    }
    fun newOptions(): List<NewOption> {
        val quick = NewOption("quick-task", "Quick task", com.allternit.core.design.R.drawable.ph_lightning) { quickTaskOpen = true }
        val scheduled = NewOption("scheduled", "New scheduled task", com.allternit.core.design.R.drawable.ph_clock) {
            openPage(ShellPage.Section(RailRow(if (mode == ShellMode.Code) "code-automations" else "automation-tasks", "Automation Tasks", com.allternit.core.design.R.drawable.ph_clock)))
        }
        fun continueCli(surface: String) = NewOption("continue-cli", "Continue CLI session", DesignR.drawable.ph_terminal) { cliPickerSurface = surface }
        // The Home / Code contract menu (Shell IA 12-04): New chat, New Code session, New automation task, New project;
        // the drawer adds New section (it owns sections) after them. Then the phone extras, Quick task and Continue CLI session.
        val contract = listOf(
            NewOption("chat", "New chat", com.allternit.core.design.R.drawable.ph_note_pencil) {
                pickMode(ShellMode.Home)
                chat.startNewSession()
                openPage(ShellPage.Home)
            },
            NewOption("code", "New Code session", DesignR.drawable.ph_terminal) {
                pickMode(ShellMode.Code)
                setDrawer(false)
            },
            scheduled.copy(id = "automation", label = "New automation task"),
            NewOption("project", "New project", com.allternit.core.design.R.drawable.ph_folder) {
                openPage(ShellPage.Section(RailRow("projects", "Projects", com.allternit.core.design.R.drawable.ph_folder)))
            },
        )
        return when (mode) {
            ShellMode.Home -> contract + listOf(quick, continueCli("chat"))
            ShellMode.Code -> contract + listOf(quick, continueCli("code"))
            ShellMode.Aci -> listOf(quick)
            ShellMode.Bots -> listOf(quick, NewOption("create-bot", "Create bot", com.allternit.core.design.R.drawable.ph_plus, ::createBotFromDrawer))
        }
    }

    // The overview's Working / New reply (iOS ChatView → ShellSessionsStore.setActive).
    val chatOnScreen = page is ShellPage.Chat
    LaunchedEffect(chatOnScreen, chat.currentSessionId, chat.isStreaming) {
        store.setActive(if (chatOnScreen) chat.currentSessionId else null, chat.isStreaming)
        if (!chatOnScreen) store.setStreaming(chat.currentSessionId, chat.isStreaming)
    }

    val drawerOpen = drawer.settledValue == DrawerValue.Open || drawer.targetValue == DrawerValue.Open
    BackHandler(enabled = hubOpen || drawerOpen || page != ShellPage.Home || returnToChat != null) {
        when {
            hubOpen -> hubOpen = false
            drawerOpen -> setDrawer(false)
            returnToChat != null && codeRoute != null -> codeRoute = null
            returnToChat != null && page == ShellPage.Home -> backToChat()
            else -> {
                val fromSetUp = (page as? ShellPage.Section)?.row?.id == "connectors" && codeReturnRoute != null
                page = ShellPage.Home
                if (fromSetUp) codeRoute = codeReturnRoute
                codeReturnRoute = null
            }
        }
    }

    // Item 57: every touch-down is reported (never consumed) so the no-computer card can close on a tap outside it.
    val tapOff = remember { com.allternit.core.design.TapOffSignal() }
    // Every Text in the shell uses the bundled sans (iOS SF Pro sizes); the headline sets Serif itself.
    CompositionLocalProvider(
        com.allternit.core.design.LocalTapOffSignal provides tapOff,
        LocalTextStyle provides LocalTextStyle.current.copy(fontFamily = ShellSans),
        LocalComposerOrbs provides composerChrome,
        // Chat runs as the main bot: the @ list gates other bots and opens them in Bots (web chatBotGate).
        LocalComposerBotGate provides (if (mode == ShellMode.Home) chatBotGate else null),
        LocalIntroSeenStore provides introStore,
        com.allternit.core.design.LocalBannerAccountId provides account?.userId,
    ) {
    BoxWithConstraints(
        Modifier
            .fillMaxSize()
            .background(c.bgPrimary)
            .reportTapOff(tapOff)
            // Children (buttons, fields) handle their own taps first; a tap on empty space
            // reaches here and clears focus, which hides the keyboard.
            .pointerInput(Unit) { detectTapGestures(onTap = { focusManager.clearFocus() }) },
    ) {
        LookBaseScreen(lookScreenOf(mode, page, interpreting = interpretOpen), lookTitleOf(mode, page), settings = page == ShellPage.Settings)
        LookWallpaper(Modifier.fillMaxSize())
        val widthDp = drawerWidth(maxWidth)
        val widthPx = with(density) { widthDp.toPx() }
        LaunchedEffect(widthPx) {
            drawer.updateAnchors(
                DraggableAnchors {
                    DrawerValue.Closed at 0f
                    DrawerValue.Open at widthPx
                },
                drawer.targetValue,
            )
        }
        val fling = AnchoredDraggableDefaults.flingBehavior(drawer, { distance: Float -> distance * 0.25f }, PushSpring)
        val offset = drawer.offset.let { if (it.isNaN()) 0f else it }
        val p = if (widthPx > 0f) (offset / widthPx).coerceIn(0f, 1f) else 0f

        Box(
            Modifier
                .fillMaxSize()
                // Open: drag anywhere (page strip or drawer) to close it.
                .anchoredDraggable(
                    state = drawer,
                    orientation = Orientation.Horizontal,
                    enabled = drawer.settledValue == DrawerValue.Open,
                    flingBehavior = fling,
                ),
        ) {
            // The page: pushed right by the drawer width at full size (Claude recording), corners rounding as it moves.
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer {
                        translationX = offset
                        shape = if (p > 0f) RoundedCornerShape((38 * p).dp) else RectangleShape
                        clip = p > 0f
                    }
                    .background(look.fill(LookPart.Main, c.bgPrimary))
                    .drawWithContent {
                        drawContent()
                        if (p > 0f) {
                            drawRect(androidx.compose.ui.graphics.Color.Black.copy(alpha = 0.07f * p))
                            // Thin edge on top of the content, following the rounded corners.
                            val r = (38 * p).dp.toPx()
                            val w = 1.dp.toPx()
                            drawRoundRect(
                                color = c.borderSubtle,
                                topLeft = androidx.compose.ui.geometry.Offset(w / 2, w / 2),
                                size = androidx.compose.ui.geometry.Size(size.width - w, size.height - w),
                                cornerRadius = androidx.compose.ui.geometry.CornerRadius(r),
                                style = androidx.compose.ui.graphics.drawscope.Stroke(w),
                            )
                        }
                    },
            ) {
                // SPEC batch 2: the Pages button in the main modes' capsules, with the page on screen highlighted.
                // Shell IA 12-04: Home and Code list only their home and More (opens ACI); ACI holds every view.
                val pagesOfMode = remember(mode) {
                    pagesMenuOf(mode, onHome = { pickMode(mode) }, onMore = { pickMode(ShellMode.Aci) }) { row -> page = ShellPage.Section(row) }
                }
                val currentPageId = when (val p = page) {
                    ShellPage.Home -> MODE_HOME_PAGE
                    is ShellPage.Section -> p.row.id
                    else -> null
                }
                CompositionLocalProvider(
                    com.allternit.feature.artifacts.LocalModePageMenu provides com.allternit.feature.artifacts.ModePageMenu(pagesOfMode, currentPageId),
                    com.allternit.feature.chat.LocalDriveCitationBackend provides chatBackend,
                ) {
                Box(Modifier.fillMaxSize().then(if (drawerOpen || hubOpen) Modifier.clearAndSetSemantics {} else Modifier)) {
                    chatStates.SaveableStateProvider(if (returnToChat == null) "workspace" else "chat-code") {
                    when (val current = page) {
                        ShellPage.Home -> if (interpretOpen && mode == ShellMode.Home) {
                            com.allternit.feature.shell.interpret.InterpretScreen(interpretState) {
                                interpretOpen = false
                                interpretReturn?.let { (previousMode, previousPage) ->
                                    shell.pick(previousMode)
                                    page = previousPage
                                }
                                interpretReturn = null
                            }
                        } else if (mode == ShellMode.Bots) {
                            com.allternit.feature.bots.BotsModeRoot(botsHost, botsStore, botsLaunch)
                        } else if (mode == ShellMode.Aci) {
                            // Wave F3: ACI mode (iOS ACITabView); Shell IA 12-04 A5: ACI home first, then the browser, a run, Computers.
                            com.allternit.feature.computer.AciRoot(aciHost.copy(home = aciHomeHost), showHome = true)
                        } else ShellHome(
                            onOpenCode = openChatCode,
                            linkedCode = linkedCode,
                            mode = mode,
                            store = store,
                            models = models,
                            menuButton = {
                                if (returnToChat != null) PhoneIconButton(DesignR.drawable.ph_caret_left, "Back to chat", "codeBackToChat") { backToChat() }
                                else ShellMenuButton(
                                    mode = mode,
                                    onOpen = { setDrawer(true) },
                                )
                            },
                            onNewChat = { draft ->
                                // The home composer's send starts a new chat and streams it.
                                chat.startNewSession()
                                chat.send(draft.toChatRequest())
                                page = ShellPage.Chat(session = null, draft = draft)
                                if (mode == ShellMode.Code) {
                                    // iOS sessionChanged: the launch deck's permission mode and Worktree pick go onto the new thread.
                                    scope.launch {
                                        val id = androidx.compose.runtime.snapshotFlow { chat.currentSessionId }.first { it != null } ?: return@launch
                                        com.allternit.feature.code.CodeDeckPrefs.applyToNewSession(context, id)
                                    }
                                }
                            },
                            onStartArtifact = startArtifact,
                            onPickPdf = onPickPdf,
                            onOpenArtifactId = openArtifactId,
                            attachmentUploads = homeUploads,
                            onStageAttachment = { a, modelId -> stageComposerAttachment(chat, a, modelId) },
                            onRemoveAttachment = chat::removeAttachment,
                            onRetryAttachment = chat::retryAttachment,
                            onOpenSection = { row -> page = ShellPage.Section(row) },
                            // The microphone permission was asked on the home composer; the chat starts voice mode.
                            onVoiceMode = {
                                chat.startNewSession()
                                voiceOnOpen = true
                                page = ShellPage.Chat(session = null, draft = ComposerDraft())
                            },
                            codeHome = if (mode == ShellMode.Code) ({
                                com.allternit.feature.code.CodeHome(codeHost, codeStore, onRoute = { codeRoute = it }, onNewSession = { chat.startNewSession() })
                            }) else null,
                            onCodeSessions = if (mode == ShellMode.Code) ({ codeRoute = com.allternit.feature.code.CodeRoute.Overview }) else null,
                            // SPEC batch 2: Home's Sessions button opens the Sessions view (the rail's View all target).
                            onSessions = if (mode == ShellMode.Home) ({ page = ShellPage.AllChats }) else null,
                            codeActions = if (mode == ShellMode.Code) CodeComposerActions(
                                host = codeHost,
                                onUsage = { codeUsageSheet = true },
                                onTerminal = { codeRoute = com.allternit.feature.code.CodeRoute.Terminal },
                                onFiles = { codeRoute = com.allternit.feature.code.CodeRoute.Files },
                                onComputer = { codeRoute = com.allternit.feature.code.CodeRoute.Computer },
                            ) else null,
                        )
                        is ShellPage.Chat -> ChatPage(
                            onOpenCode = openChatCode,
                            linkedCode = linkedCode,
                            chat = chat,
                            backend = chatBackend,
                            store = store,
                            models = models,
                            menuButton = {
                                ShellMenuButton(
                                    mode = mode,
                                    onOpen = { setDrawer(true) },
                                )
                            },
                            // New chat: the home with an empty composer (iOS startNewChat).
                            onNewChat = {
                                chat.startNewSession()
                                page = ShellPage.Home
                            },
                            onDeleted = { page = ShellPage.Home },
                            onOpenSection = { row -> page = ShellPage.Section(row) },
                            onOpenSettings = { page = ShellPage.Settings },
                            onOpenConnections = { settingsStart = "subscriptions"; page = ShellPage.Settings },
                            startVoice = voiceOnOpen,
                            onVoiceStarted = { voiceOnOpen = false },
                            playGamesAnytime = mode == ShellMode.Code,
                            onStartArtifact = startArtifact,
                            onPickPdf = onPickPdf,
                            onOpenArtifactId = openArtifactId,
                            onOpenTerminal = openCodeTerminal,
                            onOpenConnect = openConnectForPack,
                            onOpenSession = { id -> openSessionId(id) },
                            isKnownPack = isKnownVendorPack,
                            onOpenArtifact = { a ->
                                page = ShellPage.Artifact(com.allternit.feature.artifacts.ArtifactRecordInput(a.id, a.kind, a.title, a.url, a.content), back = current)
                            },
                            codeSessionBar = if (mode == ShellMode.Code) (codeSessionBar@{ barTitle: String ->
                                val sid = chat.currentSessionId
                                var pins by remember(sid) { mutableStateOf(RailPinPrefs.pinned(context)) }
                                var codeShareOpen by remember(sid) { mutableStateOf(false) }
                                val barScope = androidx.compose.runtime.rememberCoroutineScope()
                                // 79: one Code header. With no session yet it is the regular Code header (the GIZZI CODE title, the same
                                // top-right capsules, the round menu button), never a separate "New session" bar, so Terminal and back stay in it.
                                if (sid == null) {
                                    PhoneHeader(
                                        title = "Code",
                                        leading = shellMenuButton,
                                        trailing = {
                                            PhoneIconButton(
                                                com.allternit.core.design.R.drawable.ph_list_checks, "Code sessions",
                                                testTag = "codeSessionsButton", iconSize = 20,
                                            ) { codeRoute = com.allternit.feature.code.CodeRoute.Overview }
                                            com.allternit.feature.code.CodeTerminalSwitch { codeRoute = com.allternit.feature.code.CodeRoute.Terminal }
                                            com.allternit.feature.artifacts.ModePagesButton()
                                        },
                                        titleContent = { com.allternit.core.design.GizziCodeWordmark(height = 15.dp) },
                                    )
                                    return@codeSessionBar
                                }
                                com.allternit.feature.code.CodeSessionBar(
                                    title = barTitle,
                                    sessionId = sid,
                                    sessions = codeHost.sessions(),
                                    onTerminal = { codeRoute = com.allternit.feature.code.CodeRoute.Terminal },
                                    actions = com.allternit.feature.code.CodeSessionBarActions(
                                        pinned = sid != null && sid in pins,
                                        onTogglePin = {
                                            if (sid != null) {
                                                pins = if (sid in pins) pins - sid else pins + sid
                                                RailPinPrefs.set(context, pins)
                                            }
                                        },
                                        onRename = { name -> sid?.let { store.rename(it, name) } },
                                        onFork = {
                                            val src = sid?.let { id -> store.sessions.firstOrNull { it.id == id } }
                                            if (src == null) null else when (val r = chatBackend.createSession(
                                                name = "${src.title} (fork)", originSurface = "code", agentId = null, agentName = null,
                                                agentModeId = null, permissionMode = null, sessionMode = chat.sessionContext.sessionMode,
                                                extraMetadata = kotlinx.serialization.json.buildJsonObject { put("forkedFrom", kotlinx.serialization.json.JsonPrimitive(src.id)) },
                                            )) {
                                                is com.allternit.core.api.ApiResult.Ok -> { store.load(); codeHost.openSession(r.value.id); null }
                                                else -> "Could not fork this session. Try again."
                                            }
                                        },
                                        onDelete = { chat.deleteCurrentSession { page = ShellPage.Home } },
                                        onBack = { chat.startNewSession(); page = ShellPage.Home; codeRoute = com.allternit.feature.code.CodeRoute.Overview },
                                        onJump = { codeHost.openSession(it) },
                                        // R45: Share and Archive reuse the chat title menu's actions (ThreadShareSheet, store.setArchived).
                                        onShare = { codeShareOpen = true },
                                        onArchive = {
                                            val err = store.setArchived(sid, true)
                                            if (err == null) { chat.startNewSession(); page = ShellPage.Home; codeRoute = com.allternit.feature.code.CodeRoute.Overview }
                                            err
                                        },
                                    ),
                                )
                                if (codeShareOpen) {
                                    com.allternit.feature.chat.ThreadShareSheet(
                                        backend = chatBackend, sessionId = sid, title = barTitle.ifEmpty { "Allternit" },
                                        messages = chat.messages, onDismiss = { codeShareOpen = false },
                                    )
                                }
                            }) else null,
                        )
                        is ShellPage.Section -> when (current.row.id) {
                            // Wave D: the Projects and Artifacts sections (iOS WorkspaceShell .projects / .artifacts).
                            "projects" -> ProjectsListScreen(
                                signedIn = account != null,
                                leading = shellMenuButton,
                                nav = projectsNav,
                            )
                            "artifacts-library" -> androidx.compose.runtime.key(libraryNonce) { ArtifactsLibraryScreen(
                                initialArtifactId = libraryOpenId,
                                initialStudio = libraryStudio,
                                signedIn = account != null,
                                leading = shellMenuButton,
                                studioChat = studioChat,
                                appChat = { visible ->
                                    val holder = remember(account?.userId) { lazy { ChatViewModel(chatBackend, context.contentResolver) } }
                                    DisposableEffect(holder) { onDispose { if (holder.isInitialized()) holder.value.dispose() } }
                                    if (visible) {
                                        val appChat = holder.value
                                        ChatPage(
                                            chat = appChat,
                                            backend = chatBackend,
                                            store = store,
                                            models = models,
                                            menuButton = {},
                                            onNewChat = { appChat.startNewSession() },
                                            onDeleted = { appChat.startNewSession() },
                                            onOpenSection = { row -> page = ShellPage.Section(row) },
                                            onOpenSettings = { page = ShellPage.Settings },
                                            onOpenConnections = { settingsStart = "subscriptions"; page = ShellPage.Settings },
                                        )
                                    }
                                },
                                appPane = { pane ->
                                    com.allternit.feature.computer.AppAciPane(aciHost, computer = pane == "computer")
                                },
                                onOpenChat = ::openSessionId,
                                onConnectors = { page = ShellPage.Section(RailRow("connectors", "Apps & Extensions", DesignR.drawable.ph_plugs_connected)) },
                                onSignIn = { page = ShellPage.Settings },
                            ) }
                            // Wave E: the drawer's "Your bots" and a bot from search open Bots mode's root.
                            "bots" -> com.allternit.feature.bots.BotsModeRoot(botsHost, botsStore, botsLaunch)
                            // Wave F3: the drawer's ACI rail opens that ACI view (iOS ACINavStore.open).
                            // The drawer's Teach row opens Teach over ACI (iOS ACINavStore.openTeach).
                            "site-apis" -> {
                                LaunchedEffect(Unit) { com.allternit.feature.computer.AciNav.open(com.allternit.feature.computer.AciTab.Agent); com.allternit.feature.computer.AciNav.openTeach() }
                                com.allternit.feature.computer.AciRoot(aciHost)
                            }
                            // The drawer's More menu opens Mini Apps (iOS HistorySidebarView MiniAppsStoreView).
                            // Web phone parity (7f6f3cba8): mini-apps and the old ACI "mcp-apps" deep link land in Catalog > MCP Apps.
                            "mini-apps", "mcp-apps" -> {
                                androidx.compose.foundation.layout.Box(Modifier.fillMaxSize()) {
                                    com.allternit.feature.settings.CustomizeRoot(
                                        catalogHost(),
                                        onBack = { page = ShellPage.Home },
                                        initialTab = com.allternit.feature.settings.CATALOG_INITIAL_TAB_MCP,
                                    )
                                    if (mcpManager) androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
                                        com.allternit.feature.computer.AciMcpAppsView(aciHost)
                                        androidx.compose.material3.TextButton(
                                            onClick = { mcpManager = false },
                                            modifier = Modifier.align(androidx.compose.ui.Alignment.TopEnd).padding(8.dp),
                                        ) { androidx.compose.material3.Text("Done") }
                                    }
                                }
                            }
                            "browser-extensions", "computers" -> {
                                val aciTab = when (current.row.id) {
                                    "browser-extensions" -> com.allternit.feature.computer.AciTab.Extensions
                                    else -> com.allternit.feature.computer.AciTab.Computers
                                }
                                LaunchedEffect(aciTab) { com.allternit.feature.computer.AciNav.open(aciTab) }
                                androidx.compose.foundation.layout.Box(Modifier.fillMaxSize()) {
                                    com.allternit.feature.computer.AciRoot(aciHost.copy(openPhoneLive = { phoneLive = it }))
                                    phoneLive?.let { p ->
                                        androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
                                            com.allternit.feature.phones.PhoneLiveView(p, chatBackend, onClose = { phoneLive = null })
                                        }
                                    }
                                }
                            }
                            // Wave F2: Automation Tasks (both modes' rows) opens the hub: goals, routines, loops, heartbeats, the board.
                            "automation-tasks", "code-automations" -> com.allternit.feature.automation.AutomationRoot(
                                com.allternit.feature.automation.AutomationHost(
                                    signedIn = account != null,
                                    backend = chatBackend,
                                    menuButton = shellMenuButton,
                                    openSignIn = { page = ShellPage.Settings },
                                    introStore = introStore,
                                    openSession = { id -> openSessionId(id) },
                                    // Events rows (MCP Events 4.12): a watch opens its chat; a rule opens the Events list; a webhook opens Webhooks.
                                    openChat = ::openSessionId,
                                    openEvents = { settingsStart = "mcp-events"; page = ShellPage.Settings },
                                    openWebhooks = { settingsStart = "webhooks"; page = ShellPage.Settings },
                                ),
                            )
                            // Wave F4a: Cowork (iOS CoworkWorkspaceView; the tasks sheet from the composer's plus), Models, Phones.
                            "cowork", "cowork-tasks" -> com.allternit.feature.cowork.CoworkRoot(
                                com.allternit.feature.cowork.CoworkHost(
                                    signedIn = account != null,
                                    backend = chatBackend,
                                    menuButton = shellMenuButton,
                                    openSignIn = { page = ShellPage.Settings },
                                    openChat = ::openSessionId,
                                    // "Access and rules" (flag `team.map`): Fabric approvals open it.
                                    teamMapSheet = if (com.allternit.core.api.FeatureFlags.isOn(androidx.compose.ui.platform.LocalContext.current, com.allternit.core.api.FeatureFlags.TEAM_MAP))
                                        ({ focus, dismiss -> com.allternit.feature.bots.TeamMapSheet(focus = focus, onDismiss = dismiss) }) else null,
                                    teamAsks = if (com.allternit.core.api.FeatureFlags.isOn(androidx.compose.ui.platform.LocalContext.current, com.allternit.core.api.FeatureFlags.TEAM_MAP))
                                        ({ com.allternit.feature.bots.TeamAsksSection(horizontalPadding = 0.dp) }) else null,
                                ),
                                initialTasks = current.row.id == "cowork-tasks",
                            )
                            // Wave G2: Customize (iOS CustomizeScreen) and Connectors (iOS ConnectorsListView), from the drawer and the + sheet.
                            "customize" -> com.allternit.feature.settings.CustomizeRoot(
                                catalogHost(),
                                onBack = { page = ShellPage.Home },
                            )
                            "connectors" -> com.allternit.feature.settings.ConnectorsRoot(onBack = { page = ShellPage.Home })
                            "models" -> com.allternit.feature.models.ModelsRoot(
                                com.allternit.feature.models.ModelsHost(
                                    signedIn = account != null,
                                    backend = chatBackend,
                                    menuButton = shellMenuButton,
                                    onRun = { id ->
                                        models.select(id)
                                        chat.startNewSession()
                                        page = ShellPage.Home
                                    },
                                    onSignIn = { page = ShellPage.Settings },
                                    selectedModelId = models.selectedId,
                                ),
                            )
                            "phones", "phone-control", "android-screen", "vendor-connect" -> {
                                val phonesHost = com.allternit.feature.phones.PhonesHost(
                                    signedIn = account != null,
                                    backend = chatBackend,
                                    openSignIn = { page = ShellPage.Settings },
                                    openBotPhone = { botId ->
                                        shell.openBotsRail()
                                        botsLaunch = com.allternit.feature.bots.BotsLaunch(openBotId = botId)
                                        page = ShellPage.Home
                                    },
                                    openInbox = { inboxOpen = true },
                                    openPhoneControl = { page = ShellPage.Section(RailRow("phone-control", "Phone control", DesignR.drawable.ph_cpu)) },
                                    openAndroidScreen = { page = ShellPage.Section(RailRow("android-screen", "Android phone", DesignR.drawable.ph_cpu)) },
                                    openVendorConnect = { page = ShellPage.Section(RailRow("vendor-connect", "Connect a subscription", DesignR.drawable.ph_plugs_connected)) },
                                )
                                when (current.row.id) {
                                    "phones" -> {
                                        androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary))
                                        com.allternit.feature.phones.PhonesSheet(phonesHost, onDismiss = { page = ShellPage.Home })
                                    }
                                    "phone-control" -> androidx.compose.foundation.layout.Box(Modifier.fillMaxSize()) {
                                        com.allternit.feature.phones.AppPhonesSettingsScreen(phonesHost, onBack = { page = ShellPage.Home }, onOpenLive = { phoneLive = it })
                                        phoneLive?.let { p ->
                                            androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
                                                com.allternit.feature.phones.PhoneLiveView(p, chatBackend, onClose = { phoneLive = null })
                                            }
                                        }
                                    }
                                    "android-screen" -> com.allternit.feature.phones.AndroidScreenPairingScreen(phonesHost, onBack = { page = ShellPage.Home })
                                    else -> com.allternit.feature.phones.VendorConnectScreen(phonesHost, onBack = { page = ShellPage.Home }, onReady = { })
                                }
                            }
                            // Wave H2: Meetings (iOS MeetingsView, opened from the drawer's Meetings button).
                            "meetings" -> com.allternit.feature.meetings.MeetingsScreen(
                                com.allternit.feature.meetings.MeetingsHost(
                                    signedIn = account != null,
                                    onClose = { page = ShellPage.Home },
                                    openComputers = { page = ShellPage.Section(RailRow("computers", "Computers", DesignR.drawable.ph_desktop)) },
                                    openMeetingsSettings = { page = ShellPage.Settings },
                                ),
                            )
                            else -> SectionStub(current.row, onBack = { page = ShellPage.Home })
                        }
                        is ShellPage.Project -> ProjectsListScreen(
                            signedIn = account != null,
                            leading = shellMenuButton,
                            nav = projectsNav,
                            initialProjectId = current.projectId,
                        )
                        is ShellPage.Artifact -> ArtifactDetailsScreen(
                            record = current.record,
                            onClose = { page = current.back },
                            onOpenChat = ::openSessionId,
                            onSignIn = { page = ShellPage.Settings },
                        )
                        // Wave G1: Settings part 1 (iOS SettingsView): the root, Advanced and the Account, Privacy, Notifications,
                        // Connections, Memory, Devices, Models, Subagents, MCP and Webhooks pages.
                        ShellPage.Settings -> androidx.compose.runtime.key(settingsLaunch) { com.allternit.feature.settings.SettingsRoot(
                            com.allternit.feature.settings.SettingsHost(
                                account = account,
                                backend = chatBackend,
                                versionName = remember { runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull().orEmpty() },
                                onClose = { page = ShellPage.Home },
                                startPage = settingsStart,
                                connections = { onBack ->
                                    com.allternit.feature.shell.firstrun.ConnectionsSettingsScreen(
                                        onBack = onBack,
                                        openPhoneControl = { page = ShellPage.Section(RailRow("phone-control", "Phone control", DesignR.drawable.ph_cpu)) },
                                        openAndroidScreen = { page = ShellPage.Section(RailRow("android-screen", "Android phone", DesignR.drawable.ph_cpu)) },
                                        botsHost = botsHost,
                                        onBotCreated = { id -> openBotChat(id) },
                                    )
                                },
                                openPhoneControl = { page = ShellPage.Section(RailRow("phone-control", "Phone control", DesignR.drawable.ph_cpu)) },
                                openModels = { page = ShellPage.Section(RailRow("models", "Models", DesignR.drawable.ph_cpu)) },
                                // Files & devices → Open Cowork workspace (iOS sets the mode to Cowork; Android opens the Cowork section).
                                openCowork = { page = ShellPage.Section(RailRow("cowork", "Cowork", DesignR.drawable.ph_desktop)) },
                                startChat = startChatWithPrompt,
                                eventsPage = { onBack -> McpEventsPage(onBack, onConnect = { page = ShellPage.Section(RailRow("connectors", "Apps & Extensions", DesignR.drawable.ph_plugs_connected)) }) },
                                // Memory / Reflect "Add a computer": Computers, the same place the no-computer card, ChatRuntime.onPair and Meetings go.
                                openComputers = { page = ShellPage.Section(RailRow("computers", "Computers", DesignR.drawable.ph_desktop)) },
                            ),
                        ) }
                        ShellPage.AllChats -> SessionOverviewScreen(
                            mode = mode,
                            store = store,
                            isWorking = { id ->
                                (chat.isStreaming && chat.currentSessionId == id) ||
                                    quickTasks.runs.any { it.sessionId == id && it.status == QuickTaskRunner.Status.Running }
                            },
                            onBack = { page = ShellPage.Home },
                            onOpen = { openInItsMode(it) },
                            onNew = {
                                chat.startNewSession()
                                page = ShellPage.Home
                            },
                        )
                        ShellPage.Search -> ShellSearchScreen(
                            store = store,
                            signedIn = account != null,
                            onBack = { page = ShellPage.Home },
                            onOpenSession = { openInItsMode(it) },
                            onOpenProject = { entry -> page = ShellPage.Project(entry.id) },
                            onOpenBot = { page = ShellPage.Section(RailRow("bots", "Your bots", DesignR.drawable.ph_cpu)) },
                            onOpenView = { openAciView(it) },
                            onOpenComputer = { id ->
                                if (mode != ShellMode.Aci) pickMode(ShellMode.Aci)
                                page = ShellPage.Home
                                com.allternit.feature.computer.AciNav.openComputer(id)
                            },
                            onNewChat = {
                                chat.startNewSession()
                                page = ShellPage.Home
                            },
                        )
                    }
                    }
                    // Wave F1: the Code tools over a Code thread, and the full-screen Code tool screens.
                    if (mode == ShellMode.Code && page is ShellPage.Chat) {
                        com.allternit.feature.code.CodeThreadTools(
                            openSideChat = { sideOpen = true },
                            openDevice = { deviceOpen = true },
                            host = codeHost,
                            sessionId = chat.currentSessionId,
                            onRoute = { codeRoute = it },
                            modifier = Modifier.align(androidx.compose.ui.Alignment.TopEnd)
                                .padding(top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + 52.dp),
                        )
                    }
                    if (codeUsageSheet) com.allternit.feature.settings.UsageHybridSheet(onDismiss = { codeUsageSheet = false })
                    connectPackIds?.let { ids -> com.allternit.feature.bots.VendorConnectSheet(offerMain = false, onDismiss = { connectPackIds = null }, focusRuntimeIds = ids) { _, _ -> } }
                    codeRoute?.let { r ->
                        Box(Modifier.fillMaxSize().testTag("codeRoute")) {
                            com.allternit.feature.code.CodeRouteScreen(
                                codeHost, codeStore, r, onRoute = { codeRoute = it }, onClose = { codeRoute = null },
                                // Code sessions' "+ New session" pill: a fresh thread on the Code composer (as CodeHome's New session).
                                onNewSession = { chat.startNewSession(); codeRoute = null },
                            )
                        }
                    }
                    if (mode == ShellMode.Code && page is ShellPage.Chat && sideOpen) {
                        androidx.compose.ui.window.Dialog(
                            onDismissRequest = { sideOpen = false },
                            properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false),
                        ) {
                            Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
                                sideChat.value.sessionContext = SessionContext(originSurface = "code")
                                sideChat.value.computerListsModel = chat.computerListsModel
                                sideChat.value.onSessionsChanged = ::reload
                                val parent = chat.currentSessionId
                                val child = sideChat.value
                                val linked = store.of(ShellMode.Code).firstOrNull { parent != null && it.sideChatOf == parent && it.id != parent }?.id
                                var retry by remember { mutableStateOf(0) }
                                var linkFailed by remember { mutableStateOf(false) }
                                var saving by remember { mutableStateOf(false) }
                                var added by remember { mutableStateOf<String?>(null) }
                                LaunchedEffect(parent, linked) {
                                    if (linked != null && child.currentSessionId == null && child.messages.isEmpty()) child.loadSession(linked)
                                }
                                LaunchedEffect(parent, child.currentSessionId, retry) {
                                    val id = child.currentSessionId
                                    if (parent != null && id != null && id != parent && id != linked) {
                                        val error = CodeActivity.link(id, parent)
                                        linkFailed = error != null
                                        if (error != null) child.transientError = error else reload()
                                    }
                                }
                                ChatPage(chat = sideChat.value, backend = chatBackend, store = store, models = models,
                                    menuButton = { PhoneIconButton(DesignR.drawable.ph_caret_left, "Close side chat", "sideChatBack") { sideOpen = false } },
                                    codeSessionBar = {
                                        androidx.compose.foundation.layout.Row(Modifier.padding(8.dp)) {
                                            PhoneIconButton(DesignR.drawable.ph_caret_left, "Close side chat", "sideChatClose") { sideOpen = false }
                                            val main = chat.messages.lastOrNull { it.role == "assistant" && it.content.isNotBlank() }
                                            val reply = child.messages.lastOrNull { it.role == "assistant" && it.content.isNotBlank() }
                                            if (main != null) androidx.compose.material3.Text("Quote main reply", Modifier.clickable {
                                                child.quote = "> " + main.content.take(8000).replace("\n", "\n> ")
                                            }.padding(8.dp))
                                            if (linkFailed) androidx.compose.material3.Text("Retry link", Modifier.clickable { retry++ }.padding(8.dp))
                                            if (parent != null && reply != null && child.currentSessionId != parent) {
                                                androidx.compose.material3.Text(if (saving) "Adding…" else if (reply.id == added) "Added" else "Add to session",
                                                    Modifier.clickable(enabled = !saving && added != reply.id && !child.isStreaming) {
                                                        saving = true
                                                        scope.launch {
                                                            val error = CodeActivity.add(parent, reply.content)
                                                            saving = false
                                                            if (error != null) child.transientError = error else {
                                                                added = reply.id
                                                                chat.showSavedNote(parent, reply.content)
                                                                reload()
                                                            }
                                                        }
                                                    }.padding(8.dp))
                                            }
                                        }
                                    },
                                    onNewChat = { sideChat.value.startNewSession() }, onDeleted = { sideOpen = false },
                                    onOpenSection = { row -> sideOpen = false; page = ShellPage.Section(row) },
                                    onOpenSettings = { sideOpen = false; page = ShellPage.Settings })
                            }
                        }
                    }
                    if (mode == ShellMode.Code && page is ShellPage.Chat && deviceOpen) {
                        androidx.compose.ui.window.Dialog(
                            onDismissRequest = { deviceOpen = false; phoneLive = null },
                            properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false),
                        ) {
                            Box(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
                                androidx.compose.foundation.lazy.LazyColumn(Modifier.padding(16.dp)) {
                                    item { PhoneIconButton(DesignR.drawable.ph_caret_left, "Close device", "deviceBack") { deviceOpen = false } }
                                    item { com.allternit.feature.computer.AciLinkedPhonesSection(account != null) { phoneLive = it } }
                                }
                                phoneLive?.let { p ->
                                    com.allternit.feature.phones.PhoneLiveView(p, chatBackend, onClose = { phoneLive = null })
                                }
                            }
                        }
                    }
                    // Views without a composer (Projects, Artifacts, Settings, drill-downs): the orb on the composer line.
                    if (composerOrbHosts == 0 && !hubOpen && !drawerOpen && !(interpretOpen && mode == ShellMode.Home && page == ShellPage.Home)) {
                        Box(
                            Modifier.align(androidx.compose.ui.Alignment.BottomStart)
                                .navigationBarsPadding()
                                .padding(start = 16.dp, bottom = ComposerOrbLineBottom)
                                .testTag("shellModeOrbLine"),
                        ) {
                            ComposerOrbs(mode, sessionOpen = false, botsWaiting = botsStore.waitingCount,
                                onPickMode = ::pickMode,
                                onOpenHub = { focusManager.clearFocus(); hubOpen = true },
                                onNew = ::newItem,
                                onQuickTask = { focusManager.clearFocus(); quickTaskOpen = true },
                                focusedBot = if (mode == ShellMode.Bots) botsStore.focusedBot else null,
                                onIncognito = incognito)
                        }
                    }
                }
                }
                if (p > 0f) {
                    // The visible page strip: tap closes the drawer.
                    Box(
                        Modifier
                            .fillMaxSize()
                            // Transparent: the one light dim is drawn on the page itself (no stacked scrim).
                            .testTag("drawerScrim")
                            .clickable(
                                interactionSource = remember { MutableInteractionSource() },
                                indication = null,
                                onClickLabel = "Close menu",
                            ) { setDrawer(false) }
                            .semantics { contentDescription = "Close menu" },
                    )
                }
            }

            com.allternit.feature.artifacts.DeleteUndoHost(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(16.dp))

            // Left-edge pan opens the drawer. It starts under the header so ☰ keeps its taps,
            // and sits outside the moving page so drag deltas are not measured in a moving frame.
            if (drawer.settledValue == DrawerValue.Closed && !hubOpen) {
                val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + 52.dp
                Box(
                    Modifier
                        .padding(top = top)
                        .width(24.dp)
                        .fillMaxHeight()
                        .testTag("drawerEdge")
                        .anchoredDraggable(
                            state = drawer,
                            orientation = Orientation.Horizontal,
                            enabled = true,
                            flingBehavior = fling,
                        ),
                )
            }

            // The drawer panel: rounded trailing corners, slides in from the edge.
            Box(
                Modifier
                    .width(widthDp)
                    .fillMaxHeight()
                    .graphicsLayer {
                        // The rail's edge meets the page's edge exactly, so no gap opens while dragging.
                        translationX = (p - 1f) * widthPx
                    }
                    .background(look.fill(LookPart.Rail, c.bgPrimary))
                    .testTag("shellDrawer")
                    .then(if (p == 0f) Modifier.clearAndSetSemantics {} else Modifier.semantics { contentDescription = "${mode.label} menu" }),
            ) {
                // Bots rail taps (RAIL-SPEC-R75-77): every tap closes the drawer then routes.
                val botsRailActions = com.allternit.feature.bots.BotsRailActions(
                    onOpenBot = { setDrawer(false); openBotChat(it) },
                    onNewInProject = { id ->
                        setDrawer(false)
                        botsLaunch = com.allternit.feature.bots.BotsLaunch(projectId = id)
                        page = ShellPage.Home
                    },
                    onCreateBot = ::createBotFromDrawer,
                    onOpenGroups = {
                        setDrawer(false)
                        botsLaunch = com.allternit.feature.bots.BotsLaunch(route = com.allternit.feature.bots.BotRoute.Groups)
                        page = ShellPage.Home
                    },
                    // ACI row under Group chats (Eoj 12-05: ACI left the switcher, reached from every rail).
                    onOpenAci = { setDrawer(false); pickMode(ShellMode.Aci) },
                )
                ShellDrawer(
                    mode = mode,
                    account = account,
                    store = store,
                    // The drawer orb switches mode in place; the rail swaps with it.
                    onPickMode = ::pickMode,
                    // Wordmark: the current mode's home (Home = new chat page, Code home, ACI home, Bots root), drawer closes.
                    onHome = { pickMode(mode); setDrawer(false) },
                    onWorkspaceProjects = { openPage(ShellPage.Section(RailRow("projects", "Projects", com.allternit.core.design.R.drawable.ph_folder))); setDrawer(false) },
                    botsWaiting = botsStore.waitingCount,
                    onOpenSession = {
                        openSession(it)
                        setDrawer(false)
                    },
                    // New chat: the home with an empty composer (iOS newItem on Home).
                    onNew = {
                        chat.startNewSession()
                        openPage(ShellPage.Home)
                    },
                    onSettings = { openPage(ShellPage.Settings) },
                    onRetry = ::reload,
                    onSearch = { openPage(ShellPage.Search) },
                    onViewAll = { openPage(ShellPage.AllChats) },
                    // A://BOTS: the Bots rail opens over the current mode, the drawer stays open on it (O6).
                    onBots = { openBotsRail() },
                    // More opens ACI, which holds every view.
                    onMore = { pickMode(ShellMode.Aci); setDrawer(false) },
                    // A section's ACI view item opens that view's existing page (Browser opens ACI; Files opens Computers).
                    // On the ACI rail (A5) a view opens inside ACI or as its page over ACI (openAciView); the drawer closes.
                    onOpenView = { id ->
                        if (mode == ShellMode.Aci) {
                            openAciView(id)
                            setDrawer(false)
                        } else {
                            val row = RailViews.row(id, mode)
                            if (row != null) openPage(ShellPage.Section(row)) else { pickMode(ShellMode.Aci); setDrawer(false) }
                        }
                    },
                    // A view added to the rail ("Add to rail", A7): opens in ACI like ACI's rail rows (Browser, Computers,
                    // Extensions and Teach inside ACI; the rest as their page), then the drawer closes.
                    onOpenRailView = { id ->
                        openAciView(id)
                        setDrawer(false)
                    },
                    aciActiveView = if (mode != ShellMode.Aci) null else when (val p = page) {
                        ShellPage.Home -> when (com.allternit.feature.computer.AciNav.tab) {
                            com.allternit.feature.computer.AciTab.Home -> null
                            com.allternit.feature.computer.AciTab.Agent -> "browser"
                            com.allternit.feature.computer.AciTab.Computers -> "computers"
                            com.allternit.feature.computer.AciTab.Extensions -> "extensions"
                        }
                        is ShellPage.Section -> com.allternit.feature.computer.AciViews.ids.firstOrNull { RailViews.rowId(it, mode) == p.row.id }
                        else -> null
                    },
                    newOptions = newOptions(),
                    // Bots rail from feature:bots (RAIL-SPEC-R75-77); every tap closes the drawer then routes.
                    botsRail = { botsDrawerRail(context, botsStore, botsRailActions) },
                    botsBottom = { com.allternit.feature.bots.BotsGroupChatsRow(botsRailActions) },
                    onCreateBot = ::createBotFromDrawer,
                    // ACI Big card previews (3A1) play only while the drawer is settled open.
                    settledOpen = drawer.settledValue == DrawerValue.Open && drawer.targetValue == DrawerValue.Open,
                )
            }
        }

        // First-visit mode intros and the Bots arrivals (web W12/W13, iOS I12/I13).
        ModeIntroHost(mode, botsStore)
        ModeArrivals(mode, onBotsHome = page == ShellPage.Home, botsStore = botsStore)
        // Customize, asked for from Settings, a bot, a project or a group chat.
        val lookRuntime = remember { LookRuntime.get(context) }
        lookRuntime.customize?.let { request ->
            CustomizeSheet(
                request, lookRuntime, botsStore, chatBackend, signedIn = account != null, mode = mode,
                onArrange = {
                    lookRuntime.customize = null
                    if (page == ShellPage.Settings) page = ShellPage.Home
                    com.allternit.feature.computer.DrawerArrange.asked = true
                    setDrawer(true)
                },
                onDismiss = { lookRuntime.customize = null },
            )
        }
        // Shell IA D2-15i/16j: the Island strip under the status bar. A pending kernel approval wins (shown with or
        // without the `bar.island` flag); otherwise the bar job, behind the flag.
        IslandStrip(
            kernelApprovals = if (account != null) inbox.kernelItems else emptyList(),
            onOpenInbox = { inboxKernelFocus = null; inboxOpen = true },
            onOpenKernel = { id -> inboxKernelFocus = id; inboxOpen = true },
            receipt = if (account != null) inbox.receiptNotice else null,
            onReceiptShown = inbox::clearReceiptNotice,
        )


        ModeHubSheet(
            visible = hubOpen,
            currentMode = mode,
            // On the Bots rail the hub shows the picked mode's sections with no mode lit (Shell IA 12-04).
            baseMode = shell.pickedMode,
            itemsFor = { m, section ->
                when (section.id) {
                    "recents", "sessions" -> store.of(m).take(4).map { HubItem(it.id, it.title) }
                    else -> emptyList()
                }
            },
            onPickMode = { pickMode(it); hubOpen = false },
            onOpenSection = { m, section -> openHubSection(m, section) },
            onOpenItem = { m, section, item ->
                hubOpen = false
                if (section.id == "recents" || section.id == "sessions") {
                    store.sessions.firstOrNull { it.id == item.key }?.let { openInItsMode(it) }
                } else openHubSection(m, section)
            },
            onDismiss = { hubOpen = false },
        )

        if (inboxOpen) {
            InboxSheet(
                store = inbox,
                focusedId = launch.inboxItem,
                focusedKernel = inboxKernelFocus ?: launch.kernelApproval,
                onOpenBot = { openPage(ShellPage.Section(RailRow("bots", "Your bots", DesignR.drawable.ph_cpu))) },
                onOpenSettings = { openPage(ShellPage.Settings) },
                onOpenTasks = { openPage(ShellPage.Section(RailRow("cowork-tasks", "Tasks", DesignR.drawable.ph_clock))) },
                onDismiss = { inboxOpen = false; inboxKernelFocus = null },
            )
        }
        if (quickTaskOpen) {
            QuickTaskSheet(
                runner = quickTasks,
                models = models,
                onOpenChat = ::openSessionId,
                onDismiss = { quickTaskOpen = false },
            )
        }
        cliPickerSurface?.let { surface ->
            NativeSessionPickerSheet(
                surface = surface,
                signedIn = account != null,
                onPicked = ::openSessionId,
                onDismiss = { cliPickerSurface = null },
            )
        }
        // The waiting games window, over every mode (iOS WorkspaceShell .overlay { WaitingGamesLayer() }).
        // Bot Race lanes are the first four bots.
        com.allternit.feature.chat.games.WaitingGamesLayer(racers = {
            botsStore.bots.map { com.allternit.feature.chat.games.WaitingGameRacer(it.displayName, it.accentHex) }
        })
        // Job banner: one capsule above the composer (bar jobs).
        com.allternit.core.design.JobBannerHost(
            Modifier.align(androidx.compose.ui.Alignment.BottomCenter)
                .navigationBarsPadding().padding(bottom = 96.dp),
        )
    }
    }
}

/**
 * Debug launch extras for screenshots and Maestro (iOS `-open-tab`, `-sidebar`, `-shell-mode`,
 * `-open-inbox` …), parsed by MainActivity in debug builds only. Release always passes the default.
 */
internal data class ShellLaunch(
    /** A section or page: a rail id (`projects`, `artifacts-library`, …), `settings`, `search`, `chats`. */
    val tab: String? = null,
    /** With [tab] `settings`: the Settings page to open on top of the root (`billing`). */
    val settingsPage: String? = null,
    /** Start with the drawer open (iOS `-sidebar`). */
    val sidebar: Boolean = false,
    /** Start in this mode (iOS `-shell-mode`). A legacy [ShellMode.Bots] is read as Home with the Bots rail. */
    val mode: ShellMode? = null,
    /** Open the Bots rail over [mode] (Shell IA 12-04: links that used to open Bots mode pass Home + this). */
    val botsRail: Boolean = false,
    /** Open a sheet on launch: `inbox`, `quick-task`, `continue-cli`. */
    val sheet: String? = null,
    /** The inbox item a link asked for (iOS `allternit://inbox/<id>`). */
    val inboxItem: String? = null,
    /** The kernel approval a link or KERNEL_APPROVAL push asked for (`<runtime_id>/<request_id>`). */
    val kernelApproval: String? = null,
    /** Non-zero for a notification tap (wave I1): a new value re-applies the launch to a workspace already up. */
    val nonce: Long = 0L,
    /** Open this bot's chat in the Bots rail (a widget, tile or shortcut link, wave I2). */
    val botId: String? = null,
    /** Open the main bot's chat (`allternit://call/main`, iOS .callMain). */
    val openMain: Boolean = false,
    /** With [botId]: the exact thread a push named (iOS PushNotificationManager.handleTap → bot thread). */
    val sessionId: String? = null,
    /** A computer_alert push or `allternit://computers/<id>`: open that computer's console detail (iOS DeepLink.computerConsole). */
    val computerId: String? = null,
    val accountApp: String? = null,
    /** With [computerId]: the agent browser run a push named; its screen opens in ACI's Agent view. */
    val runId: String? = null,
    /** A blocked Factory pane's `openUrl` (`/terminal/<id>`, `/factory/sessions/<address>`): Code opens its terminal or its row. */
    val liveUrl: String? = null,
    /** A gift-email link `?allternit_template=<ids>`: Bots opens the template sheet (the first known id is picked). Empty list = gallery. */
    val templateIds: List<String>? = null,
)

/** iOS ModeBarItem raw values and the web rail ids → the drawer row they open. */
private fun launchSection(tab: String): RailRow? {
    val id = when (tab) {
        "artifacts" -> "artifacts-library"
        "automation", "tasks" -> "automation-tasks"
        "agents", "bots" -> "bots"
        else -> tab
    }
    return ShellMode.entries.flatMap { railRows(it) }.firstOrNull { it.id == id }
        ?: when (id) {
            "models" -> RailRow("models", "Models", DesignR.drawable.ph_cpu)
            "connectors" -> RailRow("connectors", "Apps & Extensions", DesignR.drawable.ph_plugs_connected)
            "computers" -> RailRow("computers", "Computers", DesignR.drawable.ph_desktop)
            // Not a rail row any more (web phone 7f6f3cba8); the route opens Catalog > MCP Apps.
            "mcp-apps", "mini-apps" -> RailRow("mcp-apps", "MCP Apps", DesignR.drawable.ph_squares_four)
            else -> null
        }
}

/** What a shell page is called in Customize's third tab. */
private fun lookTitleOf(mode: ShellMode, page: ShellPage): String = when (page) {
    is ShellPage.Section -> page.row.label
    is ShellPage.Project -> "Project"
    is ShellPage.Artifact -> "Artifact"
    ShellPage.Settings -> "Settings"
    ShellPage.AllChats -> "All chats"
    ShellPage.Search -> "Search"
    ShellPage.Home, is ShellPage.Chat -> mode.label
}

/**
 * The Look screen of a shell page, until the page publishes its own (the same rule as allternit-ai ShellApp lookScreenOf).
 * `view:` ids are the web's view types, so a look saved for one view shows on it on every device.
 * Meetings are seen by other people, an artifact is its own page, and Settings and Interpret stay as they are:
 * none of them shows the wallpaper.
 */
private fun lookScreenOf(mode: ShellMode, page: ShellPage, interpreting: Boolean): LookScreen {
    fun view(id: String, opaque: Boolean = false) = LookScreen(LookSurface.Other, "view:$id", opaque = opaque)
    // One Look per Code workspace (web codeBackdropScope).
    fun code(session: AgentSession?): LookScreen {
        val workspace = ((session?.metadata as? kotlinx.serialization.json.JsonObject)?.get("workspaceId") as? kotlinx.serialization.json.JsonPrimitive)
            ?.takeIf { it.isString }?.content
        return LookScreen(LookSurface.Code, "code:${workspace?.takeIf { it.isNotEmpty() } ?: "default"}")
    }
    return when (page) {
        ShellPage.Home, is ShellPage.Chat -> when (mode) {
            ShellMode.Home ->
                if (interpreting && page == ShellPage.Home) view("interpret", opaque = true)
                else LookScreen(LookSurface.Home, "view:home")
            ShellMode.Bots -> LookScreen(LookSurface.Bot, null)
            ShellMode.Code -> code((page as? ShellPage.Chat)?.session)
            ShellMode.Aci -> view("aci-home")
        }
        is ShellPage.Section -> when (val id = page.row.id) {
            "projects" -> LookScreen(LookSurface.Project, null)
            "bots" -> LookScreen(LookSurface.Bot, null)
            "code-automations" -> LookScreen(LookSurface.Code, null)
            "artifacts-library" -> view("library")
            "automation-tasks" -> view("goals-list")
            "connectors" -> view("apps-extensions")
            "models" -> view("model-lab")
            "phones" -> view("computers")
            "cowork" -> view("cowork-tasks")
            "mcp-apps" -> view("mini-apps")
            "meetings", "phone-control", "android-screen", "vendor-connect", "permission-settings" -> view(id, opaque = true)
            else -> view(id)
        }
        is ShellPage.Project -> LookScreen(LookSurface.Project, null)
        is ShellPage.Artifact -> view("artifact", opaque = true)
        ShellPage.Settings -> view("settings", opaque = true)
        ShellPage.AllChats -> view("recents")
        ShellPage.Search -> view("search")
    }
}

/**
 * The StageBackdrop behind a project screen (iOS ProjectDetailView: the project's own look, else
 * the Settings default for bot project homes; "plain" draws nothing over the page colour).
 */
@Composable
private fun ProjectBackdrop(scopeId: String) {
    PublishLookScreen(LookScreen(LookSurface.Project, scopeId))
    if (LocalLookChrome.current.active) return
    val context = LocalContext.current
    val backdrops = remember(context) { StageBackdropStore.get(context) }
    val variant = backdrops.variantFor(BackdropSurface.Project, BackdropScope.project(scopeId))
    if (variant != "plain") StageBackdrop(variant = variant, modifier = Modifier.fillMaxSize())
}

/**
 * Can [r] run a chat now (Harness & Bots 2.0)? A computer must answer (the chat relay), and its
 * `native-sessions/harnesses` row for the runtime's CLI must be present.
 */
private suspend fun runtimeCheck(backend: com.allternit.feature.chat.ChatBackend, r: com.allternit.feature.chat.runtimes.RuntimeEntry): com.allternit.feature.bots.runtimes.RuntimeCheck {
    when (val pick = backend.relay.resolve()) {
        is com.allternit.feature.chat.RelayPick.Computer -> Unit
        com.allternit.feature.chat.RelayPick.NoComputer -> return com.allternit.feature.bots.runtimes.RuntimeCheck.NoComputer
        com.allternit.feature.chat.RelayPick.Unreachable -> return com.allternit.feature.bots.runtimes.RuntimeCheck.Unreachable
        is com.allternit.feature.chat.RelayPick.Failed ->
            return if (pick.gate) com.allternit.feature.bots.runtimes.RuntimeCheck.NoComputer else com.allternit.feature.bots.runtimes.RuntimeCheck.Failed(pick.message)
    }
    val ids = (setOfNotNull(r.legacyHarness, r.tool, r.tool?.removeSuffix("-cli"), r.id) + r.aliases + r.toolAliases).map { it.lowercase() }.toSet()
    return when (val h = NativeSessionsClient.harnesses()) {
        is com.allternit.core.api.ApiResult.Ok ->
            if (h.value.any { it.present && it.id.lowercase() in ids }) com.allternit.feature.bots.runtimes.RuntimeCheck.Ready
            else com.allternit.feature.bots.runtimes.RuntimeCheck.NotInstalled("your computer")
        else -> com.allternit.feature.bots.runtimes.RuntimeCheck.Failed(NativeSessionsClient.friendly(h))
    }
}


/**
 * ACI home's Next task widget and Automation Tasks key line (Shell IA 12-04 A5, web useNextTask): the soonest future
 * `next_run_at` among routines that are not paused, and the next three as "name · when".
 */
/**
 * ACI home's live key line for a view whose screen lives in another module (A5 gap a; web aciKeyLine): the count or the
 * empty words, read from the same client that view's screen uses. Null for any other view.
 */
private suspend fun aciKeyLine(id: String, signedIn: Boolean, context: android.content.Context): String? {
    fun plural(n: Int, one: String, many: String = one + "s") = "$n ${if (n == 1) one else many}"
    return when (id) {
        "projects" -> {
            if (!signedIn) return "Sign in to see your projects"
            val store = com.allternit.feature.projects.ProjectsLibraryStore(context)
            store.load()
            val n = store.projects.count { !it.isArchived }
            when {
                n > 0 -> plural(n, "project")
                store.failures.isNotEmpty() -> "Couldn’t load projects"
                store.noComputer -> "Connect a computer to see projects"
                else -> "No projects yet"
            }
        }
        "artifacts" -> {
            if (!signedIn) return "Sign in to see your artifacts"
            val total = com.allternit.feature.artifacts.ArtifactsV2Client.counts("all")?.total ?: return "Couldn’t load artifacts"
            if (total == 0) "Nothing made yet" else plural(total, "artifact")
        }
        "catalog" -> {
            if (!signedIn) return "Sign in to browse the Catalog"
            // The Catalog's "yours" list (CustomizeRoot reads `connectors`).
            when (val r = com.allternit.feature.artifacts.LibraryNet.get("connectors")) {
                is com.allternit.core.api.ApiResult.Ok -> r.value.listUnder("connectors", "items").size.let { if (it == 0) "Nothing installed yet" else "$it installed" }
                else -> "Couldn’t load the Catalog"
            }
        }
        "freeweights" -> when (val r = com.allternit.feature.models.FreeweightsApi.catalog()) {
            is com.allternit.feature.models.FwLoad.Live -> if (r.value.isEmpty()) "No models yet" else plural(r.value.size, "model")
            is com.allternit.feature.models.FwLoad.Down -> "Freeweights isn’t answering"
        }
        "meetings" -> {
            if (!signedIn) return "Sign in to see your meetings"
            runCatching { com.allternit.feature.meetings.MeetingsClient.list("upcoming") }.fold(
                { list -> if (list.isEmpty()) "No upcoming meetings" else "${list.size} upcoming" },
                { "Couldn’t load meetings" },
            )
        }
        else -> null
    }
}

private suspend fun aciNextTask(backend: com.allternit.feature.chat.ChatBackend): com.allternit.feature.computer.AciNextTask {
    val api = com.allternit.feature.automation.AutomationApi(backend)
    return when (val r = api.routines()) {
        is com.allternit.feature.automation.AResult.Ok -> {
            val now = System.currentTimeMillis()
            val upcoming = r.value
                .filter { it.status.lowercase() !in setOf("paused", "disabled", "inactive", "archived", "completed") }
                .mapNotNull { t -> com.allternit.feature.artifacts.parseTime(t.nextRunAt).takeIf { it > now }?.let { t to it } }
                .sortedBy { it.second }
                .take(3)
            val label = { t: com.allternit.feature.automation.AutoTask -> com.allternit.feature.automation.CronWords.nextLabel(t.nextRunAt).orEmpty() }
            val next = upcoming.firstOrNull()?.first
            com.allternit.feature.computer.AciNextTask.Ready(
                nextName = next?.name,
                nextWhen = next?.let(label)?.ifEmpty { null },
                upcoming = upcoming.map { (t, _) -> "${t.name} · ${label(t)}" },
            )
        }
        com.allternit.feature.automation.AResult.NoComputer -> com.allternit.feature.computer.AciNextTask.Unavailable("Connect a computer to see your scheduled tasks.")
        is com.allternit.feature.automation.AResult.Failed -> com.allternit.feature.computer.AciNextTask.Unavailable("Couldn’t load tasks. Open Automation Tasks to retry.")
    }
}
