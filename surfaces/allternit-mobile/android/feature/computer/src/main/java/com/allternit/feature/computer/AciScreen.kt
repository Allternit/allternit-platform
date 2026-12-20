package com.allternit.feature.computer

import com.allternit.core.design.AllternitSerif
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.zIndex
import com.allternit.core.design.DockSpec
import com.allternit.core.design.rememberDockOffset
import com.allternit.core.design.LocalDockOffset
import com.allternit.core.design.PixelWordmark
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import kotlinx.coroutines.launch
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.dockTrailAnchor
import com.allternit.feature.chat.ChatBackend
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.navigationBars
import com.allternit.feature.artifacts.LibraryNewPill

/** What the shell hands ACI mode (iOS ACITabView's bindings). */
data class AciHost(
    val signedIn: Boolean,
    val backend: ChatBackend,
    val menuButton: @Composable () -> Unit,
    val openSignIn: () -> Unit,
    val composerControls: @Composable (sessionOpen: Boolean, onNew: () -> Unit) -> Unit = { _, _ -> },
    /** Opens a linked phone's live view (iOS ACIComputersPane fullScreenCover PhoneLiveView); wave F4a. */
    val openPhoneLive: ((CloudPhone) -> Unit)? = null,
    /** The existing cloud restore points page (feature:settings), opened from the console Backups tab. */
    val restorePoints: (@Composable (onDone: () -> Unit) -> Unit)? = null,
    /** ACI home's screens, data and navigation from the shell (Shell IA 12-04 A5); null shows ACI home without them. */
    val home: AciHomeHost? = null,
)

private sealed interface AciDestination {
    data object Landing : AciDestination
    data class Browser(val url: String) : AciDestination
    data class Agent(val goal: String, val computerId: String? = null, val runId: String? = null) : AciDestination
}

/**
 * ACI mode (iOS ACITabView, the web phone's AciScreen.tsx). With [showHome] (ACI mode's own page) the default view is
 * ACI home (AciHome.kt: widgets and every view as live cards); Back from Browser, Computers or Extensions returns to
 * it. Otherwise (a pushed Computers / Extensions / Teach page) Home stands for the browser landing. Agent is the
 * "Computer the agent uses" picker over the browser landing, the in-app browser or a live agent run; Computers lists
 * paired computers, phones, backups and workflows. The Pair suggestion sits on top until dismissed once.
 */
