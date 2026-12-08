package com.allternit.feature.shell

import com.allternit.feature.artifacts.LibraryNewPill
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.onClick as semOnClick
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.SessionCard
import com.allternit.core.design.SessionCardLayout
import com.allternit.core.design.OverviewCardSizes
import com.allternit.core.design.SessionCardModel
import com.allternit.core.design.SessionCardTone
import com.allternit.core.design.R as DesignR
import kotlin.math.roundToInt
import com.allternit.core.api.launchDeleteBound as launch

/** List · Grid · Deck (iOS OverviewLayout), kept across launches (`allternit-phone-overview-layout`). */
internal enum class OverviewLayout(val raw: String, val label: String, val icon: Int) {
    List("list", "List", com.allternit.core.design.R.drawable.ph_list),
    Grid("grid", "Grid", com.allternit.core.design.R.drawable.ph_squares_four),
    Deck("deck", "Deck", com.allternit.core.design.R.drawable.ph_stack),
}

/** The one View button (SPEC batch 2): its icon shows the NEXT layout and a tap cycles List -> Grid -> Deck (iOS OverviewLayoutSwitch). */
@Composable
private fun OverviewLayoutButton(current: OverviewLayout, onPick: (OverviewLayout) -> Unit) {
    val haptic = androidx.compose.ui.platform.LocalHapticFeedback.current
    val all = OverviewLayout.entries
    val next = all[(all.indexOf(current) + 1) % all.size]
    Box(
        Modifier.size(44.dp).testTag("overviewLayoutCycle")
            .clickable(role = Role.Button) {
                haptic.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.TextHandleMove)
                onPick(next)
            }
            .semantics { contentDescription = "Layout: ${current.label}. Show as ${next.label.lowercase()}" },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(next.icon), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp))
    }
}

/** All · Pinned · Archived (iOS OverviewView). */
internal enum class OverviewView(val label: String) { All("All"), Pinned("Pinned"), Archived("Archived") }

private val Coral = Color(0xFFD97757)

/** The session's surface glyph (iOS ShellSearchView.icon). */
internal fun sessionIcon(session: AgentSession): Int = when {
    session.agentId != null -> DesignR.drawable.ph_cpu
    session.originSurface == "code" || session.isTerminal -> DesignR.drawable.ph_terminal
    session.originSurface == "browser" -> DesignR.drawable.ph_globe
    else -> com.allternit.core.design.R.drawable.ph_chat_circle
}

/** The session's home in words (iOS ShellSearchView.surfaceLabel). */
internal fun sessionSurfaceLabel(session: AgentSession): String = when {
    session.agentId != null -> "Bots"
    session.originSurface == "code" || session.isTerminal -> "Code"
    session.originSurface == "browser" -> "ACI"
    else -> "Home"
}

/**
 * The current mode's open sessions as a list, grid or deck of cards, full screen (iOS
 * SessionOverviewView, web PhoneOverviewOverlay). Opened from "View all ›" over Recents.
 * Header: back · title · ⋯ ("Recents options": layout, Select chats, All · Pinned · Archived);
 * modes without select (ACI) get the layout switch behind a sliders button. Select mode swaps to
 * checkbox rows and a bottom bar of Archive (Unarchive) · Pin (Unpin) · Delete. A floating
 * search field and the New pill sit at the bottom. [isWorking] marks a session streaming now.
 * The filter button (shown when there is more than one group) narrows to one project ("repos" in
 * Code). Each card shows where it runs (Local / Cloud, `teleports/placements`); Code cards'
 * ⋯ adds Teleport to cloud / Bring back to this Mac. "New reply" marks activity since last seen.
 */
