package com.allternit.feature.computer

import com.allternit.feature.artifacts.loadListGrid
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import android.widget.Toast
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.foundation.relocation.bringIntoViewRequester
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.Haptics
import com.allternit.core.design.ProvideDockScroll
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.rfb.ComputerDriveScreen
import com.allternit.core.rfb.ComputerRecord
import com.allternit.core.rfb.ComputerRoute
import com.allternit.core.rfb.ComputersApi
import com.allternit.core.rfb.DriveTopBar
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.time.Instant
import java.util.Date

/**
 * ACI › Computers (iOS ACIComputersPane, AciScreen.tsx `ComputersPane`): Add a computer (the pairing
 * steps), View a computer's screen, the paired computers, linked phones, cloud computer backups and
 * workflows. A computer opens its live desktop (a computer opens its detail with Desktop and Files, as iOS does).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciComputersPane(host: AciHost, devices: List<AciDevice>?, onRefresh: suspend () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var pairOpen by remember { mutableStateOf(false) }
    /** Add a computer sheet (A6): null = closed, else the Quick connect text. */
    var addText by remember { mutableStateOf<String?>(null) }
    /** Bumped after the sheet saves a host, so the console re-reads its list (and the saved SSH servers, O5). */
    var consoleReload by remember { mutableIntStateOf(0) }
    val sshApi = remember(host.backend) { SshAddApi(host.backend) }
    var pickerOpen by remember { mutableStateOf(false) }
    var openComputer by remember { mutableStateOf<ComputerRecord?>(null) }
    var detail by remember { mutableStateOf<AciDevice?>(null) }
    var browserComputerOpen by remember { mutableStateOf(false) }
    /** Control (D1): the full Control screen, and the Ask sheet a refused Take control opens (403 ask_required). */
    var controlOpen by remember { mutableStateOf(false) }
    var askFor by remember { mutableStateOf<Pair<ComputerRecord, ComputerRoute>?>(null) }
    /** Ask to control from a computer's detail (its Control card): (computer id, name). */
    var askTarget by remember { mutableStateOf<Pair<String, String>?>(null) }
    val controlRequests = if (host.signedIn) rememberControlRequests() else null
    var refreshing by remember { mutableStateOf(false) }
    // Account flag `computers_console` (iOS AccountFlagsClient): off = today's screen, unchanged.
    var consoleOn by remember { mutableStateOf(host.signedIn) }
    LaunchedEffect(host.signedIn) { consoleOn = host.signedIn && AciApi.consoleFlag() }
    val workflowRuntime = devices?.firstOrNull { it.isOnline } ?: devices?.firstOrNull()

    suspend fun openDesktop(device: AciDevice) {
        val computers = (ComputersApi.list() as? ComputersApi.Result.Ok)?.value.orEmpty()
        val match = computers.firstOrNull { it.id == device.id }
            ?: computers.firstOrNull { it.name == device.displayName || (it.host != null && it.host == device.hostname) }
        if (match != null) openComputer = match else pickerOpen = true
    }

    var query by remember { mutableStateOf("") }
    var searching by remember { mutableStateOf(false) }
    var filterOpen by remember { mutableStateOf(false) }
    // SPEC batch 2 (Search · Filter · View): List <-> Grid, saved per view.
    val layoutContext = androidx.compose.ui.platform.LocalContext.current
    var layout by remember { mutableStateOf(com.allternit.feature.artifacts.LibraryLayout.load(layoutContext, COMPUTERS_LAYOUT_KEY, com.allternit.feature.artifacts.LibraryLayout.List)) }
    val grid = layout == com.allternit.feature.artifacts.LibraryLayout.Grid
    // D2-10c: with the console on, Grid and Deck show each computer as its screen; List is today's screen.
    val screensMode = consoleOn && layout != com.allternit.feature.artifacts.LibraryLayout.List
    val agentClient = remember(host.backend) { AciAgentClient(host.backend) }
    // Status filter: null = All, true = Online, false = Offline.
    var onlineOnly by remember { mutableStateOf<Boolean?>(null) }
    val shown = devices?.filter { d ->
        (onlineOnly == null || (d.status != "offline") == onlineOnly) &&
            (query.isBlank() || d.displayName.contains(query.trim(), ignoreCase = true) || (d.hostname?.contains(query.trim(), ignoreCase = true) == true))
    }

    // The Agents wall (A2; iOS ACIComputersPane agentsSection): one column of tiles at the top while any agent runs.
    // The one shared store (ComputerAgentsHub): the pane and any chat line each hold a reference; it runs while either is visible.
    val agentsStore = ComputerAgentsHub.store(host.backend)
    DisposableEffect(host.backend, host.signedIn) {
        if (host.signedIn) {
            ComputerAgentsHub.retain(host.backend)
            onDispose { ComputerAgentsHub.release() }
        } else onDispose { }
    }
    val agents = agentsStore.state
    var replayAgent by remember { mutableStateOf<ComputerAgent?>(null) }
    var showEnded by remember { mutableStateOf(false) }
    // The relay can take ~45 s to warm up: say so after a beat instead of flashing it.
    var slowLoad by remember { mutableStateOf(false) }
    LaunchedEffect(agents.loaded) { slowLoad = false; if (!agents.loaded) { delay(1_500); slowLoad = true } }
    val view = LocalView.current
    /**
     * Wake on LAN (D8, contract A4): `POST /computers/:id/wake` through an online computer on the same network. A 409
     * `choose_host` opens the host picker and resends with `via_host_id`; other refusals show under the row.
     */
    val wakeFlow = rememberWakeFlow()
    val wake: (AciDevice) -> Unit = { d ->
        wakeFlow.wake("c:${d.id}", d.displayName) { via -> WakeApi.wakeComputer(controlComputerId(d), via) }
    }
    val stopAllAgents = {
        // LibraryIconButton already plays the tap haptic.
        agentsStore.stopAll { stopped ->
            if (stopped != null) {
                Haptics.perform(view, Haptics.Kind.Success)
                Toast.makeText(layoutContext, "Stopped $stopped agent${if (stopped == 1) "" else "s"}", Toast.LENGTH_SHORT).show()
            } else {
                Haptics.perform(view, Haptics.Kind.Warning)
                Toast.makeText(layoutContext, "Couldn't stop the agents" + (agentsStore.state.error?.let { ". $it" } ?: ""), Toast.LENGTH_LONG).show()
            }
        }
    }

    // Take over on a needs-you tile: the existing take-control call, same as the run view's Take over.
    val takingOver = remember { mutableStateListOf<String>() }
    val takeScope = rememberCoroutineScope()
    val takeOver: (ComputerAgent) -> Unit = { a ->
        val computer = a.computerId
        if (computer != null && a.runId !in takingOver) {
            takingOver += a.runId
            takeScope.launch {
                val ok = runCatching { withContext(Dispatchers.IO) { AciAgentClient(host.backend).takeControl(computer, a.runtimeId ?: computer) } }.getOrDefault(false)
                takingOver -= a.runId
                if (ok) Haptics.perform(view, Haptics.Kind.Success) else Haptics.perform(view, Haptics.Kind.Warning)
                Toast.makeText(layoutContext, if (ok) "You have control. Hand it back from the run view when you are done." else "Couldn't take control", Toast.LENGTH_LONG).show()
            }
        }
    }
    // A chat line's Open: reveal the tile (Recent opens when it ended) and scroll to it. Dropped when the agent is not in the list.
    val focusRunId = AciNav.focusRunId
    LaunchedEffect(focusRunId, agents.agents) {
        val id = focusRunId ?: return@LaunchedEffect
        if (agents.agents.any { it.runId == id && !it.isActive }) showEnded = true
        if (agents.loaded && agents.agents.none { it.runId == id }) AciNav.focusRunId = null
    }

    val scroll = rememberScrollState()
    // G1 + item 9 + item 19: plain Search and Filter icons in the ACI bar; Search drops the field in at the top, Filter
    // holds Status (All, Online, Offline). A picked status sets the dot.
    AciBarActions(
        searching = searching,
        search = { com.allternit.feature.artifacts.LibraryTopSearch(true, query, "Search computers", "aciComputersSearch", onCancel = { query = ""; searching = false }) { query = it } },
    ) {
        // Stop all: instant, no confirm (P5); red, first in the capsule like iOS.
        if (agents.hasActive) {
            com.allternit.feature.artifacts.LibraryIconButton(
                DesignR.drawable.ph_stop_circle, "Stop all agents", "aciAgentsStopAll", tint = AllternitStatic.StatusError,
                iconSize = 24, enabled = !agents.stoppingAll,
            ) { stopAllAgents() }
        }
        com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search computers", "aciComputersSearchButton") { searching = true }
        com.allternit.feature.artifacts.LibraryFilterMenu(
            open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter computers", testTag = "aciComputersFilter",
            dot = onlineOnly != null,
        ) {
            com.allternit.feature.artifacts.LibraryFilterTitle("Status")
            com.allternit.feature.artifacts.LibraryFilterRow("All", DesignR.drawable.ph_squares_four, onlineOnly == null, "aciComputersStatusAll") { onlineOnly = null }
            com.allternit.feature.artifacts.LibraryFilterRow("Online", DesignR.drawable.ph_circle_fill, onlineOnly == true, "aciComputersStatusOnline") { onlineOnly = true }
            com.allternit.feature.artifacts.LibraryFilterRow("Offline", DesignR.drawable.ph_circle, onlineOnly == false, "aciComputersStatusOffline") { onlineOnly = false }
        }
        val saveLayout: (com.allternit.feature.artifacts.LibraryLayout) -> Unit = { layout = it; com.allternit.feature.artifacts.LibraryLayout.save(layoutContext, COMPUTERS_LAYOUT_KEY, it) }
        // The cycling List, Grid, Deck icon behind the console flag; without it the two-layout List, Grid button.
        if (consoleOn) com.allternit.feature.artifacts.LibraryLayoutButton(layout, onPick = saveLayout)
        else com.allternit.feature.artifacts.LibraryListGridButton(
            if (layout == com.allternit.feature.artifacts.LibraryLayout.Deck) com.allternit.feature.artifacts.LibraryLayout.List else layout,
            onPick = saveLayout,
        )
    }
    Box(Modifier.fillMaxSize()) {
    PullToRefreshBox(isRefreshing = refreshing, onRefresh = {
        scope.launch {
            refreshing = true
            onRefresh()
            refreshing = false
        }
    }, modifier = Modifier.fillMaxSize()) {
        AciDockPage("Computers", scroll, Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().verticalScroll(scroll).padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 32.dp).testTag("aciComputers")) {
            // Only the header gets the dock scroll: the console sheets and dialogs below must not dock their own bars.
            ProvideDockScroll(scroll) { AciViewHeader("Computers") }
            if (host.signedIn && (agents.hasActive || agents.ended.isNotEmpty() || (!agents.loaded && slowLoad))) {
                AciAgentsSection(
                    agents, showEnded, { showEnded = !showEnded }, onStop = { agentsStore.stopRun(it.runId) },
                    onReplay = { replayAgent = it }, loadFrame = { agentsStore.frame(it.runId, 480) },
                    onTakeOver = takeOver, takingOver = takingOver, focusRunId = focusRunId, onFocused = { AciNav.focusRunId = null },
                )
            }
            // Control (D1, phone.jsx): requests that wait on you first, then the way into Control.
            controlRequests?.let { ControlRequestsSection(it, devices, Modifier.padding(bottom = 20.dp)) }
            if (host.signedIn) AciWideButton(DesignR.drawable.ph_sliders_horizontal, "Control", "aciOpenControl") { controlOpen = true }
            AciWideButton(DesignR.drawable.ph_desktop, "View a computer's screen", "aciViewScreen") { pickerOpen = true }
            // Termius-style Quick connect (A6): user@host parses live; Connect opens the Add a computer sheet with it.
            if (host.signedIn) AciQuickConnectField { addText = it }
            if (consoleOn && !screensMode) AciConsoleSection(host.restorePoints, savedServers = { sshApi.savedServers() }, reloadKey = consoleReload)
            // A Linux computer that runs in this phone's WebView (CONTRACT section 5.1 label). Signed-in users only.
            if (host.signedIn && BROWSER_COMPUTER_LIVE) {
                AciRoundedCard(Modifier.padding(bottom = 12.dp)) {
                    Column(
                        Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(onClickLabel = "Open Browser computer") { browserComputerOpen = true }
                            .padding(vertical = 16.dp).testTag("aciBrowserComputerRow"),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text("Browser computer", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                        Text("Runs inside this app", color = c.textSecondary, fontSize = 13.sp)
                    }
                }
            }
            when {
                screensMode -> AciComputerScreens(
                    deck = layout == com.allternit.feature.artifacts.LibraryLayout.Deck,
                    client = agentClient,
                    restorePoints = host.restorePoints,
                    savedServers = { sshApi.savedServers() },
                    reloadKey = consoleReload,
                    filter = { cc ->
                        (onlineOnly == null || cc.isOnline == onlineOnly) &&
                            (query.isBlank() || cc.name.contains(query.trim(), ignoreCase = true))
                    },
                    isFiltering = onlineOnly != null || query.isNotBlank(),
                    onAdd = { addText = "" },
                )
                devices == null -> Text("Loading computers…", color = c.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(vertical = 48.dp))
                devices.isEmpty() -> EmptyBox(
                    "No computers paired", "Open Allternit Desktop on a computer signed in to this account, and it shows up here.",
                    art = EmptyArtKind.ConnectScene,
                )
                shown.isNullOrEmpty() -> EmptyBox(
                    "No matching computers", "Try a different search or filter.",
                    Modifier.testTag("aciComputersNoMatch"), art = EmptyArtKind.Search,
                )
                else -> {
                    val deviceRow: @Composable (AciDevice) -> Unit = { d ->
                        val online = d.status != "offline"
                        Column {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(
                                Modifier.weight(1f).heightIn(min = 44.dp).clickable(onClickLabel = "Open ${d.displayName}") { detail = d }
                                    .padding(vertical = 16.dp).testTag("aciComputerRow"),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Text(d.displayName, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                                    Box(Modifier.size(8.dp).clip(CircleShape).background(if (online) AllternitStatic.StatusSuccess else c.textTertiary))
                                    Text(if (online) "Online" else "Offline", color = c.textPrimary, fontSize = 14.sp)
                                }
                                Text(lastSeen(d.lastSeenAt), color = c.textSecondary, fontSize = 13.sp)
                            }
                            // Wake on LAN (D8): offline computers only; the server picks an online computer on the same network.
                            if (!online && host.signedIn) {
                                if (wakeFlow.busy == "c:${d.id}") CircularProgressIndicator(Modifier.padding(horizontal = 18.dp).size(18.dp), strokeWidth = 2.dp)
                                else AciPillButton("Wake", "aciComputerWake", label = "Wake ${d.displayName}") { wake(d) }
                            }
                        }
                        WakeNote(wakeFlow.notes["c:${d.id}"], Modifier.padding(bottom = 10.dp))
                        }
                    }
                    if (grid) com.allternit.feature.artifacts.LibraryTwoColumnGrid(shown) { d -> AciRoundedCard(Modifier.fillMaxHeight()) { deviceRow(d) } }
                    else AciRoundedCard {
                        shown.forEach { d ->
                            deviceRow(d)
                            Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
                        }
                    }
                }
            }
            // Wake-on-LAN devices (contract A4): devices with no agent, woken through a computer in their place.
            if (host.signedIn) AciWakeTargetsSection(wakeFlow, Modifier.padding(top = 24.dp))
            Spacer(Modifier.height(24.dp))
            AciLinkedPhonesSection(host.signedIn, host.openPhoneLive)
            AciCloudBackupsSection(host.signedIn)
            Spacer(Modifier.height(24.dp))
            AciWorkflowsSection(host, workflowRuntime)
            Spacer(Modifier.height(72.dp))
        }
        }
    }
    // Item 8: no composer in ACI, so Add a computer is the dark New pill bottom-right; it hides while the page scrolls down.
    // A6: the pill opens the Add a computer sheet (one field, Found on your network, Import / Pair / Cloud); signed out it
    // shows the pairing steps, since the SSH routes live on a signed-in computer.
    AciNewPill("Add computer", "aciAddComputer", hidden = rememberAciScrollHidden(scroll)) { if (host.signedIn) addText = "" else pairOpen = true }
    }
    replayAgent?.let { a -> AciAgentReplaySheet(a, loadSteps = { agentsStore.steps(it.runId) }, onDismiss = { replayAgent = null }) }
    if (pairOpen) AciPairSetupSheet(host.signedIn, onDismiss = { pairOpen = false }, onPaired = { scope.launch { onRefresh() } })
    addText?.let { initial ->
        AciAddComputerSheet(
            backend = host.backend, initial = initial, onDismiss = { addText = null },
            onSaved = { consoleReload++ },
            onPair = { addText = null; pairOpen = true },
        )
    }
    if (browserComputerOpen) AciBrowserComputerDetail { browserComputerOpen = false }
    if (pickerOpen) AciComputerScreenSheet(host.backend, onDismiss = { pickerOpen = false }, onAskToControl = { comp, on -> askFor = comp to on })
    if (controlOpen) {
        Dialog(onDismissRequest = { controlOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            ControlScreen(devices, onBack = { controlOpen = false; controlRequests?.let { it.reload++ } })
        }
    }
    askFor?.let { (comp, on) -> AciAskControlSheet(comp.id, comp.name, onDismiss = { askFor = null }, on = on) }
    askTarget?.let { (id, name) -> AciAskControlSheet(id, name, onDismiss = { askTarget = null }) }
    WakeHostPicker(wakeFlow)
    detail?.let { d ->
        Dialog(onDismissRequest = { detail = null }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            AciComputerDetail(d, onOpenDesktop = { scope.launch { openDesktop(d) } }, onBack = { detail = null },
                onAskToControl = if (host.signedIn) ({ id: String, name: String -> askTarget = id to name }) else null)
        }
    }
    openComputer?.let { computer ->
        Dialog(onDismissRequest = { openComputer = null }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            ComputerDriveScreen(computer, com.allternit.feature.bots.rememberScreenRelay(host.backend), backTitle = "Computers", onBack = { openComputer = null }, onAskToControl = { comp, on -> askFor = comp to on })
        }
    }
}