@Composable
fun AciRoot(host: AciHost, showHome: Boolean = false) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var destination by remember { mutableStateOf<AciDestination>(AciDestination.Landing) }
    var devices by remember { mutableStateOf<List<AciDevice>?>(null) }
    var pairSeen by remember { mutableStateOf(AciOnceNudge.seen(context, "pair-computer")) }
    var teachSeen by remember { mutableStateOf(AciOnceNudge.seen(context, "teach")) }
    val tab = AciNav.tab.let { if (it == AciTab.Home && !showHome) AciTab.Agent else it }
    // An `aci.attention` push opens that run's screen, not the console.
    AciNav.pendingRun?.let { (computer, run) ->
        LaunchedEffect(computer, run) {
            destination = AciDestination.Agent("", computer, run)
            AciNav.pendingRun = null
        }
    }
    val landing = destination == AciDestination.Landing
    // The mode switch (AciNav.goHome) clears an open browser or run back to the landing.
    val seenHome = remember { AciNav.homeNonce }
    LaunchedEffect(AciNav.homeNonce) { if (AciNav.homeNonce != seenHome) destination = AciDestination.Landing }
    LaunchedEffect(host.signedIn) {
        devices = if (host.signedIn) (AciApi.devices() as? AciApi.Result.Ok)?.value.orEmpty() else emptyList()
    }
    val showPair = devices?.isEmpty() == true && !pairSeen && (tab == AciTab.Agent || tab == AciTab.Computers)
    // Back from a view opened on ACI home (the browser landing, Computers, Extensions) goes to ACI home. An open
    // browser or run registers its own Back after this one, so it still goes back inside itself first.
    androidx.activity.compose.BackHandler(enabled = showHome && tab != AciTab.Home && (tab != AciTab.Agent || landing)) { AciNav.goHome() }

    // The ☰'s trailing edge in dp from the screen's leading edge (LocalAciMenuEnd); null while the row is hidden.
    var menuEnd by remember { mutableStateOf<Float?>(null) }
    val density = LocalDensity.current.density
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val screenWpx = LocalConfiguration.current.screenWidthDp * density
    val bar = remember { AciBar() }
    // The capsule reports its leading edge here (bar.lead) so an ACI page's docked title stops before it (SPEC batch 2).
    CompositionLocalProvider(LocalAciMenuEnd provides menuEnd, LocalAciBar provides bar, com.allternit.core.design.LocalDockLeadState provides bar.lead) {
    if (tab == AciTab.Home) AciHome(host, devices, onRefreshDevices = {
        devices = (AciApi.devices() as? AciApi.Result.Ok)?.value ?: devices
    }) else
    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("aciScreen")) {
        // The browser and a run bring their own top bar.
        if (tab != AciTab.Agent || landing) AciBarRow(bar) { pageTrailing ->
            // SPEC batch 2: the menu, then the ACI wordmark (the word alone) left-aligned, and the white capsule on the
            // right. ACI home: Computers · Pages. The open page (Computers, Extensions) puts its Search / Filter /
            // View icons in the capsule.
            // 10 dp, the shared top bar's left inset (LibraryHeaderRow), so the ☰ sits where it does on every screen.
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                // A1: report the ☰'s trailing edge so AciDockPage titles dock 12 dp after it.
                Box(Modifier.onGloballyPositioned { lc ->
                    val b = lc.boundsInRoot()
                    menuEnd = if (rtl) (screenWpx - b.left) / density else b.right / density
                }) {
                    DisposableEffect(Unit) { onDispose { menuEnd = null } }
                    host.menuButton()
                }
                val home = tab == AciTab.Agent && landing
                if (home) {
                    Box(Modifier.padding(start = 10.dp).semantics(mergeDescendants = true) { heading() }) {
                        PixelWordmark(height = 16.dp, suffix = "ACI", wordOnly = true)
                    }
                }
                Spacer(Modifier.weight(1f))
                com.allternit.feature.artifacts.HeaderCapsule(Modifier.dockTrailAnchor()) {
                    if (home) {
                        val pagesMenu = com.allternit.feature.artifacts.LocalModePageMenu.current
                        com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_desktop, "Computers", "aciComputersButton", iconSize = 20) {
                            pagesMenu?.pages?.firstOrNull { it.id == "computers" }?.onClick?.invoke() ?: AciNav.open(AciTab.Computers)
                        }
                        com.allternit.feature.artifacts.ModePagesButton()
                    } else pageTrailing?.invoke()
                }
            }
        }
        val list = devices.orEmpty()
        if (tab == AciTab.Agent && landing && list.isNotEmpty()) {
            AciTargetPicker(host.backend, list, Modifier.padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 10.dp))
        }
        if (showPair && (tab != AciTab.Agent || landing)) {
            AciNudgeCard(
                hero = AciHero.Pair,
                title = "Pair a computer",
                message = "Connect Allternit Desktop with this account so the computer agent can work on your computer.",
                closeLabel = "Dismiss pairing suggestion",
                actionTitle = "Open Computers",
                onClose = {
                    AciOnceNudge.remember(context, "pair-computer")
                    pairSeen = true
                },
                onAction = {
                    AciOnceNudge.remember(context, "pair-computer")
                    pairSeen = true
                    AciNav.open(AciTab.Computers)
                },
            )
        }
        // iOS ACITabView showTeachNudge: on the Agent landing only, after the pair card, and never with it.
        if (tab == AciTab.Agent && landing && !showPair && !teachSeen && AciNav.teachOpen.not()) {
            AciNudgeCard(
                hero = AciHero.Setup,
                title = "Teach the agent a site",
                message = "It's in the browser bar's ⋮ menu, under Teach. Record a site once in Allternit Desktop and the agent saves the path as a skill it can replay. On your phone you can see what's been taught and import a recording.",
                closeLabel = "Dismiss Teach suggestion",
                actionTitle = "Open Teach",
                onClose = { AciOnceNudge.remember(context, "teach"); teachSeen = true },
                onAction = { AciOnceNudge.remember(context, "teach"); teachSeen = true; AciNav.openTeach() },
            )
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when (tab) {
                AciTab.Agent -> AciBrowserContent(host, destination) { destination = it }
                AciTab.Computers -> AciComputersPane(host, devices, onRefresh = {
                    devices = (AciApi.devices() as? AciApi.Result.Ok)?.value ?: devices
                })
                AciTab.Extensions -> AciExtensionsView()
                AciTab.Home -> Unit // drawn by AciHome above
            }
            // First-visit sheets, once per account (iOS ACITabView firstVisitIntro).
            com.allternit.core.design.AciViewIntroHost(
                when (tab) {
                    AciTab.Agent -> com.allternit.core.design.AciViewIntro.Browser
                    AciTab.Computers -> com.allternit.core.design.AciViewIntro.Computers
                    AciTab.Extensions -> com.allternit.core.design.AciViewIntro.Extensions
                },
                host.signedIn,
            )
        }
        // ACI has no composer, so its mode orb sits at the bottom of the screens under the ACI header
        // (iOS ACITabView): tap shows the four modes, hold opens Shelves. The browser and a run carry it in their bars.
        if (tab != AciTab.Agent || landing) {
            Box(Modifier.fillMaxWidth().navigationBarsPadding().testTag("aciModeOrb")) {
                host.composerControls(false) { destination = AciDestination.Landing }
            }
        }
    }
    }
    // Allternit Live: the centered island and the remote for a run on a paired or cloud computer (or this phone).
    if (host.signedIn) LiveRemote(host, onWatch = { computerId, runId ->
        AciNav.open(AciTab.Agent)
        destination = AciDestination.Agent("", computerId, runId)
    })
    if (AciNav.teachOpen) {
        androidx.compose.ui.window.Dialog(onDismissRequest = { AciNav.teachOpen = false }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            Box(Modifier.fillMaxSize()) {
                AciTeachScreen(host, onRun = { prompt ->
                    AciNav.teachOpen = false
                    AciNav.open(AciTab.Agent)
                    destination = AciDestination.Agent(prompt)
                }, onBack = { AciNav.teachOpen = false })
                com.allternit.core.design.AciViewIntroHost(com.allternit.core.design.AciViewIntro.Teach, host.signedIn)
            }
        }
    }
}