@Composable
internal fun SessionOverviewScreen(
    mode: ShellMode,
    store: ShellSessionsStore,
    isWorking: (String) -> Boolean,
    onBack: () -> Unit,
    onOpen: (AgentSession) -> Unit,
    onNew: () -> Unit,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val prefs = remember { context.getSharedPreferences("allternit_shell", android.content.Context.MODE_PRIVATE) }
    var layoutRaw by remember { mutableStateOf(prefs.getString(LAYOUT_KEY, OverviewLayout.Grid.raw) ?: OverviewLayout.Grid.raw) }
    var pins by remember { mutableStateOf(RailPinPrefs.pinned(context)) }
    var viewFilter by remember { mutableStateOf(OverviewView.All) }
    var selecting by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<Set<String>>(emptySet()) }
    var query by remember { mutableStateOf("") }
    // SPEC batch 2: Search in the capsule drops the field in at the very top (Cancel closes); no floating bottom search.
    var searching by remember { mutableStateOf(false) }
    val dateBrowser = rememberSessionDateBrowserState()
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    val gridState = androidx.compose.foundation.lazy.grid.rememberLazyGridState()
    var editingId by remember { mutableStateOf<String?>(null) }
    var draft by remember { mutableStateOf("") }
    var actionError by remember { mutableStateOf<String?>(null) }
    /** null = all projects. */
    var group by remember { mutableStateOf<String?>(null) }
    var filterOpen by remember { mutableStateOf(false) }
    var projects by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    androidx.compose.runtime.LaunchedEffect(Unit) {
        projects = SearchSources.list("cowork/projects", "projects", "title").associate { it.id to it.title }
    }
    fun groupLabel(s: AgentSession): String = s.projectId?.let { projects[it] } ?: "No project"
    val working: (String) -> Boolean = { id -> isWorking(id) || store.isStreaming(id) }

    val hasOptions = mode == ShellMode.Home || mode == ShellMode.Code
    fun selectable(s: AgentSession) = hasOptions && !s.isTerminal
    val selectLabel = if (mode == ShellMode.Code) "Select threads" else "Select chats"
    val title = when (mode) {
        ShellMode.Code -> "Code"
        ShellMode.Aci -> "Agent runs"
        // SPEC batch 2: Home's sessions view (the rail's View all target) is "Sessions".
        else -> "Sessions"
    }
    val newLabel = when (mode) {
        ShellMode.Code, ShellMode.Aci -> "New session"
        else -> "New chat"
    }
    // The floating New bar hides while the list scrolls down and returns on scroll up (UI feedback 11-25 A10).
    var barHidden by remember { mutableStateOf(false) }
    val barScroll = remember {
        object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
            override fun onPostScroll(consumed: androidx.compose.ui.geometry.Offset, available: androidx.compose.ui.geometry.Offset, source: androidx.compose.ui.input.nestedscroll.NestedScrollSource): androidx.compose.ui.geometry.Offset {
                if (consumed.y < -6f) barHidden = true else if (consumed.y > 6f) barHidden = false
                return androidx.compose.ui.geometry.Offset.Zero
            }
        }
    }
    val layout = if (selecting) OverviewLayout.List else OverviewLayout.entries.firstOrNull { it.raw == layoutRaw } ?: OverviewLayout.Grid
    val editable = mode != ShellMode.Aci && !selecting && viewFilter != OverviewView.Archived

    // Working sessions first, then the most recent (useModeOverview `order`).
    val items = if (viewFilter == OverviewView.Archived) {
        store.archivedOf(mode)
    } else {
        store.of(mode).filter { viewFilter != OverviewView.Pinned || it.id in pins }.sortedByDescending { working(it.id) }
    }
    val groups = items.groupingBy(::groupLabel).eachCount().let { counts -> items.map(::groupLabel).distinct().map { it to (counts[it] ?: 0) } }
    val needle = query.trim().lowercase()
    val shown = items.filter { s ->
        (group == null || groupLabel(s) == group) &&
            (needle.isEmpty() || s.title.lowercase().contains(needle) || s.description.orEmpty().lowercase().contains(needle))
    }
    // Ticks only cover what is on screen (reduceOverviewSelect .visible).
    if (selecting) {
        val visible = shown.map { it.id }.toSet()
        if (!visible.containsAll(selected)) selected = selected intersect visible
    }

    // Code: coding-agent sessions running outside Allternit on the computer (R45.3/R51/R52), polled while the view is
    // open. Hidden off All, while selecting, on a runtime without the route (404), with no computer, or signed out.
    val live = com.allternit.feature.code.rememberComputerSessions(enabled = mode == ShellMode.Code && viewFilter == OverviewView.All)
    val liveShown = if (live == null || mode != ShellMode.Code || viewFilter != OverviewView.All || selecting || group != null) emptyList() else live.rows.filter {
        needle.isEmpty() || com.allternit.feature.code.OnYourComputer.displayName(it).lowercase().contains(needle) || it.cwd.lowercase().contains(needle)
    }
    val liveTitle = com.allternit.feature.code.OnYourComputer.sectionTitle(liveShown)
    val openLive: (String, String) -> Unit = { id, _ -> openComputerTerminal(context, id, closeDrawer = false) }

    val emptyText = when (viewFilter) {
        OverviewView.Pinned -> "No pinned ${if (mode == ShellMode.Code) "threads" else "chats"} yet."
        OverviewView.Archived -> "Nothing archived."
        OverviewView.All -> when (mode) {
            ShellMode.Code -> "No code threads yet. Start one and it shows here."
            ShellMode.Aci -> "No agent runs yet."
            else -> "No open chats. Start one and it shows here."
        }
    }

    fun setLayout(l: OverviewLayout) {
        layoutRaw = l.raw
        prefs.edit().putString(LAYOUT_KEY, l.raw).apply()
    }

    var armedId by remember { mutableStateOf<String?>(null) }

    fun open(s: AgentSession) {
        Haptics.perform(view, Haptics.Kind.Tap)
        onOpen(s)
    }

    fun tap(s: AgentSession) {
        if (editingId == s.id) return
        if (selecting) {
            if (!selectable(s)) return
            selected = if (s.id in selected) selected - s.id else selected + s.id
        } else {
            open(s)
        }
    }

    fun close(s: AgentSession) {
        Haptics.perform(view, Haptics.Kind.Tap)
        scope.launch { store.setArchived(s.id, true)?.let { actionError = it } }
    }

    fun deleteRow(s: AgentSession) {
        armedId = null
        Haptics.perform(view, Haptics.Kind.Tap)
        scope.launch { store.delete(s.id)?.let { actionError = it } }
    }

    fun commitRename(s: AgentSession) {
        if (editingId != s.id) return
        val next = draft.trim()
        editingId = null
        if (next.isEmpty() || next == s.name.orEmpty()) return
        scope.launch { store.rename(s.id, next)?.let { actionError = it } }
    }

    fun bulk(work: suspend (String) -> String?) {
        val ids = selected
        selecting = false
        selected = emptySet()
        scope.launch {
            var failure: String? = null
            for (id in ids) {
                val e = work(id)
                if (failure == null) failure = e
            }
            failure?.let { actionError = it }
        }
    }

    fun teleport(s: AgentSession, toCloud: Boolean) {
        Haptics.perform(view, Haptics.Kind.Tap)
        scope.launch { store.teleport(s.id, toCloud)?.let { actionError = it } }
    }

    val cardActions = CardActions(
        editable = editable,
        groupLabel = ::groupLabel,
        place = { store.cloudPlaces[it] },
        unread = { store.isUnread(it) },
        teleport = if (mode == ShellMode.Code) ({ s, toCloud -> teleport(s, toCloud) }) else null,
        editingId = editingId,
        draft = draft,
        onDraft = { draft = it.take(120) },
        onCommit = ::commitRename,
        onOpen = ::open,
        onRename = { s ->
            draft = s.name.orEmpty()
            editingId = s.id
        },
        onClose = ::close,
        armedId = armedId,
        onArm = { armedId = it.id },
        onDisarm = { armedId = null },
        onDelete = ::deleteRow,
        onPinChanged = { pins = RailPinPrefs.pinned(context) },
    )

    val countLine = "${shown.size} ${when (viewFilter) { OverviewView.Archived -> "archived"; OverviewView.Pinned -> "pinned"; else -> "open" }}"
    // Room in the list for the big block title (DockSpec.TOP from the window top) and its grey line under the 52 dp bar.
    val statusTop = androidx.compose.foundation.layout.WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val titleRoom = maxOf(40.dp, (com.allternit.core.design.DockSpec.TOP + com.allternit.core.design.DockSpec.LG + 40f - 52f).dp - statusTop)
    val listDock = com.allternit.core.design.rememberDockOffset(listState)
    val gridDock = com.allternit.core.design.rememberDockOffset(gridState)
    val dockOffset: () -> Float = when {
        selecting || dateBrowser.view != SessionDateView.List -> ({ 0f })
        layout == OverviewLayout.List -> listDock
        layout == OverviewLayout.Grid -> gridDock
        else -> ({ 0f })
    }
    com.allternit.core.design.ProvideDockScroll(dockOffset) {
    Column(Modifier.fillMaxSize().statusBarsPadding().background(c.bgPrimary).testTag("phoneOverview")) {
        if (selecting) {
            val ids = shown.filter(::selectable).map { it.id }
            val all = ids.isNotEmpty() && selected.containsAll(ids)
            Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                HeaderText("Cancel", Alignment.CenterStart) {
                    selecting = false
                    selected = emptySet()
                }
                Text(
                    if (selected.isEmpty()) selectLabel else "${selected.size} selected",
                    color = c.textPrimary,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                HeaderText(if (all) "Clear" else "Select all", Alignment.CenterEnd) {
                    selected = if (all) selected - ids.toSet() else selected + ids
                }
            }
        } else if (searching) {
            com.allternit.feature.artifacts.LibraryTopSearch(
                true, query, "Search ${title.lowercase()}", "overviewSearch", onCancel = { query = ""; searching = false },
            ) { query = it }
        } else {
            // SPEC batch 2 table 2: ‹ back, then Search · Filter · View in the capsule; the big block title docks into the bar.
            com.allternit.feature.artifacts.LibraryHeader(
                title = title,
                subtitle = countLine,
                onBack = onBack,
                backTag = "shellBack",
                trailing = {
                    com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search ${title.lowercase()}", "overviewSearchButton", iconSize = 20) { searching = true }
                    // One Filter menu: Show (All, Pinned, Archived), the project / repo groups, and Select. Every row closes it.
                    com.allternit.feature.artifacts.LibraryFilterMenu(
                        open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter ${title.lowercase()}", testTag = "overviewFilter",
                        dot = viewFilter != OverviewView.All || group != null,
                    ) {
                        com.allternit.feature.artifacts.LibraryFilterTitle("Show")
                        OverviewView.entries.forEach { v ->
                            val icon = when (v) {
                                OverviewView.All -> com.allternit.core.design.R.drawable.ph_squares_four
                                OverviewView.Pinned -> com.allternit.core.design.R.drawable.ph_star
                                OverviewView.Archived -> com.allternit.core.design.R.drawable.ph_tray
                            }
                            com.allternit.feature.artifacts.LibraryFilterRow(v.label, icon, viewFilter == v, "overviewView${v.name}") {
                                viewFilter = v
                                selecting = false
                                selected = emptySet()
                            }
                        }
                        if (groups.size > 1) {
                            val noun = if (mode == ShellMode.Code) "repos" else "projects"
                            com.allternit.feature.artifacts.LibraryFilterTitle(if (mode == ShellMode.Code) "Repo" else "Project")
                            com.allternit.feature.artifacts.LibraryFilterRow("All $noun (${items.size})", com.allternit.core.design.R.drawable.ph_folder, group == null, "overviewGroupAll") { group = null }
                            groups.forEach { (label, count) ->
                                com.allternit.feature.artifacts.LibraryFilterRow("$label ($count)", com.allternit.core.design.R.drawable.ph_folder, group == label, "overviewGroup_$label") { group = label }
                            }
                        }
                        if (hasOptions) {
                            com.allternit.feature.artifacts.LibraryFilterTitle("Edit")
                            com.allternit.feature.artifacts.LibraryFilterRow(selectLabel, DesignR.drawable.ph_check_circle_fill, false, "overviewSelect") {
                                if (shown.isNotEmpty()) {
                                    selecting = true
                                    selected = emptySet()
                                }
                            }
                        }
                    }
                    OverviewLayoutButton(layout, onPick = { setLayout(it) })
                },
            )
        }
        if (!selecting) SessionDateViewControl(dateBrowser)
        Box(Modifier.weight(1f).fillMaxWidth().nestedScroll(barScroll)) {
            when {
                !selecting && dateBrowser.view != SessionDateView.List -> SessionDateBrowser(
                    sessions = shown,
                    state = dateBrowser,
                    onOpen = ::open,
                    loading = store.isLoading,
                    error = store.loadError,
                )
                !store.hasLoaded && store.isLoading -> CircularProgressIndicator(Modifier.align(Alignment.Center).size(24.dp), strokeWidth = 2.dp, color = c.textSecondary)
                shown.isEmpty() && liveShown.isEmpty() && query.isNotEmpty() -> FriendlyState(
                    style = FriendlyStyle.Empty,
                    title = "Nothing matches “$query”.",
                    message = "",
                    art = EmptyArtKind.Search,
                    modifier = Modifier.align(Alignment.Center).padding(horizontal = 32.dp).testTag("overviewEmpty"),
                ) {}
                shown.isEmpty() && liveShown.isEmpty() && viewFilter == OverviewView.Archived -> FriendlyState(
                    style = FriendlyStyle.Empty,
                    title = emptyText,
                    message = "",
                    art = EmptyArtKind.Archive,
                    modifier = Modifier.align(Alignment.Center).padding(horizontal = 32.dp).testTag("overviewEmpty"),
                ) {}
                shown.isEmpty() && liveShown.isEmpty() -> FriendlyState(
                    style = FriendlyStyle.Empty,
                    title = emptyText,
                    message = "",
                    art = EmptyArtKind.Sheets,
                    modifier = Modifier.align(Alignment.Center).padding(horizontal = 32.dp).testTag("overviewEmpty"),
                ) {}
                layout == OverviewLayout.List -> LazyColumn(Modifier.fillMaxSize(), state = listState, contentPadding = PaddingValues(top = 4.dp, bottom = com.allternit.feature.artifacts.LibraryOrbClearance)) {
                    if (!selecting) item(key = "dock-title") { Spacer(Modifier.height(titleRoom)) }
                    if (live != null && liveShown.isNotEmpty()) {
                        item(key = "live-label") { LiveGroupLabel(liveTitle, Modifier.padding(horizontal = 20.dp)) }
                        items(liveShown, key = { "live-${it.sessionId}" }) { ls ->
                            com.allternit.feature.code.ComputerSessionCard(ls, live, openLive, SessionCardLayout.List)
                        }
                        if (shown.isNotEmpty()) item(key = "sessions-label") { LiveGroupLabel("Sessions", Modifier.padding(horizontal = 20.dp)) }
                    }
                    items(shown, key = { it.id }) { s ->
                        OverviewListRow(
                            s,
                            working = working(s.id),
                            selecting = selecting,
                            selectable = selectable(s),
                            ticked = s.id in selected,
                            actions = cardActions,
                            onTap = { tap(s) },
                        )
                    }
                }
                layout == OverviewLayout.Grid -> LazyVerticalGrid(
                    columns = GridCells.Fixed(OverviewCardSizes.GRID_COLUMNS),
                    state = gridState,
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = OverviewCardSizes.GridMargin, end = OverviewCardSizes.GridMargin, top = 4.dp, bottom = com.allternit.feature.artifacts.LibraryOrbClearance),
                    horizontalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap),
                    verticalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap),
                ) {
                    item(key = "dock-title", span = { androidx.compose.foundation.lazy.grid.GridItemSpan(maxLineSpan) }) { Spacer(Modifier.height(titleRoom)) }
                    if (live != null && liveShown.isNotEmpty()) {
                        item(key = "live-label", span = { androidx.compose.foundation.lazy.grid.GridItemSpan(maxLineSpan) }) { LiveGroupLabel(liveTitle) }
                        items(liveShown, key = { "live-${it.sessionId}" }) { ls ->
                            com.allternit.feature.code.ComputerSessionCard(ls, live, openLive, SessionCardLayout.Grid, Modifier.fillMaxWidth())
                        }
                        if (shown.isNotEmpty()) item(key = "sessions-label", span = { androidx.compose.foundation.lazy.grid.GridItemSpan(maxLineSpan) }) { LiveGroupLabel("Sessions") }
                    }
                    items(shown, key = { it.id }) { s ->
                        OverviewCard(s, tall = false, working = working(s.id), actions = cardActions, onTap = { tap(s) })
                    }
                }
                else -> LazyRow(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = 24.dp, end = 24.dp, top = 8.dp + titleRoom, bottom = 96.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    if (live != null) items(liveShown, key = { "live-${it.sessionId}" }) { ls ->
                        val screenW = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp
                        val cardW = OverviewCardSizes.deckWidth(screenW)
                        com.allternit.feature.code.ComputerSessionCard(
                            ls, live, openLive, SessionCardLayout.Deck,
                            Modifier.width(cardW.dp).height(OverviewCardSizes.deckHeight(cardW).dp),
                        )
                    }
                    items(shown, key = { it.id }) { s ->
                        DeckCard(s, working = working(s.id), actions = cardActions, onTap = { tap(s) }, onSwipeClose = { close(s) })
                    }
                }
            }
            if (selecting) {
                val none = selected.isEmpty()
                val archivedView = viewFilter == OverviewView.Archived
                val pinAll = selected.any { it !in pins }
                Row(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(horizontal = 16.dp, vertical = 12.dp)
                        .fillMaxWidth()
                        .shadow(8.dp, RoundedCornerShape(28.dp))
                        .clip(RoundedCornerShape(28.dp))
                        .background(c.bgPrimary)
                        .border(1.dp, c.borderSubtle, RoundedCornerShape(28.dp))
                        .padding(6.dp)
                        .testTag("overviewSelectBar"),
                ) {
                    BarButton(if (archivedView) "Unarchive" else "Archive", com.allternit.core.design.R.drawable.ph_tray, none) {
                        Haptics.perform(view, Haptics.Kind.Tap)
                        bulk { id -> store.setArchived(id, !archivedView) }
                    }
                    BarButton(if (pinAll) "Pin" else "Unpin", com.allternit.core.design.R.drawable.ph_star, none) {
                        pins = if (pinAll) pins + selected else pins - selected
                        RailPinPrefs.set(context, pins)
                        selecting = false
                        selected = emptySet()
                    }
                    // Delete is a hold, never a dialog (web ConfirmMorph hold mode).
                    BarButton("Delete", DesignR.drawable.ph_trash, none, destructive = true, hold = true) {
                        Haptics.perform(view, Haptics.Kind.Warning)
                        pins = pins - selected
                        RailPinPrefs.set(context, pins)
                        bulk { id -> store.delete(id) }
                    }
                }
            } else {
                // SPEC batch 2: list pages get the dark New pill bottom-right; it hides while the list scrolls down.
                LibraryNewPill(newLabel, "overviewNew", hidden = barHidden, onClick = onNew)
            }
        }
    }
    }

    actionError?.let { message ->
        AlertDialog(
            onDismissRequest = { actionError = null },
            containerColor = c.bgPrimary,
            title = { Text("Couldn't update the chat", color = c.textPrimary) },
            text = { Text(message, color = c.textSecondary) },
            confirmButton = { TextButton(onClick = { actionError = null }) { Text("OK", color = c.textPrimary) } },
        )
    }
}