/**
 * Agents (iOS ACIComputersPane.agentsSection): "Agents · N running", the paused banner, one column of tiles for
 * running agents, then a collapsed "Recent (N)" group for ended runs.
 */
@Composable
private fun AciAgentsSection(
    s: ComputerAgentsState,
    showEnded: Boolean,
    onToggleEnded: () -> Unit,
    onStop: (ComputerAgent) -> Unit,
    onReplay: (ComputerAgent) -> Unit,
    loadFrame: suspend (ComputerAgent) -> ByteArray?,
    onTakeOver: (ComputerAgent) -> Unit,
    takingOver: List<String>,
    focusRunId: String?,
    onFocused: () -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val ended = s.ended
    @OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
    @Composable fun tile(a: ComputerAgent) = androidx.compose.runtime.key(a.runId) {
        val req = remember { androidx.compose.foundation.relocation.BringIntoViewRequester() }
        val focused = focusRunId == a.runId
        LaunchedEffect(focused) { if (focused) { delay(250); req.bringIntoView(); onFocused() } }
        AciAgentTile(
            a, s.cursors[a.runId], a.runId in s.stopping, onStop = { Haptics.perform(view, Haptics.Kind.Tap); onStop(a) },
            onReplay = { onReplay(a) }, loadFrame = loadFrame, modifier = Modifier.bringIntoViewRequester(req),
            onTakeOver = { onTakeOver(a) }, isTakingOver = a.runId in takingOver,
        )
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 20.dp).testTag("aciAgentsSection"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(Modifier.semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Agents", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            if (s.hasActive) Text("${s.counts.active} running", color = c.textSecondary, fontSize = 13.sp)
            else if (!s.loaded) Text("Checking for running agents…", color = c.textSecondary, fontSize = 13.sp)
        }
        if (s.breaker.isStopped) {
            Text(
                "Paused" + (s.breaker.reason?.let { " · $it" } ?: ""), color = c.textPrimary, fontSize = 13.sp,
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp),
            )
        }
        s.active.forEach { tile(it) }
        if (ended.isNotEmpty()) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(onClickLabel = if (showEnded) "Hide recent agents" else "Show recent agents") { onToggleEnded() }.testTag("aciAgentsRecent"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text("Recent (${ended.size})", color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                Icon(painterResource(if (showEnded) DesignR.drawable.ph_caret_up else DesignR.drawable.ph_caret_down), null, tint = c.textTertiary, modifier = Modifier.size(11.dp))
            }
            if (showEnded) ended.forEach { tile(it) }
        }
    }
}