/**
 * "Computer the agent uses" (AciScreen.tsx `targetPicker`): runs go through the relay to the active
 * computer, so picking one pins the relay to it. A tap opens the list as a sheet.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AciTargetPicker(backend: ChatBackend, devices: List<AciDevice>, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    var active by remember { mutableStateOf(backend.relay.selectedRuntimeId ?: backend.relay.activeRuntimeId) }
    val activeName = devices.firstOrNull { it.id == active }?.displayName ?: "Choose a computer"
    Row(
        modifier.fillMaxWidth().height(36.dp).clip(CircleShape).background(c.fillNeutral)
            .clickable(onClickLabel = "Computer the agent uses") { open = true }
            .padding(horizontal = 16.dp).testTag("aciTargetPicker"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(activeName, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, modifier = Modifier.weight(1f))
        Icon(painterResource(DesignR.drawable.ph_arrows_down_up), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
    }
    if (open) {
        ModalBottomSheet(onDismissRequest = { open = false }, containerColor = c.bgPanel) {
            Text("Computer the agent uses", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            devices.forEach { d ->
                Row(
                    Modifier.fillMaxWidth().clickable(enabled = d.isOnline) {
                        backend.relay.selectedRuntimeId = d.id
                        active = d.id
                        open = false
                    }.padding(horizontal = 20.dp, vertical = 14.dp).testTag("aciTarget_${d.id}"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(if (d.isOnline) d.displayName else "${d.displayName} (offline)",
                        color = if (d.isOnline) c.textPrimary else c.textTertiary, fontSize = 16.sp, modifier = Modifier.weight(1f))
                    if (d.id == active) Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.accentPrimary, modifier = Modifier.size(18.dp))
                }
            }
            Spacer(Modifier.height(24.dp))
        }
    }
}

/**
 * The browser landing (BrowserPane.tsx): dotted canvas, the mark, a random title and tagline, the
 * search/URL bar, the "Allternit Computer Agent" toggle and the shortcut tiles with Customize. With
 * the agent on, the bar takes a goal and starts a run.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AciBrowserLanding(onOpen: (String) -> Unit, onRunGoal: (String) -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val shortcuts = remember { AciShortcutsStore(context) }
    val title = remember { TITLES.random() }
    val tagline = remember { TAGLINES.random() }
    var input by remember { mutableStateOf("") }
    var agentActive by remember { mutableStateOf(false) }
    var editMode by remember { mutableStateOf(false) }
    var adding by remember { mutableStateOf(false) }
    var newLabel by remember { mutableStateOf("") }
    var newUrl by remember { mutableStateOf("") }
    var newIcon by remember { mutableStateOf("") }
    fun submit() {
        val value = input.trim()
        if (value.isEmpty()) return
        if (agentActive) onRunGoal(value) else onOpen(AciWebInput.resolve(value))
        input = ""
    }
    Box(Modifier.fillMaxSize()) {
        val dot = c.textPrimary.copy(alpha = 0.18f)
        Canvas(Modifier.fillMaxSize()) {
            var y = 11.dp.toPx()
            val step = 22.dp.toPx()
            while (y < size.height) {
                var x = 11.dp.toPx()
                while (x < size.width) {
                    drawCircle(dot, radius = 1.dp.toPx(), center = Offset(x, y))
                    x += step
                }
                y += step
            }
        }
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 48.dp).testTag("aciLanding"),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Column(Modifier.widthIn(max = 560.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(title, color = c.textPrimary, fontSize = 32.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center, modifier = Modifier.padding(bottom = 8.dp))
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.padding(bottom = 32.dp)) {
                    Box(Modifier.width(32.dp).height(1.dp).background(c.borderStrong))
                    Text(tagline.uppercase(), color = c.textSecondary, fontSize = 14.sp, letterSpacing = 1.1.sp, maxLines = 1)
                    Box(Modifier.width(32.dp).height(1.dp).background(c.borderStrong))
                }
                // The search/URL form: 56 dp neutral field, accent button.
                Row(
                    Modifier.fillMaxWidth().height(56.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                        .border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(start = 24.dp, end = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(Modifier.weight(1f)) {
                        if (input.isEmpty()) Text(if (agentActive) "Describe a task for the Computer Agent…" else "Search the web or enter a URL…",
                            color = c.textTertiary, fontSize = 18.sp, maxLines = 1)
                        BasicTextField(
                            value = input, onValueChange = { input = it }, singleLine = true,
                            textStyle = TextStyle(color = c.textPrimary, fontSize = 18.sp),
                            cursorBrush = SolidColor(c.textPrimary),
                            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = if (agentActive) KeyboardType.Text else KeyboardType.Uri, imeAction = ImeAction.Go),
                            keyboardActions = KeyboardActions(onGo = { submit() }),
                            modifier = Modifier.fillMaxWidth().testTag("aciSearchField"),
                        )
                    }
                    Box(
                        Modifier.size(36.dp).clip(RoundedCornerShape(8.dp)).background(c.accentPrimary)
                            .clickable(onClickLabel = if (agentActive) "Start agent run" else "Search") { submit() }.testTag("aciSearchGo"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(if (agentActive) DesignR.drawable.ph_play_fill else DesignR.drawable.ph_magnifying_glass), null, tint = c.onAccent, modifier = Modifier.size(18.dp))
                    }
                }
                Spacer(Modifier.height(24.dp))
                Row(
                    Modifier.clip(CircleShape).background(if (agentActive) c.borderStrong else c.fillNeutral)
                        .border(1.dp, c.borderSubtle, CircleShape).clickable { agentActive = !agentActive }
                        .padding(horizontal = 14.dp, vertical = 6.dp).testTag("aciAgentToggle"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_puzzle_piece), null, tint = if (agentActive) c.textPrimary else c.textSecondary, modifier = Modifier.size(12.dp))
                    Text("Allternit Computer Agent: ${if (agentActive) "Active" else "Off"}", color = if (agentActive) c.textPrimary else c.textSecondary, fontSize = 12.sp)
                }
                Spacer(Modifier.height(32.dp))
                Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.End) {
                    Text(if (editMode) "Done" else "Customize", color = if (editMode) c.textPrimary else c.textSecondary, fontSize = 12.sp,
                        textDecoration = TextDecoration.Underline, modifier = Modifier.clickable { editMode = !editMode }.padding(4.dp).testTag("aciCustomize"))
                }
                FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp), maxItemsInEachRow = 4) {
                    val tileMod = Modifier.weight(1f)
                    shortcuts.items.forEach { item ->
                        Box(tileMod) {
                            Column(
                                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))
                                    .clickable { if (!editMode) onOpen(item.url) }.padding(vertical = 16.dp, horizontal = 6.dp).testTag("aciShortcut_${item.id}"),
                                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Box(Modifier.size(48.dp).clip(CircleShape).background(c.borderSubtle), contentAlignment = Alignment.Center) {
                                    Text(item.icon ?: item.label.take(1), fontSize = 22.sp, color = c.textSecondary)
                                }
                                Text(item.label, color = c.textSecondary, fontSize = 12.sp, maxLines = 1)
                            }
                            if (editMode) {
                                Box(Modifier.align(Alignment.TopEnd)) {
                                    com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_x, "Remove ${item.label}", "shortcutRemove${item.id}", tint = AllternitStatic.StatusError,
                                        localCancellationKey = "shortcut:${com.allternit.feature.artifacts.WorkspaceRuntime.accountKey}:${item.id}") { shortcuts.remove(item.id) }
                                }
                            }
                        }
                    }
                    if (adding) {
                        Column(
                            tileMod.clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            SmallField("Label", newLabel) { newLabel = it }
                            SmallField("URL", newUrl, url = true) { newUrl = it }
                            SmallField("Emoji", newIcon) { newIcon = it }
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text("Save", color = c.onAccent, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center,
                                    modifier = Modifier.weight(1f).clip(RoundedCornerShape(6.dp)).background(c.accentPrimary).clickable {
                                        val label = newLabel.trim()
                                        var url = newUrl.trim()
                                        if (label.isNotEmpty() && url.isNotEmpty()) {
                                            if (!url.lowercase().startsWith("http://") && !url.lowercase().startsWith("https://")) url = "https://$url"
                                            shortcuts.add(label, url, newIcon)
                                            newLabel = ""; newUrl = ""; newIcon = ""; adding = false
                                        }
                                    }.padding(vertical = 5.dp).testTag("aciShortcutSave"))
                                Text("Cancel", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.clickable { adding = false }.padding(6.dp))
                            }
                        }
                    } else {
                        Column(
                            tileMod.dashedBorder(c.borderSubtle, 12.dp).clickable { adding = true }.padding(vertical = 16.dp).testTag("aciShortcutAdd"),
                            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Box(Modifier.height(48.dp), contentAlignment = Alignment.Center) {
                                Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textTertiary, modifier = Modifier.size(18.dp))
                            }
                            Text("Add", color = c.textTertiary, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SmallField(placeholder: String, value: String, url: Boolean = false, onChange: (String) -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth().height(26.dp).clip(RoundedCornerShape(6.dp)).background(c.bgPanel).border(1.dp, c.borderSubtle, RoundedCornerShape(6.dp)).padding(horizontal = 8.dp),
        contentAlignment = Alignment.CenterStart) {
        if (value.isEmpty()) Text(placeholder, color = c.textTertiary, fontSize = 12.sp)
        BasicTextField(value, onChange, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 12.sp), cursorBrush = SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = if (url) KeyboardType.Uri else KeyboardType.Text),
            modifier = Modifier.fillMaxWidth().testTag("aciShortcut$placeholder"))
    }
}

private val TITLES = listOf("Navigator's Deck", "Browse & Build", "The Web Layer", "Allternit Explorer", "Portal Online", "Web Surface")
private val TAGLINES = listOf("AI-Powered Browsing", "Navigate with Intelligence", "Your Web, Amplified", "Explore Fearlessly", "Browse. Automate. Build.")

// MARK: - Chrome shared by the ACI views (iOS ACIPhoneChrome)

/**
 * A page whose [title] is the standard docking block title (same as Projects and Artifacts): drawn once over the
 * whole page, driven by [scroll]. The page's [AciViewHeader] only reserves the space the resting title occupies.
 * The ACI pane starts below the screen's menu row, so the title is pinned to the screen origin ([AciDockOverlay]):
 * it docks into the top bar at [DockSpec.BAR_CENTER] like Settings, not 72 dp lower inside the pane.
 */