private const val LAYOUT_KEY = "allternit-phone-overview-layout"

/** "On this Mac" / "On <computer>" over the live cards, and "Sessions" over the threads after them. */
@Composable
private fun LiveGroupLabel(title: String, modifier: Modifier = Modifier) {
    Text(
        title, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1,
        modifier = modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp).semantics { heading() },
    )
}

/** What a card can do (open, rename in place, archive). Hold (long-press) opens the lifted preview with Pin, Rename, Share, Archive. */
private class CardActions(
    val editable: Boolean,
    val groupLabel: (AgentSession) -> String,
    /** The cloud computer's label when the session runs there; null = local. */
    val place: (String) -> String?,
    val unread: (AgentSession) -> Boolean,
    /** Code only: move the session to the cloud (true) or back to the Mac (false). */
    val teleport: ((AgentSession, Boolean) -> Unit)?,
    val editingId: String?,
    val draft: String,
    val onDraft: (String) -> Unit,
    val onCommit: (AgentSession) -> Unit,
    val onOpen: (AgentSession) -> Unit,
    val onRename: (AgentSession) -> Unit,
    val onClose: (AgentSession) -> Unit,
    /** Long-press arms a row: a "Hold to delete" strip opens under it (terminal rows say "Hold to end and delete"). */
    val armedId: String?,
    val onArm: (AgentSession) -> Unit,
    val onDisarm: () -> Unit,
    val onDelete: (AgentSession) -> Unit,
    /** The hold menu pinned or unpinned a session: re-read the pins so the Pinned view follows. */
    val onPinChanged: () -> Unit,
)