/** "Last seen Oct 29, 2026, 3:04 PM", or the web's fallback line. */
internal fun lastSeen(raw: String?): String {
    val millis = raw?.let { runCatching { Instant.parse(it).toEpochMilli() }.getOrNull() } ?: return "Last seen time unavailable"
    return "Last seen " + DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(millis))
}

/** "View a computer's screen": any computer (cloud, a bot's, a paired Mac), then its live screen. */
@Composable
internal fun AciComputerScreenSheet(backend: com.allternit.feature.chat.ChatBackend, onDismiss: () -> Unit, onAskToControl: ((ComputerRecord, ComputerRoute) -> Unit)? = null) {
    val c = AllternitTheme.colors
    var computers by remember { mutableStateOf<List<ComputerRecord>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var driving by remember { mutableStateOf<ComputerRecord?>(null) }
    LaunchedEffect(attempt) {
        loading = true
        when (val r = ComputersApi.list()) {
            is ComputersApi.Result.Ok -> { computers = r.value; error = null }
            is ComputersApi.Result.Failed -> error = r.message
        }
        loading = false
    }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val d = driving
        if (d != null) {
            ComputerDriveScreen(d, com.allternit.feature.bots.rememberScreenRelay(backend), backTitle = "Computer", onBack = { driving = null }, onAskToControl = onAskToControl)
        } else {
            Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("aciScreenPicker")) {
                DriveTopBar(backTitle = "Back", title = "Computer", onBack = onDismiss)
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
                    when {
                        loading && computers.isEmpty() -> CircularProgressIndicator(Modifier.padding(32.dp).size(24.dp), strokeWidth = 2.dp)
                        error != null -> FriendlyState(FriendlyStyle.Error, "Couldn't load computers", error.orEmpty(), Modifier.padding(24.dp),
                            actionTitle = "Retry", onAction = { attempt++ }) { Icon(painterResource(DesignR.drawable.ph_warning), null, tint = AllternitStatic.StatusError) }
                        computers.isEmpty() -> FriendlyState(FriendlyStyle.Empty, "No computers yet",
                            "Open Allternit Desktop on a computer signed in to this account, and it shows up here.", Modifier.padding(24.dp),
                            art = EmptyArtKind.ConnectScene) { }
                        else -> Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp)) {
                            Column(Modifier.clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)) {
                                computers.forEachIndexed { i, comp ->
                                    Row(
                                        Modifier.fillMaxWidth().clickable { driving = comp }.padding(horizontal = 16.dp, vertical = 12.dp).testTag("aciScreenRow"),
                                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        Box(Modifier.size(8.dp).clip(CircleShape).background(if (comp.isRunning) AllternitStatic.StatusSuccess else c.textTertiary))
                                        Column(Modifier.weight(1f)) {
                                            Text(comp.name, color = c.textPrimary, fontSize = 15.sp)
                                            Text("${comp.kindLabel} · ${comp.status.replaceFirstChar { it.uppercase() }}", color = c.textSecondary, fontSize = 12.5.sp)
                                        }
                                        Icon(painterResource(DesignR.drawable.ph_arrow_right), null, tint = c.textTertiary, modifier = Modifier.size(14.dp))
                                    }
                                    if (i < computers.lastIndex) Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** LinkedPhonesSection.tsx: phones paired to this account; signed out or none shows the setup line. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AciLinkedPhonesSection(signedIn: Boolean, onOpenLive: ((CloudPhone) -> Unit)? = null) {
    val c = AllternitTheme.colors
    var phones by remember { mutableStateOf<List<CloudPhone>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var callAudioFor by remember { mutableStateOf<CloudPhone?>(null) }
    LaunchedEffect(signedIn, attempt) {
        if (!signedIn) return@LaunchedEffect
        phones = null
        error = null
        when (val r = AciApi.phones()) {
            is AciApi.Result.Ok -> phones = r.value
            is AciApi.Result.Failed -> error = r.message.ifEmpty { "Couldn’t load your phones." }
        }
    }
    if (!signedIn || phones?.isEmpty() == true) {
        AciDashedCard(radius = 12.dp) {
            Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(painterResource(DesignR.drawable.ph_identification_card), null, tint = c.textSecondary, modifier = Modifier.size(26.dp))
                Text("Live phone screens need Allternit Desktop with a phone connected there. Set the phone up from Allternit Desktop, then open it here again.",
                    color = c.textSecondary, fontSize = 14.sp, lineHeight = 19.sp, modifier = Modifier.weight(1f))
            }
        }
        return
    }
    Column(Modifier.fillMaxWidth().testTag("aciPhones")) {
        Text("Phones", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(bottom = 4.dp))
        val list = phones
        when {
            error != null -> Row(Modifier.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(error.orEmpty(), color = AllternitStatic.StatusError, fontSize = 14.sp, modifier = Modifier.weight(1f))
                AciPillButton("Retry", "aciPhonesRetry") { attempt++ }
            }
            list == null -> Text("Loading phones…", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(vertical = 12.dp))
            else -> list.forEach { p ->
                Row(Modifier.fillMaxWidth().then(if (onOpenLive != null && p.isLive && !p.isKeyboard) Modifier.clickable { onOpenLive(p) }.testTag("aciPhoneOpen") else Modifier), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).heightIn(min = 44.dp).padding(vertical = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(p.name, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            Box(Modifier.size(8.dp).clip(CircleShape).background(if (p.isLive) AllternitStatic.StatusSuccess else c.textTertiary))
                            Text(
                                when {
                                    p.isAndroidApp -> if (p.online) (if (p.canTap == true) "Screen and taps" else "Screen only") else "Phone app offline"
                                    p.isKeyboard -> p.keyboardLabel
                                    p.isAppPhone -> if (p.healthyTapRoute) "Screen and taps" else "Screen"
                                    p.online -> "Online"
                                    else -> "Desktop offline"
                                },
                                color = c.textPrimary, fontSize = 14.sp,
                            )
                        }
                        val sub = when {
                            p.isAndroidApp && !p.online -> "Open the Allternit app on the phone"
                            p.isKeyboard -> "A Bluetooth keyboard and mouse, not another phone"
                            p.isAppPhone && !p.isLive -> "Open the Allternit app on your iPhone and tap Share screen"
                            p.model.isNotEmpty() -> p.model
                            else -> null
                        }
                        if (sub != null) Text(sub, color = c.textSecondary, fontSize = 13.sp)
                    }
                    // Call audio is the Android cable bridge; a linked iPhone has only its screen.
                    if (!p.isAndroidApp && !p.isIphone) {
                        AciPillButton("Call audio", "aciCallAudio", label = "Call audio for ${p.name}") { callAudioFor = p }
                        Spacer(Modifier.width(8.dp))
                    }
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
            }
        }
    }
    callAudioFor?.let { p ->
        ModalBottomSheet(onDismissRequest = { callAudioFor = null }, containerColor = c.bgPanel) {
            Column(Modifier.padding(20.dp).testTag("aciCallAudioSheet"), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text("Call audio · ${p.name}", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                val answers = when {
                    p.callBridgeEnabled == null -> "Shown in Allternit Desktop"
                    p.callBridgeEnabled == false -> "Off"
                    !p.callBridgeBot.isNullOrEmpty() -> "On · ${p.callBridgeBot}"
                    else -> "On"
                }
                Row {
                    Text("Bot answers calls", color = c.textTertiary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                    Text(answers, color = c.textPrimary, fontSize = 14.sp)
                }
                Text("Changing it needs Allternit Desktop on the Mac the phone is wired to, because the audio devices are on that Mac.", color = c.textSecondary, fontSize = 14.sp)
                Spacer(Modifier.height(16.dp))
            }
        }
    }
}

/** CloudComputerBackups: hidden until the account has a cloud computer. */
@Composable
private fun AciCloudBackupsSection(signedIn: Boolean) {
    val c = AllternitTheme.colors
    var computers by remember { mutableStateOf<List<CloudComputerSummary>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(signedIn) {
        if (!signedIn) return@LaunchedEffect
        when (val r = AciApi.cloudComputers()) {
            is AciApi.Result.Ok -> computers = r.value
            is AciApi.Result.Failed -> error = r.message
        }
    }
    if (error == null && computers.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(top = 24.dp).testTag("aciBackups"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
        Text("Restore points and backups", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        Text("Your cloud computer is also backed up off-site every night, encrypted.", color = c.textTertiary, fontSize = 12.sp)
        if (error != null) {
            Text(error.orEmpty(), color = AllternitStatic.StatusError, fontSize = 12.sp)
        } else computers.forEach { comp ->
            Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Text(comp.label, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                Text(comp.status.replaceFirstChar { it.uppercase() }, color = c.textTertiary, fontSize = 12.sp)
            }
        }
    }
}

/** FabricWorkflowsPanel on the phone: compiled workflow specs on a paired computer, or why there are none. */
@Composable
private fun AciWorkflowsSection(host: AciHost, runtime: AciDevice?) {
    val c = AllternitTheme.colors
    var specs by remember { mutableStateOf<List<WorkflowSpec>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(runtime?.id, attempt) {
        if (runtime == null) { loading = false; return@LaunchedEffect }
        loading = true
        error = null
        when (val r = AciApi.workflowSpecs(host.backend)) {
            is AciApi.Result.Ok -> specs = r.value
            is AciApi.Result.Failed -> { specs = emptyList(); error = r.message.ifEmpty { "Could not load workflow specs." } }
        }
        loading = false
    }
    Column(Modifier.fillMaxWidth().border(1.dp, c.borderStrong, RoundedCornerShape(8.dp)).padding(16.dp).testTag("aciWorkflows"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("WORKFLOWS (RECORD → TEACH → BATCH → VERIFY)", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.4.sp)
        if (runtime == null) {
            Text("Workflows run on a paired computer running Allternit Desktop.", color = c.textSecondary, fontSize = 12.sp)
            return@Column
        }
        Text("On ${runtime.displayName}", color = c.textTertiary, fontSize = 11.sp)
        Column(Modifier.fillMaxWidth().border(1.dp, c.borderStrong, RoundedCornerShape(4.dp))) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("WORKFLOW SPECS", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.4.sp, modifier = Modifier.weight(1f))
                Text("↻", color = c.textTertiary, fontSize = 15.sp, modifier = Modifier.clip(CircleShape).clickable(onClickLabel = "Refresh workflow specs") { attempt++ }.padding(8.dp))
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderStrong))
            Column(Modifier.padding(12.dp)) {
                when {
                    loading -> Text("Loading…", color = c.textTertiary, fontSize = 12.sp)
                    error != null -> Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(error.orEmpty(), color = c.textSecondary, fontSize = 12.sp)
                        Text("Try again", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clip(CircleShape).background(c.bgPanel).border(1.dp, c.borderSubtle, CircleShape)
                                .clickable { attempt++ }.padding(horizontal = 14.dp, vertical = 7.dp).testTag("aciWorkflowsRetry"))
                    }
                    specs.isEmpty() -> Text("No compiled workflow specs on the gateway yet. Compile a recording first (POST /v1/browser-skills/from-recording).", color = c.textTertiary, fontSize = 12.sp)
                    else -> specs.forEach { s ->
                        Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(s.title ?: s.skillId, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.weight(1f))
                            if (s.hasNetworkTrace == true) Icon(painterResource(DesignR.drawable.ph_seal_check), "Has NetworkTrace", tint = AllternitStatic.StatusSuccess, modifier = Modifier.size(12.dp))
                            else Text("NO TRACE", color = c.textTertiary, fontSize = 10.sp, letterSpacing = 0.6.sp)
                        }
                        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
                    }
                }
            }
        }
    }
}

private const val COMPUTERS_LAYOUT_KEY = "allternit-overview-layout:phone:aci-computers"

/** "For how long" (ControlDuration): 15 min, 30 min, 1 hour, 2 hours. */
private val ASK_DURATIONS = listOf("15 min" to 900L, "30 min" to 1800L, "1 hour" to 3600L, "2 hours" to 7200L)

/**
 * Ask to control (desktop.jsx AskSheet, iOS ACIComputerDetailView Ask): why, for how long, what you can do, shared control.
 * `POST /computers/:id/control/request`; the owner (or a place admin for an org computer) gets Allow / Decline. When they
 * allow, the computer's screen picks up control on its own (its lease poll), so the sheet only says it was sent.
 * [on]: the open screen's computer, when a refused Take control opened this. Null asks through the API origin.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciAskControlSheet(computerId: String, computerName: String, onDismiss: () -> Unit, on: ComputerRoute? = null) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    var reason by remember { mutableStateOf("") }
    var duration by remember { mutableStateOf(1800L) }
    var input by remember { mutableStateOf(true) }
    var terminal by remember { mutableStateOf(false) }
    var files by remember { mutableStateOf(true) }
    var shared by remember { mutableStateOf(true) }
    var sending by remember { mutableStateOf(false) }
    var sent by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scopes = listOfNotNull(
        if (input) com.allternit.core.api.gen.ControlScope.Input else null,
        if (terminal) com.allternit.core.api.gen.ControlScope.Terminal else null,
        if (files) com.allternit.core.api.gen.ControlScope.Files else null,
    )
    val canSend = reason.isNotBlank() && scopes.isNotEmpty() && !sending
    val label = ASK_DURATIONS.firstOrNull { it.second == duration }?.first ?: "30 min"
    fun send() {
        if (!canSend) return
        sending = true
        error = null
        scope.launch {
            val body = com.allternit.core.api.gen.ControlRequestBody(reason = reason.trim(), durationSecs = duration, scopes = scopes, shared = shared)
            val err = ControlApi.ask(computerId, body, on).actionError("ask for control", "Asking for control isn't on your server yet.")
            sending = false
            if (err == null) { sent = true; Haptics.perform(view, Haptics.Kind.Success) } else { error = err; Haptics.perform(view, Haptics.Kind.Warning) }
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 28.dp).testTag("aciAskControlSheet"),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text("Ask to control $computerName", color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            if (sent) {
                Row(
                    Modifier.padding(top = 8.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp).testTag("aciAskSent"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box(Modifier.size(8.dp).clip(CircleShape).background(AllternitStatic.StatusWarning))
                    Text("Request sent. Waiting for an answer. The screen gives you control as soon as it is allowed.", color = c.textSecondary, fontSize = 14.sp)
                }
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { AciPillButton("Done", "aciAskDone") { onDismiss() } }
                return@Column
            }
            Text("Why", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
            androidx.compose.material3.OutlinedTextField(
                value = reason, onValueChange = { reason = it; error = null }, minLines = 2,
                placeholder = { Text("What you want to do on it") },
                modifier = Modifier.fillMaxWidth().testTag("aciAskReason"),
            )
            Text("For how long", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ASK_DURATIONS.forEach { (text, secs) ->
                    val on = secs == duration
                    Box(
                        Modifier.heightIn(min = 36.dp).clip(CircleShape).background(if (on) c.fillNeutral else c.bgPrimary)
                            .border(1.dp, if (on) c.textPrimary else c.borderSubtle, CircleShape)
                            .clickable(onClickLabel = text) { duration = secs }.padding(horizontal = 12.dp).testTag("aciAskFor$secs"),
                        contentAlignment = Alignment.Center,
                    ) { Text(text, color = c.textPrimary, fontSize = 13.sp) }
                }
            }
            Text("What you can do", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
            AskToggle("Mouse and keyboard", input, "aciAskInput") { input = it }
            AskToggle("Terminal", terminal, "aciAskTerminal") { terminal = it }
            AskToggle("Send and get files", files, "aciAskFiles") { files = it }
            AskToggle("Shared control: the owner keeps mouse and keyboard too", shared, "aciAskShared") { shared = it }
            Text(
                "The owner sees your name, role, the time and this reason in the menu bar and on the phone. The session ends after $label or when they tap Stop. It is saved in the activity log.",
                color = c.textSecondary, fontSize = 13.sp,
                modifier = Modifier.padding(top = 8.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp),
            )
            error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.testTag("aciAskError")) }
            Row(Modifier.padding(top = 8.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                AciPillButton("Cancel", "aciAskCancel") { onDismiss() }
                Box(
                    Modifier.heightIn(min = 44.dp).clip(CircleShape).background(if (canSend) c.accentPrimary else c.fillNeutral)
                        .clickable(enabled = canSend, onClickLabel = "Send request") { send() }.padding(horizontal = 18.dp).testTag("aciAskSend"),
                    contentAlignment = Alignment.Center,
                ) {
                    if (sending) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.onAccent)
                    else Text("Send request", color = if (canSend) c.onAccent else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
private fun AskToggle(title: String, on: Boolean, tag: String, onChange: (Boolean) -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(onClickLabel = title) { onChange(!on) }.testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
        androidx.compose.material3.Switch(
            checked = on, onCheckedChange = null,
            colors = androidx.compose.material3.SwitchDefaults.colors(checkedTrackColor = c.textPrimary, checkedThumbColor = c.bgPrimary),
        )
    }
}