@Composable
internal fun AciDockPage(title: String, scroll: ScrollState, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val offset = rememberDockOffset(scroll)
    Box(modifier) {
        content()
        // A1: the bar it docks into is the ACI menu row, outside any ProvideDockScroll, so no anchor reaches it:
        // start 12 dp after the measured ☰ (LocalAciMenuEnd), else 16 dp.
        // N1: a page's ProvideDockScroll gives its own lead state, which the ACI capsule never reports to; read the
        // bar's, so the docked title stops 8 dp before the capsule (shrinks, then truncates) instead of running under it.
        val barLead = LocalAciBar.current?.lead
        CompositionLocalProvider(com.allternit.core.design.LocalDockLeadState provides (barLead ?: com.allternit.core.design.LocalDockLeadState.current)) {
            AciDockOverlay(
                title, offset, counterScroll = false, titleTop = { y -> (y + DockSpec.TOP).dp }, barCenter = { DockSpec.BAR_CENTER.dp },
                dockStart = aciMenuDockStart(),
            )
        }
    }
}

/**
 * The ACI bar's page slot (items 8, 9, 19): the open page puts its plain Search / Filter icons on the right of the ☰ row
 * and, while searching, the top search field in place of the row ([AciBarActions]). Null when the page adds nothing.
 */