/** The per-row hold-to-delete strip (the same 1 s hold as the bulk bar's, with Cancel). */
@Composable
private fun RowDeleteStrip(s: AgentSession, actions: CardActions) {
    if (actions.armedId != s.id) return
    Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        com.allternit.core.design.HoldButton(
            if (s.isTerminal) "Hold to end and delete" else "Hold to delete", "overviewDelete${s.id}",
            modifier = Modifier.weight(1f), danger = true, onHeld = { actions.onDelete(s) },
        )
        Text("Cancel", color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, modifier = Modifier.clickable(role = Role.Button, onClick = actions.onDisarm).padding(horizontal = 10.dp, vertical = 12.dp))
    }
}

@Composable
private fun HeaderText(title: String, align: Alignment, onClick: () -> Unit) {
    Box(Modifier.width(88.dp).heightIn(min = 44.dp).clickable(role = Role.Button, onClick = onClick), contentAlignment = align) {
        Text(title, color = AllternitTheme.colors.textPrimary, fontSize = 16.sp)
    }
}

/** A bar action. `hold` (Delete) acts only after a 0.8 s hold while a danger fill grows; screen readers get a plain activate. */
@Composable
private fun androidx.compose.foundation.layout.RowScope.BarButton(title: String, icon: Int, disabled: Boolean, destructive: Boolean = false, hold: Boolean = false, onClick: () -> Unit) {
    val tint = if (destructive) AllternitStatic.StatusError else AllternitTheme.colors.textPrimary
    val progress = remember { androidx.compose.animation.core.Animatable(0f) }
    val scope = rememberCoroutineScope()
    val act by androidx.compose.runtime.rememberUpdatedState(onClick)
    val base = Modifier
        .weight(1f)
        .heightIn(min = 48.dp)
        .clip(RoundedCornerShape(22.dp))
    val gesture = if (hold) {
        base
            .background(AllternitStatic.StatusError.copy(alpha = 0.18f * progress.value))
            .semantics { semOnClick(label = title) { if (!disabled) act(); true } }
            .pointerInput(disabled) {
                if (!disabled) detectTapGestures(onPress = {
                    val held = scope.launch {
                        progress.animateTo(1f, tween(800, easing = androidx.compose.animation.core.LinearEasing))
                        act()
                        progress.snapTo(0f)
                    }
                    tryAwaitRelease()
                    held.cancel()
                    scope.launch { progress.animateTo(0f, tween(150)) }
                })
            }
    } else base.clickable(enabled = !disabled, role = Role.Button, onClick = onClick)
    Column(
        gesture.alpha(if (disabled) 0.4f else 1f),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
        Text(if (hold) "Hold to delete" else title, color = tint, fontSize = 11.sp, fontWeight = FontWeight.Medium)
    }
}