internal class AciBar {
    var slot by mutableStateOf<AciBarSlot?>(null)
    /** The ACI bar's dock lead state: the capsule reports its edges here ([dockTrailAnchor]). */
    val lead = com.allternit.core.design.DockLeadState()
}

internal class AciBarSlot(
    val searching: androidx.compose.runtime.State<Boolean>,
    val search: androidx.compose.runtime.State<@Composable () -> Unit>,
    val trailing: androidx.compose.runtime.State<@Composable () -> Unit>,
)

internal val LocalAciBar = androidx.compose.runtime.staticCompositionLocalOf<AciBar?> { null }

/**
 * The row or, while the page searches, its top search. Its own restart scope: a page recomposing updates the slot's
 * states, which recomposes only this, never the page again.
 */
@Composable
private fun AciBarRow(bar: AciBar, row: @Composable (pageTrailing: (@Composable () -> Unit)?) -> Unit) {
    val slot = bar.slot
    if (slot != null && slot.searching.value) { slot.search.value(); return }
    val pageTrailing: (@Composable () -> Unit)? = if (slot == null) null else ({ slot.trailing.value() })
    row(pageTrailing)
}

/** Called by an ACI page: [trailing] goes on the right of the ACI bar, [search] replaces the bar while [searching]. */
@Composable
internal fun AciBarActions(searching: Boolean, search: @Composable () -> Unit, trailing: @Composable () -> Unit) {
    val bar = LocalAciBar.current ?: return
    val on = androidx.compose.runtime.rememberUpdatedState(searching)
    val s = androidx.compose.runtime.rememberUpdatedState(search)
    val t = androidx.compose.runtime.rememberUpdatedState(trailing)
    DisposableEffect(bar) {
        val slot = AciBarSlot(on, s, t)
        bar.slot = slot
        onDispose { if (bar.slot === slot) bar.slot = null }
    }
}

/** True while [scroll] moves down, false on scroll up (drives an ACI page's New pill). */
@Composable
internal fun rememberAciScrollHidden(scroll: ScrollState): Boolean {
    var hidden by remember { mutableStateOf(false) }
    LaunchedEffect(scroll) {
        var last = 0
        androidx.compose.runtime.snapshotFlow { scroll.value }.collect { p ->
            if (p > last + 8) hidden = true else if (p < last - 8) hidden = false
            last = p
        }
    }
    return hidden
}

/**
 * The dark "+ New ..." pill bottom-right of an ACI page (item 8). The ACI orb row under the page already clears the
 * navigation bar, so the pill does not pad for it again. Item 50: the pill is centred on the orb, which sits in that row
 * below the page (ComposerOrbs: the 41dp orb over an 8dp bottom pad), so the orb's centre is half the orb below the
 * page's bottom edge and the pill reaches down into the row's empty right side. Nothing between here and the window
 * clips, so it stays tappable.
 */
@Composable
internal fun AciNewPill(label: String, testTag: String, hidden: Boolean, onClick: () -> Unit) {
    Box(Modifier.fillMaxSize().consumeWindowInsets(WindowInsets.navigationBars)) {
        LibraryNewPill(label, testTag, hidden = hidden, orbCenter = (-20.5).dp, onClick = onClick)
    }
}

@Composable
internal fun AciViewHeader(title: String, subtitle: String? = null, bottom: Dp = 24.dp) {
    val c = AllternitTheme.colors
    val dock = LocalDockOffset.current
    if (dock != null) {
        // The title itself is drawn by AciDockPage's DockingBlockTitle; reserve its resting space here.
        Column(Modifier.fillMaxWidth().padding(bottom = bottom).semantics { heading() }) {
            Spacer(Modifier.height((DockSpec.TOP + DockSpec.LG + 8f).dp).fillMaxWidth().clearAndSetSemantics { contentDescription = title })
            if (subtitle != null) Text(subtitle, color = c.textSecondary, fontSize = 14.sp)
        }
        return
    }
    Column(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = bottom), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(title, color = c.textPrimary, fontSize = 30.sp, fontFamily = AllternitSerif, fontWeight = FontWeight.Medium, letterSpacing = (-0.3).sp)
        if (subtitle != null) Text(subtitle, color = c.textSecondary, fontSize = 14.sp)
    }
}

@Composable
internal fun AciWideButton(icon: Int, title: String, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.padding(bottom = 12.dp).fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).clickable { onClick() }.testTag(testTag),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
        Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
internal fun AciPillButton(title: String, testTag: String, label: String? = null, onClick: () -> Unit) {
    if (title.startsWith("Yes, delete", true)) { com.allternit.core.design.RecordDeleteAction(label ?: title, testTag, onCommit = onClick); return }
    if (title.startsWith("Yes, remove", true) || title == "Remove") {
        com.allternit.core.design.HoldButton("Hold to ${label ?: title.lowercase()} · can't undo", testTag, danger = true, onHeld = onClick)
        return
    }
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 44.dp).widthIn(min = 64.dp).clip(CircleShape).background(c.fillNeutral).border(1.dp, c.borderSubtle, CircleShape)
            .clickable(onClickLabel = label ?: title) { onClick() }.padding(horizontal = 18.dp).testTag(testTag),
        contentAlignment = Alignment.Center,
    ) { Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold) }
}

@Composable
internal fun AciPrimaryButton(title: String, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(CircleShape).background(c.accentPrimary).clickable { onClick() }.testTag(testTag), contentAlignment = Alignment.Center) {
        Text(title, color = c.onAccent, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** iOS ACIPromoHero.Kind: pair shows the Matrix mark, setup shows Gizzi. */
internal enum class AciHero { Pair, Setup }

/** The promo hero: neutral fill, a 22 dp grid, two tilted cards and the mark. */
@Composable
internal fun AciPromoHero(kind: AciHero = AciHero.Pair, height: Dp = 132.dp, imageHeight: Dp = 64.dp, topRadius: Dp = 16.dp) {
    val c = AllternitTheme.colors
    val line = c.borderStrong
    val card = c.bgPrimary
    Box(Modifier.fillMaxWidth().height(height).clip(RoundedCornerShape(topStart = topRadius, topEnd = topRadius)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val step = 22.dp.toPx()
            var x = 0f
            while (x <= size.width) { drawRect(line, Offset(x, 0f), androidx.compose.ui.geometry.Size(1f, size.height)); x += step }
            var y = 0f
            while (y <= size.height) { drawRect(line, Offset(0f, y), androidx.compose.ui.geometry.Size(size.width, 1f)); y += step }
            val cw = 84.dp.toPx()
            val ch = 56.dp.toPx()
            listOf(-7f to Offset(18.dp.toPx(), size.height - 10.dp.toPx() - ch / 2), 6f to Offset(size.width - 18.dp.toPx() - cw, size.height - 10.dp.toPx() - ch / 2)).forEach { (deg, o) ->
                rotateCard(deg, o, cw, ch, card, line)
            }
        }
        androidx.compose.foundation.Image(
            painterResource(if (kind == AciHero.Pair) DesignR.drawable.matrix_logo else DesignR.drawable.gizzi_mascot),
            contentDescription = null,
            modifier = Modifier.height(imageHeight),
        )
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.rotateCard(deg: Float, o: Offset, w: Float, h: Float, fill: Color, stroke: Color) {
    val pivot = Offset(o.x + w / 2, o.y + h / 2)
    rotate(deg, pivot) {
        drawRoundRect(fill, o, androidx.compose.ui.geometry.Size(w, h), CornerRadius(12.dp.toPx()))
        drawRoundRect(stroke, o, androidx.compose.ui.geometry.Size(w, h), CornerRadius(12.dp.toPx()), style = Stroke(1.dp.toPx()))
    }
}

/** A suggestion card (iOS ACINudgeCard): hero with × over it, title, line, one primary action. */
@Composable
internal fun AciNudgeCard(hero: AciHero, title: String, message: String, closeLabel: String, actionTitle: String, onClose: () -> Unit, onAction: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        Modifier.padding(12.dp).fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgPanel).padding(bottom = 20.dp).testTag("aciNudge"),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Box {
            AciPromoHero(hero)
            Box(
                Modifier.padding(start = 16.dp, top = 16.dp).size(40.dp).clip(CircleShape).background(c.bgPrimary).clickable(onClickLabel = closeLabel) { onClose() }.testTag("aciNudgeClose"),
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(DesignR.drawable.ph_x), closeLabel, tint = c.textSecondary, modifier = Modifier.size(17.dp)) }
        }
        Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(title, color = c.textPrimary, fontSize = 26.sp, fontWeight = FontWeight.SemiBold)
            Text(message, color = c.textSecondary, fontSize = 17.sp, lineHeight = 23.sp)
            AciPrimaryButton(actionTitle, "aciNudgeAction", onAction)
        }
    }
}