/** OverviewStatusPill: "Working" with a pulsing coral dot. */
@Composable
private fun WorkingPill() {
    val pulse by rememberInfiniteTransition(label = "working").animateFloat(
        initialValue = 1f,
        targetValue = 0.35f,
        animationSpec = infiniteRepeatable(tween(900), RepeatMode.Reverse),
        label = "dot",
    )
    Row(
        Modifier.clip(CircleShape).background(Coral.copy(alpha = 0.13f)).padding(horizontal = 6.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(Modifier.size(6.dp).alpha(pulse).clip(CircleShape).background(Coral))
        Text("Working", color = Coral, fontSize = 10.5.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** "Working" while streaming, else "New reply" when there is unseen activity (OverviewStatusPill). */
@Composable
private fun StatusPill(s: AgentSession, working: Boolean, actions: CardActions) {
    if (working) {
        WorkingPill()
    } else if (actions.unread(s)) {
        Text("New reply", color = AllternitTheme.colors.textTertiary, fontSize = 10.5.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(vertical = 2.dp))
    }
}

/** Local / Cloud: where the session runs, as on the web session header. */
@Composable
private fun PlaceBadge(s: AgentSession, actions: CardActions) {
    val c = AllternitTheme.colors
    val label = actions.place(s.id)
    Row(
        Modifier.semantics { contentDescription = label?.let { "Running on $it" } ?: "Running on this Mac" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(painterResource(if (label == null) DesignR.drawable.ph_desktop else DesignR.drawable.ph_globe), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(10.dp))
        Text(if (label == null) "Local" else "Cloud", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun TitleOrField(s: AgentSession, actions: CardActions, size: Float, lines: Int, modifier: Modifier) {
    val c = AllternitTheme.colors
    if (actions.editingId == s.id) {
        BasicTextField(
            value = actions.draft,
            onValueChange = actions.onDraft,
            singleLine = true,
            textStyle = TextStyle(color = c.textPrimary, fontSize = size.sp, fontWeight = FontWeight.SemiBold, fontFamily = ShellSans),
            cursorBrush = SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { actions.onCommit(s) }),
            modifier = modifier
                .clip(RoundedCornerShape(6.dp))
                .background(c.bgPrimary)
                .border(1.dp, c.accentPrimary, RoundedCornerShape(6.dp))
                .padding(horizontal = 6.dp, vertical = 2.dp)
                .testTag("overviewRename")
                .semantics { contentDescription = "Rename" },
        )
    } else {
        Text(s.title, color = c.textPrimary, fontSize = size.sp, fontWeight = FontWeight.SemiBold, maxLines = lines, overflow = TextOverflow.Ellipsis, modifier = modifier)
    }
}

/** ⋯ (Open, Rename, Archive; a tap opens it) and the X (archive). */
@Composable
private fun CardControls(s: AgentSession, actions: CardActions, deck: Boolean) {
    val c = AllternitTheme.colors
    var menu by remember { mutableStateOf(false) }
    Box {
        Box(
            Modifier.size(28.dp).clickable(role = Role.Button, onClickLabel = "More") { menu = true }.semantics { contentDescription = "More for ${s.title}" },
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_dots_three), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(if (deck) 15.dp else 13.dp)) }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(16.dp), containerColor = c.bgPrimary) {
            MenuRow(DesignR.drawable.ph_arrow_square_out, "Open") { menu = false; actions.onOpen(s) }
            MenuRow(com.allternit.core.design.R.drawable.ph_note_pencil, "Rename") { menu = false; actions.onRename(s) }
            actions.teleport?.let { move ->
                val inCloud = actions.place(s.id) != null
                MenuRow(if (inCloud) DesignR.drawable.ph_desktop else DesignR.drawable.ph_upload_simple, if (inCloud) "Bring back to this Mac" else "Teleport to cloud", testTag = "overviewTeleport") {
                    menu = false
                    move(s, !inCloud)
                }
            }
            MenuRow(com.allternit.core.design.R.drawable.ph_tray, "Archive") { menu = false; actions.onClose(s) }
            // Hold now opens the preview, so deleting lives here (it still opens the hold-to-delete strip).
            MenuRow(DesignR.drawable.ph_trash, "Delete") { menu = false; actions.onArm(s) }
        }
    }
    Box(
        Modifier.size(28.dp).clickable(role = Role.Button, onClickLabel = "Archive") { actions.onClose(s) }.semantics { contentDescription = "Archive ${s.title}" },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(if (deck) 13.dp else 11.dp)) }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun OverviewListRow(
    s: AgentSession,
    working: Boolean,
    selecting: Boolean,
    selectable: Boolean,
    ticked: Boolean,
    actions: CardActions,
    onTap: () -> Unit,
) {
    val c = AllternitTheme.colors
    val hold = rememberHoldFor(s, actions.editable, { actions.onRename(s) }, { actions.onClose(s) }, if (actions.editable) ({ actions.onArm(s) }) else null, actions.onPinChanged)
    com.allternit.core.design.SessionHoldOverlay(hold)
    Row(
        Modifier
            .fillMaxWidth()
            .testTag("overviewRow${s.id}")
            .combinedClickable(role = Role.Button, onLongClickLabel = "Preview and actions", onLongClick = if (selecting) null else hold::show) { if (actions.armedId == s.id) actions.onDisarm() else onTap() }
            .alpha(if (selecting && !selectable) 0.45f else 1f)
            .semantics {
                contentDescription = if (working) "${s.title}, Working" else if (actions.unread(s)) "${s.title}, New reply" else s.title
                if (selecting && selectable) stateDescription = if (ticked) "Selected" else "Not selected"
            }
            .heightIn(min = OverviewCardSizes.ListRowMin)
            .padding(horizontal = 20.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (selecting) {
            Box(
                Modifier
                    .size(22.dp)
                    .alpha(if (selectable) 1f else 0f)
                    .clip(CircleShape)
                    .then(if (ticked) Modifier.background(c.accentPrimary) else Modifier.border(1.5.dp, c.textTertiary, CircleShape)),
                contentAlignment = Alignment.Center,
            ) { if (ticked) Icon(painterResource(DesignR.drawable.ph_check_bold), contentDescription = null, tint = c.onAccent, modifier = Modifier.size(12.dp)) }
        }
        SessionOverviewCard(s, SessionCardLayout.List, working, actions, Modifier.weight(1f))
    }
}

/** The one session card for List, Grid and Deck (iOS SessionCardView): same content, only the size adapts. */
@Composable
private fun SessionOverviewCard(s: AgentSession, layout: SessionCardLayout, working: Boolean, actions: CardActions, modifier: Modifier = Modifier) {
    val place = actions.place(s.id)
    val unread = actions.unread(s)
    val model = SessionCardModel(
        runtime = when {
            s.isTerminal -> "gizzi"
            s.originSurface == "code" -> "code"
            else -> null
        },
        title = s.title,
        subtitle = "${sessionSurfaceLabel(s)} · ${if (place == null) "Local" else "Cloud"}",
        status = if (working) "Working" else if (unread) "New reply" else null,
        tone = if (working) SessionCardTone.Working else SessionCardTone.Idle,
        preview = s.description?.takeIf { it.isNotEmpty() },
        time = relativeTime(s.timestampMillis),
    )
    // Item 45: Grid and Deck show the last messages (a mini chat), loaded per card as it scrolls into view.
    val messages = if (layout == SessionCardLayout.List) null else rememberCardMessages(s)
    SessionCard(
        model = model,
        layout = layout,
        working = working,
        accent = Coral,
        modifier = modifier.semantics { contentDescription = if (working) "${s.title}, Working" else if (unread) "${s.title}, New reply" else s.title },
        title = { TitleOrField(s, actions, if (layout == SessionCardLayout.Deck) 15.5f else 15f, 2, Modifier) },
        menu = { if (actions.editable) Row { CardControls(s, actions, deck = layout == SessionCardLayout.Deck) } },
        messages = messages,
    ) {
        RowDeleteStrip(s, actions)
    }
}

/**
 * Last message lines per session for the card previews (decision 1: the last 6 non-empty of the last 10 messages;
 * Grid shows 3 of them). Keyed by id + message count + last activity, so a session with new messages reloads.
 */
private val cardLineCache = java.util.concurrent.ConcurrentHashMap<String, List<com.allternit.core.design.SessionHoldLine>>()

private suspend fun loadCardLines(id: String, key: String): List<com.allternit.core.design.SessionHoldLine>? {
    cardLineCache[key]?.let { return it }
    val r = ShellApi.api.listAgentSessionMessages(id) as? com.allternit.core.api.ApiResult.Ok ?: return null
    val lines = r.value.takeLast(10).mapNotNull { m ->
        val t = m.content.trim()
        if (t.isEmpty()) null else com.allternit.core.design.SessionHoldLine(user = m.role == "user", text = t)
    }.takeLast(6)
    cardLineCache[key] = lines
    return lines
}

/** The card's preview state: loading (null lines) until the messages arrive; a failed load shows "No messages yet". */
@Composable
private fun rememberCardMessages(s: AgentSession): com.allternit.core.design.SessionCardMessages {
    val key = "${s.id}:${s.messageCount ?: 0}:${s.timestampMillis}"
    var lines by remember(key) { mutableStateOf<List<com.allternit.core.design.SessionHoldLine>?>(cardLineCache[key]) }
    androidx.compose.runtime.LaunchedEffect(key) {
        if (lines == null) lines = runCatching { loadCardLines(s.id, key) }.getOrNull().orEmpty()
    }
    return com.allternit.core.design.SessionCardMessages(lines)
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun OverviewCard(s: AgentSession, tall: Boolean, working: Boolean, actions: CardActions, onTap: () -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(16.dp)
    val hold = rememberHoldFor(s, actions.editable, { actions.onRename(s) }, { actions.onClose(s) }, if (actions.editable) ({ actions.onArm(s) }) else null, actions.onPinChanged)
    com.allternit.core.design.SessionHoldOverlay(hold)
    Box(
        modifier
            .then(if (tall) Modifier.shadow(15.dp, shape, ambientColor = Color.Black.copy(alpha = 0.10f), spotColor = Color.Black.copy(alpha = 0.10f)) else Modifier)
            .then(if (working && !tall) Modifier.border(3.dp, Coral.copy(alpha = 0.14f), RoundedCornerShape(19.dp)).padding(1.5.dp) else Modifier)
            .testTag("overviewCard${s.id}")
            .combinedClickable(role = Role.Button, onLongClickLabel = "Preview and actions", onLongClick = hold::show) { if (actions.armedId == s.id) actions.onDisarm() else onTap() }
            .then(if (tall) Modifier.fillMaxSize() else Modifier.fillMaxWidth().height(OverviewCardSizes.GridCardHeight)),
    ) {
        SessionOverviewCard(s, if (tall) SessionCardLayout.Deck else SessionCardLayout.Grid, working, actions, Modifier.fillMaxSize())
    }
}

/** A deck card, w = min(screen − 64, 320), h = w × 1.2 (decision 1; 320 × 384 on a wide phone): swipe up past 90dp to archive it. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DeckCard(s: AgentSession, working: Boolean, actions: CardActions, onTap: () -> Unit, onSwipeClose: () -> Unit) {
    var offset by remember { mutableFloatStateOf(0f) }
    val density = androidx.compose.ui.platform.LocalDensity.current
    val threshold = with(density) { 90.dp.toPx() }
    val screenW = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp
    val cardW = OverviewCardSizes.deckWidth(screenW)
    OverviewCard(
        s,
        tall = true,
        working = working,
        actions = actions,
        onTap = onTap,
        modifier = Modifier
            .width(cardW.dp)
            .height(OverviewCardSizes.deckHeight(cardW).dp)
            .offset { IntOffset(0, offset.roundToInt()) }
            .alpha((1f + offset / with(density) { 400.dp.toPx() }).coerceIn(0f, 1f))
            .then(
                if (actions.editable && actions.editingId == null) Modifier.pointerInput(s.id) {
                    detectVerticalDragGestures(
                        onDragEnd = {
                            if (offset < -threshold) onSwipeClose()
                            offset = 0f
                        },
                        onDragCancel = { offset = 0f },
                    ) { _, dy ->
                        val next = offset + dy
                        offset = if (next < 0f) next else next * 0.05f
                    }
                } else Modifier,
            ),
    )
}