/** A dashed-outline card (iOS ACIDashedCard). */
@Composable
internal fun AciDashedCard(radius: Dp = 16.dp, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().dashedBorder(AllternitTheme.colors.borderStrong, radius), horizontalAlignment = Alignment.CenterHorizontally, content = content)
}

internal fun Modifier.dashedBorder(color: Color, radius: Dp): Modifier = this.then(
    Modifier.drawWithContentDashed(color, radius),
)

private fun Modifier.drawWithContentDashed(color: Color, radius: Dp): Modifier = this.drawBehind {
    drawRoundRect(color, cornerRadius = CornerRadius(radius.toPx()), style = Stroke(width = 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx()))))
}

@Suppress("unused")
private val unusedBorder = BorderStroke(0.dp, Color.Transparent)

@Composable
private fun AciBrowserContent(host: AciHost, destination: AciDestination, navigate: (AciDestination) -> Unit) {
    when (val d = destination) {
        AciDestination.Landing -> AciBrowserLanding(
            onOpen = { navigate(AciDestination.Browser(it)) },
            onRunGoal = { navigate(AciDestination.Agent(it)) },
        )
        is AciDestination.Browser -> AciWebBrowser(
            initialUrl = d.url,
            controls = { host.composerControls(true) { navigate(AciDestination.Landing) } },
            onExit = { navigate(AciDestination.Landing) },
            onStartAgentRun = { navigate(AciDestination.Agent(it)) },
        )
        is AciDestination.Agent -> AciAgentRunView(
            goal = d.goal,
            computerId = d.computerId,
            runId = d.runId,
            controls = { host.composerControls(true) { navigate(AciDestination.Landing) } },
            client = remember(host.backend) { AciAgentClient(host.backend) },
            onExit = { navigate(AciDestination.Landing) },
        )
    }
}

/** App-local navigation leaves the main ACI tab and pending runs untouched. */
@Composable
fun AppAciPane(host: AciHost, computer: Boolean) {
    if (computer) {
        var devices by remember { mutableStateOf<List<AciDevice>?>(null) }
        var failed by remember { mutableStateOf(false) }
        var attempt by remember { mutableStateOf(0) }
        suspend fun refresh() {
            val result = AciApi.devices() as? AciApi.Result.Ok
            failed = result == null
            devices = result?.value ?: devices
        }
        LaunchedEffect(attempt) { refresh() }
        Column {
            if (failed) androidx.compose.material3.TextButton(onClick = { attempt++ }) { Text("Retry devices") }
            AciComputersPane(host, devices, onRefresh = { refresh() })
        }
    } else {
        var destination by remember { mutableStateOf<AciDestination>(AciDestination.Landing) }
        AciBrowserContent(host, destination) { destination = it }
    }
}

// ── Allternit Live: remote and "Live on this phone" ──────────────────────────────────────────────

/** Which phone control is on right now ("Live on this phone"). Taps need the Accessibility service on top of the screen share. */
enum class LivePhoneLevel(val label: String) {
    Off("Phone control is off"),
    Watch("Watching the screen only"),
    Tap("Taps and typing are on"),
}

/**
 * What "Live on this phone" asks of the sideload helper (the android-screen-share lane: Accessibility + MediaProjection,
 * the `phonelink` flavor; the Play build has no helper). [stop] ends the share and the taps at once. A build with the
 * helper sets [AciLivePhone.control] at startup; with none, the remote still works and Live on this phone says why it can't.
 */
interface LivePhoneControl {
    val level: kotlinx.coroutines.flow.StateFlow<LivePhoneLevel>
    /** True when [computerId] is this phone (the helper's `app:<phoneId>` serial). */
    fun isThisPhone(computerId: String?): Boolean
    /** A run now drives this phone (holds the share's idle stop). */
    fun begin(runId: String)
    fun end()
    fun stop()
}

object AciLivePhone {
    @Volatile var control: LivePhoneControl? = null
}

/**
 * The remote (PLAN step 16, flow.jsx Phone): the black capsule centered at the top; tap it for the panel with what is
 * asked of you (Approve, Edit, Not yet), who is working, Watch live and Stop. Stop shows whenever a run is going, and
 * while this phone is the actor a strip under the island names the control level that is on, with its own Stop.
 * It reads `live_run.v1` from the computer through the relay and never approves anything itself.
 */
@Composable
internal fun LiveRemote(host: AciHost, onWatch: (computerId: String, runId: String?) -> Unit) {
    val c = AllternitTheme.colors
    val client = remember(host.backend) { com.allternit.feature.chat.voice.LiveRunClient(host.backend) }
    var run by remember { mutableStateOf<com.allternit.feature.chat.voice.LiveRunView?>(null) }
    var open by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<String?>(null) }
    var editText by remember { mutableStateOf("") }
    var note by remember { mutableStateOf<String?>(null) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val context = LocalContext.current
    val uriHandler = androidx.compose.ui.platform.LocalUriHandler.current
    // Bind the signed helper when it is installed; with none, [phone] stays null and the line below says so.
    DisposableEffect(context) {
        val bridge = if (AciLivePhone.control == null) LivePhoneBridge(context) else null
        if (bridge != null && bridge.bind()) AciLivePhone.control = bridge
        onDispose { if (bridge != null && AciLivePhone.control === bridge) { bridge.unbind(); AciLivePhone.control = null } }
    }
    val phone = AciLivePhone.control
    val phoneLevel = phone?.level?.collectAsState()?.value

    LaunchedEffect(client) {
        runCatching { client.active().firstOrNull { !it.isTerminal } }.getOrNull()?.let { run = it }
        while (true) {
            try {
                client.events().collect { next ->
                    val cur = run
                    if (cur == null || cur.runId == next.runId || cur.isTerminal) run = next
                }
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (_: com.allternit.feature.chat.NoComputerException) {
                return@LaunchedEffect
            } catch (_: Exception) {
            }
            kotlinx.coroutines.delay(5_000)
        }
    }
    // A finished run stays up for a moment ("Done", "Stopped"), then the island leaves.
    val shown = run
    LaunchedEffect(shown?.runId, shown?.isTerminal) {
        if (shown?.isTerminal == true) { kotlinx.coroutines.delay(8_000); if (run?.runId == shown.runId) { run = null; open = false } }
    }
    val r = shown ?: return
    val thisPhone = phone?.isThisPhone(r.computerId) == true
    LaunchedEffect(thisPhone, r.runId, r.isTerminal) {
        if (thisPhone) { if (r.isTerminal) phone?.end() else phone?.begin(r.runId) }
    }
    val wantsPhoneButMissing = r.computerId?.startsWith("app:") == true && phone == null

    Box(Modifier.fillMaxSize().statusBarsPadding().padding(top = 6.dp), contentAlignment = Alignment.TopCenter) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.widthIn(max = 360.dp).padding(horizontal = 12.dp)) {
            com.allternit.feature.chat.voice.LiveIsland(r, onClick = { open = !open })
            if (thisPhone) {
                // Always visible while this phone is driven: which level is on, and Stop.
                Row(
                    Modifier.clip(CircleShape).background(Color.Black.copy(alpha = 0.82f)).padding(start = 12.dp, end = 4.dp).height(32.dp).testTag("liveControlLevel"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("This phone · ${(phoneLevel ?: LivePhoneLevel.Off).label}", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Box(
                        Modifier.height(26.dp).clip(CircleShape).background(Color.White).clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Stop") {
                            phone?.stop(); if (!r.isTerminal) scope.launch { client.stop(r.runId) }
                        }.padding(horizontal = 12.dp).testTag("liveStopPhone"),
                        contentAlignment = Alignment.Center,
                    ) { Text("Stop", color = Color.Black, fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
                }
            }
            if (open) Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(20.dp)).padding(14.dp).testTag("liveRemotePanel"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                r.needsYou.firstOrNull()?.let { item ->
                    com.allternit.feature.chat.voice.LiveNeedsYouCard(item, onAnswer = { action ->
                        if (action == "edit") { editing = item.id; editText = item.detail.orEmpty() }
                        else scope.launch { note = if (client.answer(r.runId, item.id, action)) null else "Couldn't send that. Try again." }
                    })
                    if (editing == item.id) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Box(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(10.dp)) {
                            BasicTextField(editText, { editText = it }, textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), modifier = Modifier.fillMaxWidth().testTag("liveEditField"))
                        }
                        com.allternit.feature.chat.voice.LivePill("Done", filled = true, tag = "liveEditDone") {
                            val text = editText
                            editing = null
                            scope.launch { note = if (client.answer(r.runId, item.id, "edit", text)) null else "Couldn't send that. Try again." }
                        }
                    }
                }
                r.actors.forEach { a ->
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Box(Modifier.size(8.dp).clip(CircleShape).background(runCatching { Color(android.graphics.Color.parseColor(a.color ?: "#888888")) }.getOrDefault(c.textSecondary)))
                        Text(a.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        Text(a.task ?: a.status.replaceFirstChar { it.uppercase() }, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, modifier = Modifier.weight(1f))
                    }
                }
                Text(
                    if (r.displayMode == "here") "Working on the computer you're at." else "On its own screen" + (r.ownLabel?.let { ": $it" } ?: "") + ".",
                    color = c.textSecondary, fontSize = 12.sp,
                )
                if (wantsPhoneButMissing) Text("Live on this phone needs the Allternit helper (sideload build). Here you can watch and stop.", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.clickable(onClickLabel = "Learn about the helper") { runCatching { uriHandler.openUri("https://docs.allternit.com/guides/allternit-live") } }.testTag("liveNeedsHelper"))
                note?.let { Text(it, color = AllternitStatic.StatusWarning, fontSize = 12.sp) }
                r.errorMessage?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    r.computerId?.let { id ->
                        com.allternit.feature.chat.voice.LivePill("Watch live", filled = false, tag = "liveWatch") { onWatch(id, r.runId) }
                    }
                    if (!r.isTerminal) com.allternit.feature.chat.voice.LivePill("Stop", filled = true, tag = "liveStop") {
                        scope.launch { note = if (client.stop(r.runId)) null else "Couldn't stop it. Tap Stop again." }
                        if (thisPhone) phone?.stop()
                    }
                }
            }
        }
    }
}
