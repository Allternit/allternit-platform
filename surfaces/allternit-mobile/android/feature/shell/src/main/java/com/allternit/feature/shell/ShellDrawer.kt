package com.allternit.feature.shell

import com.allternit.core.design.GizziCodeWordmark
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.MatrixLogo
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.zIndex
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.draw.alpha
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.gen.AgentSession
import kotlinx.coroutines.launch
import com.allternit.core.auth.Account
import com.allternit.core.design.AllternitRadii
import com.allternit.core.design.GlassCircleButton
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.PolishHaptic
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Velocity
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/**
 * The drawer (iOS HistorySidebarView, phone Arc drawer), Shell IA 12-04 (A2). Top to bottom: the header
 * (pixel wordmark, Needs you, and the solid mode orb that opens left over the wordmark), the A://BOTS row,
 * Pinned, Recents (last 10, filter) and "See all in Sessions" / "See all in Code sessions", then More
 * (opens ACI) mounted at the bottom with no divider and a soft fade, and the footer: account (Settings),
 * Search and the New pill (its menu opens upward). Views (Projects, Artifacts, ...) live in ACI and
 * the wordmark pages menu, not as drawer rows. Your sections (A3, RailSections.kt) sit between Pinned and
 * Recents on Home and Code; More's ⋯ starts customize; Recents shows 3/5/10 (setting). ACI views added in customize's
 * "Add to rail" (A7, web W3b) are plain rows under Pinned and above the sections (`allternit:rail:views`).
 */
@Composable
internal fun ShellDrawer(
    mode: ShellMode,
    account: Account?,
    store: ShellSessionsStore,
    /** A mode picked in the drawer's mode orb (tap-only; Shelves is the composer orb's hold). */
    onPickMode: (ShellMode) -> Unit,
    /** Wordmark tap: the current mode's home, then close the drawer (Shell IA 12-04 A-home). */
    onHome: () -> Unit = {},
    /** Bots' waiting count on the mode orb (iOS drawer orb badge). */
    botsWaiting: Int = 0,
    onOpenSession: (AgentSession) -> Unit,
    onNew: () -> Unit,
    onSettings: () -> Unit,
    onRetry: () -> Unit,
    onSearch: () -> Unit,
    onViewAll: () -> Unit,
    /** The A://BOTS row: open the Bots rail over the current mode (WorkspaceShell.openBotsRail, O6). */
    onBots: () -> Unit = {},
    /** More: open ACI (every view lives there). */
    onMore: () -> Unit = {},
    /** A section's ACI view item: open that view's page (WorkspaceShell maps the view id; Browser opens ACI). */
    onOpenView: (String) -> Unit = {},
    /** A view added to the rail ("Add to rail", A7): opens the view in ACI, the way ACI's own rows do. */
    onOpenRailView: (String) -> Unit = onOpenView,
    /** The ACI rail (A5): the view on screen (lit), null on ACI home. Its rows open views through [onOpenView]. */
    aciActiveView: String? = null,
    newOptions: List<NewOption> = emptyList(),
    /**
     * Bots mode's rail (RAIL-SPEC-R75-77): the shell fills it from feature:bots (`botsDrawerRail`), since feature:bots
     * cannot be reached from here without a cycle the other way. Non-null in Bots mode replaces Recents.
     */
    botsRail: (LazyListScope.() -> Unit)? = null,
    /** The Bots rail's one mounted bottom row (Group chats), above the footer; drawn only with [botsRail]. */
    botsBottom: (@Composable () -> Unit)? = null,
    /** The "+" on the BOTS label: create a bot. */
    onCreateBot: (() -> Unit)? = null,
    /** True while the drawer is settled open (Shell IA 3A1): the ACI rail's Big card previews play only then. */
    settledOpen: Boolean = true,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    var status by remember { mutableStateOf(RecentsStatusFilter.All) }
    var date by remember { mutableStateOf(RecentsDateFilter.All) }
    val filtered = status != RecentsStatusFilter.All || date != RecentsDateFilter.All
    val now = System.currentTimeMillis()
    val base = store.sessions
        .filter { it.belongs(mode) }
        .filter {
            when (status) {
                RecentsStatusFilter.All, RecentsStatusFilter.Active -> !it.archived
                RecentsStatusFilter.Completed, RecentsStatusFilter.Archived -> it.archived
            }
        }
        .filter { s -> date.days?.let { d -> now - s.timestampMillis <= d * 86_400_000L } ?: true }
    // Pinned (local ids, RailPinPrefs) come first; Recents are the rest, last 10, then "See all in ...".
    val pinContext = LocalContext.current
    var pinTick by remember { mutableStateOf(0) }
    val pins = remember(pinTick, store.sessions) { RailPinPrefs.pinned(pinContext) }
    val pinned = base.filter { it.id in pins }
    val rest = base.filter { it.id !in pins }
    // Rail sections and the Recents count: device-local prefs (A3). Sections and customize are Home and Code only.
    val railPrefs = remember { pinContext.getSharedPreferences(RailSectionsPrefs.FILE, android.content.Context.MODE_PRIVATE) }
    var sections by remember { mutableStateOf(RailSectionsPrefs.load(railPrefs)) }
    var recentsCount by remember { mutableStateOf(RailSectionsPrefs.recentsCount(railPrefs)) }
    var railViews by remember { mutableStateOf(RailViewsPrefs.load(railPrefs)) }
    var customizing by remember { mutableStateOf(false) }
    var pendingChat by remember { mutableStateOf<AgentSession?>(null) }
    var renamingId by remember { mutableStateOf<String?>(null) }
    var pickerFor by remember { mutableStateOf<String?>(null) }
    var deleteFor by remember { mutableStateOf<String?>(null) }
    val hasSections = mode == ShellMode.Home || mode == ShellMode.Code
    val isCustomizing = customizing && hasSections
    // ACI rail (Shell IA 12-04 A5, web AciRailViews): every view from the ACI home store, Big cards on top; ⋯ edits it.
    val aciViews = com.allternit.feature.computer.AciViewsStore.current(pinContext)
    var aciEditing by remember { mutableStateOf(false) }
    LaunchedEffect(mode, account?.userId) {
        if (mode == ShellMode.Aci) com.allternit.feature.computer.AciComputersStore.refresh(account != null)
        else aciEditing = false
    }
    fun editSections(next: List<RailSection>) { sections = next; RailSectionsPrefs.save(railPrefs, next) }
    fun editViews(next: List<String>) { railViews = next; RailViewsPrefs.save(railPrefs, next) }
    fun newSection() {
        val next = RailSectionsPrefs.add(sections, RailSectionsPrefs.DEFAULT_NAME)
        editSections(next)
        renamingId = next.last().id
    }
    // Every unpinned chat; the drawer shows [visibleRecents] (the count, plus what "Show N more" opened).
    val recents = rest
    val shownCount = pinned.size + recents.size
    // Chats open normally; in customize, tapping one picks it for "Add" on a section.
    val sessionTap: (AgentSession) -> Unit = { s ->
        if (isCustomizing) {
            pendingChat = if (pendingChat?.id == s.id) null else s
        } else {
            onOpenSession(s)
        }
    }
    // The "On <computer>" group (Code only): one live-sessions fetch per reveal, keyed to the recents load.
    val context = LocalContext.current
    // Recents preview: the setting, plus what "Show N more" opened (Desktop recentsExtra, iOS recentsExtra). Edit rail changes the setting.
    var recentsMore by remember { mutableStateOf(RailRecentsPrefs.more(context)) }
    var recentsSeeAll by remember { mutableStateOf(RailRecentsPrefs.seeAll(context)) }
    var recentsExtra by remember(mode, status, date) { androidx.compose.runtime.mutableIntStateOf(0) }
    var editRail by remember { mutableStateOf(false) }
    val visibleRecents = recents.take(recentsCount + if (recentsMore) recentsExtra else 0)
    val live = com.allternit.feature.code.rememberComputerSessions(
        enabled = mode == ShellMode.Code && account != null, periodMs = 0L, refreshKey = store.isLoading,
    )
    // Where the drawer is now (it is slid off screen, never removed, while closed).
    val drawerCoords = remember { arrayOfNulls<androidx.compose.ui.layout.LayoutCoordinates>(1) }
    // Pull-to-search: pulling the list down past the top grows the search button; past
    // PullSearchThreshold it is the blue Search pill (one haptic); release there opens search,
    // an earlier release does nothing (iOS #3377).
    val view = LocalView.current
    val thresholdPx = with(LocalDensity.current) { PullSearchThreshold.toPx() }
    var pull by remember { mutableFloatStateOf(0f) }
    var armed by remember { mutableStateOf(false) }
    val openSearch by androidx.compose.runtime.rememberUpdatedState(onSearch)
    val listState = rememberLazyListState()
    // Shell IA 3A1 (M11): the ACI rail's Big cards show their poster while the list scrolls and play their loop once
    // it has been still for ACI_CARD_STILL_MS, for cards at least a quarter on screen, while the drawer is open;
    // animations off = poster only.
    val aciReduceMotion = com.allternit.core.design.rememberReducedMotion()
    var aciListStill by remember { mutableStateOf(true) }
    LaunchedEffect(listState.isScrollInProgress) {
        if (listState.isScrollInProgress) aciListStill = false
        else { kotlinx.coroutines.delay(ACI_CARD_STILL_MS); aciListStill = true }
    }
    val aciOnScreen by remember(listState) { androidx.compose.runtime.derivedStateOf { aciRowsOnScreen(listState.layoutInfo) } }
    val aciPlayKeys: Set<Any> = if (mode == ShellMode.Aci && settledOpen && aciListStill && !aciReduceMotion) aciOnScreen else emptySet()
    val pullConnection = remember(thresholdPx, listState) {
        object : NestedScrollConnection {
            // Handled before the list (and Compose's overscroll effect) sees the drag, so it works on a
            // short or empty list and on every mode's rail: at the top, a downward drag grows the pull.
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                if (source != NestedScrollSource.UserInput) return Offset.Zero
                if (available.y > 0f && !listState.canScrollBackward) {
                    pull += available.y * 0.6f
                    val now = pull >= thresholdPx
                    if (now && !armed) PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                    armed = now
                    return Offset(0f, available.y)
                }
                // Scrolling back up while pulled shrinks the pull first.
                if (pull > 0f && available.y < 0f) {
                    val used = maxOf(available.y / 0.6f, -pull)
                    pull += used
                    armed = pull >= thresholdPx
                    return Offset(0f, used * 0.6f)
                }
                return Offset.Zero
            }
            override suspend fun onPreFling(available: Velocity): Velocity {
                val open = armed
                pull = 0f
                armed = false
                if (open) openSearch()
                return Velocity.Zero
            }
        }
    }
    Box(modifier.fillMaxSize().statusBarsPadding().onGloballyPositioned { drawerCoords[0] = it }) {
        Column(Modifier.fillMaxSize()) {
            DrawerHeader(
                mode = mode, botsWaiting = botsWaiting, onPickMode = onPickMode, onHome = onHome,
                onCreateBot = if (mode == ShellMode.Bots) onCreateBot else null,
                onSearch = onSearch, pullArmed = armed,
            )
            val rail = if (mode == ShellMode.Bots && account != null) botsRail else null
            Box(Modifier.fillMaxWidth().weight(1f)) {
            LazyColumn(state = listState, modifier = Modifier.fillMaxSize().nestedScroll(pullConnection)) {
              if (rail != null) rail() else {
                // Bots row: the Bots rail opens over this mode; closing it returns here (O6). Not on the Bots rail itself.
                if (mode != ShellMode.Bots) item(key = "bots-row") { BotsRow(waiting = botsWaiting, onClick = onBots) }
                if (mode == ShellMode.Aci) aciRailViews(
                    views = aciViews,
                    editing = aciEditing,
                    active = aciActiveView,
                    playKeys = aciPlayKeys,
                    onEditing = { aciEditing = it },
                    onOpen = onOpenView,
                    onChange = { change -> com.allternit.feature.computer.AciViewsStore.update(pinContext, change) },
                ) else {
                if (isCustomizing) railCustomizeHeader(
                    pendingChat = pendingChat,
                    recentsCount = recentsCount,
                    onRecentsCount = { recentsCount = it; RailSectionsPrefs.setRecentsCount(railPrefs, it) },
                    onNewSection = ::newSection,
                    onDone = { customizing = false; pendingChat = null; renamingId = null },
                    onClearPending = { pendingChat = null },
                )
                if (pinned.isNotEmpty()) {
                    item(key = "pinned-label") {
                        Text(
                            "Pinned", color = c.textSecondary, fontSize = 14.sp,
                            modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 14.dp, top = 12.dp, bottom = 4.dp).semantics { heading() }.testTag("drawerPinnedLabel"),
                        )
                    }
                    items(pinned, key = { "p-${it.id}" }) { session ->
                        RecentRow(session, store, unread = store.isUnread(session), onPinChanged = { pinTick++ }, picked = pendingChat?.id == session.id) { sessionTap(session) }
                    }
                }
                // Views added to the rail (A7, W3b): under Pinned, above the sections; customize shows "Add to rail".
                if (hasSections) railViewsList(
                    RailViewsUi(
                        views = railViews,
                        customizing = isCustomizing,
                        meetingsOn = com.allternit.feature.meetings.MeetingsStore.isEnabled,
                        onToggle = { editViews(RailViewsPrefs.toggle(railViews, it)) },
                        onRemove = { editViews(RailViewsPrefs.remove(railViews, it)) },
                        onMove = { from, to -> editViews(RailViewsPrefs.move(railViews, from, to)) },
                        onOpen = onOpenRailView,
                    ),
                )
                if (hasSections) railSections(
                    RailSectionsUi(
                        sections = sections,
                        sessions = store.sessions.associateBy { it.id },
                        customizing = isCustomizing,
                        pendingChat = pendingChat,
                        renamingId = renamingId,
                        onToggle = { editSections(RailSectionsPrefs.toggle(sections, it)) },
                        onStartRename = { renamingId = it },
                        onRename = { id, name -> editSections(RailSectionsPrefs.rename(sections, id, name)); renamingId = null },
                        onMoveSection = { from, to -> editSections(RailSectionsPrefs.move(sections, from, to)) },
                        onMoveItem = { id, from, to -> editSections(RailSectionsPrefs.moveItem(sections, id, from, to)) },
                        onOpenView = onOpenView,
                        onOpenSession = onOpenSession,
                        onAddPending = { id ->
                            pendingChat?.let { editSections(RailSectionsPrefs.addItem(sections, id, RailSectionItem(RailSectionItem.KIND_SESSION, it.id))) }
                            pendingChat = null
                        },
                        onOpenPicker = { pickerFor = it },
                        onDeleteSection = { deleteFor = it },
                        onRemoveItem = { id, item -> editSections(RailSectionsPrefs.removeItem(sections, id, item)) },
                    ),
                )
                item(key = "recents-label") {
                    RecentsLabel(
                        filtered = filtered,
                        status = status,
                        date = date,
                        onStatus = { status = it },
                        onDate = { date = it },
                    )
                }
                when {
                    account == null -> item(key = "recents-signed-out") {
                        Text(
                            "Sign in to see your chats here.",
                            color = c.textSecondary,
                            fontSize = 14.sp,
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp),
                        )
                    }
                    store.isLoading && !store.hasLoaded -> item(key = "recents-loading") {
                        Box(Modifier.fillMaxWidth().padding(vertical = 24.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(22.dp).semantics { contentDescription = "Loading chats" },
                                strokeWidth = 2.dp,
                                color = c.textSecondary,
                            )
                        }
                    }
                    store.loadError != null && store.sessions.isEmpty() -> item(key = "recents-error") {
                        InlineError(
                            title = "Couldn't load conversations",
                            message = store.loadError.orEmpty(),
                            onRetry = onRetry,
                        )
                    }
                    shownCount == 0 -> item(key = "recents-empty") {
                        if (filtered) EmptyStateDrawer(
                            title = "Nothing matches",
                            message = "Try another filter.",
                            art = com.allternit.core.design.EmptyArtKind.Search,
                            newLabel = mode.newLabel,
                            onNew = onNew,
                        ) else EmptyStateDrawer(
                            title = mode.emptyTitle,
                            message = mode.emptyMessage,
                            art = com.allternit.core.design.EmptyArtKind.Envelope,
                            newLabel = mode.newLabel,
                            onNew = onNew,
                        )
                    }
                    else -> {
                        items(visibleRecents, key = { "s-${it.id}" }) { session ->
                            RecentRow(session, store, unread = store.isUnread(session), onPinChanged = { pinTick++ }, picked = pendingChat?.id == session.id) { sessionTap(session) }
                        }
                        // "Show N more" (N = min(10, left)), then "Show less", then "See all in Sessions" / "See all in Code
                        // sessions" (Eoj 12-05, Desktop R1, iOS). Show more and See all can be switched off in Edit rail.
                        val remaining = recents.size - visibleRecents.size
                        if (recentsMore && remaining > 0) item(key = "recents-more") {
                            DrawerActionRow("Show ${minOf(RailRecentsPrefs.MORE_STEP, remaining)} more", DesignR.drawable.ph_caret_down, "recentsShowMore") {
                                recentsExtra += RailRecentsPrefs.MORE_STEP
                            }
                        } else if (recentsMore && recentsExtra > 0) item(key = "recents-less") {
                            DrawerActionRow("Show less", DesignR.drawable.ph_caret_up, "recentsShowLess") { recentsExtra = 0 }
                        }
                        if (recentsSeeAll) item(key = "recents-see-all") { SeeAllRow(label = mode.seeAllLabel, onClick = onViewAll) }
                    }
                }
                } // ACI has no sessions (DECISIONS "ACI = More"): no Pinned, sections or Recents on its rail.
                // Code: coding-agent sessions running outside Allternit on the computer (R45.3), fetched on each
                // reveal (the recents load). Hidden signed out, on a runtime without the route (404), or when empty.
                val liveRows = live?.rows.orEmpty()
                if (mode == ShellMode.Code && account != null && liveRows.isNotEmpty() && live != null) {
                    item(key = "live-label") {
                        Text(
                            com.allternit.feature.code.OnYourComputer.sectionTitle(liveRows),
                            color = c.textSecondary, fontSize = 14.sp,
                            modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 4.dp).semantics { heading() }.testTag("drawerLiveLabel"),
                        )
                    }
                    items(liveRows, key = { "live-${it.sessionId}" }) { s ->
                        com.allternit.feature.code.ComputerSessionRow(s, live) { id, _ ->
                            // A Move can finish after the drawer closed: only close it (Back) while it is still on screen.
                            val shown = drawerCoords[0]?.let { it.isAttached && it.positionInWindow().x > -it.size.width / 2f } == true
                            openComputerTerminal(context, id, closeDrawer = shown)
                        }
                    }
                }
                // The end of the drawer's sections: Add to rail opens Edit rail (Eoj 12-05, E2). Bots is the row at the
                // top and ACI the mounted row at the bottom, so neither repeats here.
                item(key = "rail-add") { DrawerActionRow("Add to rail", DesignR.drawable.ph_plus, "railAdd") { editRail = true } }
              }
                item(key = "list-end") { Spacer(Modifier.height(12.dp)) }
            }
            // Soft fade into the mounted bottom: no divider.
            Box(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(24.dp)
                    .background(Brush.verticalGradient(listOf(Color.Transparent, c.bgPrimary))),
            )
            }
            // Mounted bottom: More (opens ACI) on Home and Code, Group chats on the Bots rail, then the footer. No divider.
            if (mode == ShellMode.Home || mode == ShellMode.Code) MoreRow(onClick = onMore, onCustomize = { customizing = true })
            // Bots rail: Group chats is the one bottom row (A4), same mounting as More.
            if (rail != null) botsBottom?.invoke()
            DrawerFooter(
                mode = mode,
                account = account,
                onSettings = onSettings,
                onSearch = onSearch,
                onNew = onNew,
                newOptions = newOptions,
                onNewSection = if (hasSections) ({ customizing = false; newSection() }) else null,
            )
            // The + picker and the delete confirm for a section.
            pickerFor?.let { id ->
                sections.firstOrNull { it.id == id }?.let { section ->
                    RailAddPicker(
                        section = section,
                        sessions = store.sessions.filter { it.belongs(mode) || it.id in section.items.map { i -> i.id } },
                        onToggle = { item ->
                            editSections(if (item in section.items) RailSectionsPrefs.removeItem(sections, id, item) else RailSectionsPrefs.addItem(sections, id, item))
                        },
                        onDismiss = { pickerFor = null },
                    )
                }
            }
            deleteFor?.let { id ->
                sections.firstOrNull { it.id == id }?.let { section ->
                    RailDeleteSectionDialog(
                        section,
                        onConfirm = { editSections(RailSectionsPrefs.remove(sections, id)); deleteFor = null },
                        onDismiss = { deleteFor = null },
                    )
                }
            }
        }
    }
    if (editRail) EditRailSheet(
        count = recentsCount,
        more = recentsMore,
        seeAll = recentsSeeAll,
        onCount = { recentsCount = it; RailSectionsPrefs.setRecentsCount(railPrefs, it) },
        onMore = { recentsMore = it; RailRecentsPrefs.setMore(context, it) },
        onSeeAll = { recentsSeeAll = it; RailRecentsPrefs.setSeeAll(context, it) },
        onDismiss = { editRail = false },
    )
}

/** One drawer row the same size as a recent: glyph, title, optional trailing text (iOS railActionRow). */
@Composable
private fun DrawerActionRow(title: String, icon: Int, testTag: String, trailing: String = "", onClick: () -> Unit) {
    val view = LocalView.current
    com.allternit.core.design.QuietSessionRow(
        title = title,
        time = trailing,
        testTag = testTag,
        onClick = { PolishHaptic.perform(view, PolishHaptic.Kind.Light); onClick() },
        leading = { com.allternit.core.design.QuietSessionGlyph(icon) },
    )
}

/**
 * Edit rail: opened by the drawer's "Add to rail" row (Desktop's Edit rail sheet, folded to what the phone drawer has;
 * iOS EditRailSheet). Taps only: how many recents show, "Show more", "See all".
 */
@Composable
private fun EditRailSheet(
    count: Int,
    more: Boolean,
    seeAll: Boolean,
    onCount: (Int) -> Unit,
    onMore: (Boolean) -> Unit,
    onSeeAll: (Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    ShellSheet(title = "Edit rail", onDismiss = onDismiss, testTag = "editRailSheet", trailing = SheetAction("Done", onDismiss, bold = true, testTag = "editRailDone")) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("Recents shown", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.semantics { heading() })
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral.copy(alpha = 0.5f)).padding(3.dp),
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                RailRecentsPrefs.options.forEach { n ->
                    Box(
                        Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
                            .background(if (n == count) c.bgPrimary else Color.Transparent)
                            .testTag("editRailCount$n")
                            .clickable(role = Role.RadioButton, onClickLabel = "Show $n recents") { onCount(n) },
                        contentAlignment = Alignment.Center,
                    ) { Text("$n", color = c.textPrimary, fontSize = 15.sp, fontWeight = if (n == count) FontWeight.SemiBold else FontWeight.Normal) }
                }
            }
            EditRailToggle("Show more in the drawer", more, "editRailMore", onMore)
            EditRailToggle("See all", seeAll, "editRailSeeAll", onSeeAll)
            Text(
                "Bots and ACI sit at the bottom of the drawer. Home and Code are in the mode switcher.",
                color = c.textSecondary, fontSize = 13.sp,
            )
        }
    }
}

@Composable
private fun EditRailToggle(label: String, on: Boolean, testTag: String, onChange: (Boolean) -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag(testTag)
            .clickable(role = Role.Switch, onClickLabel = label) { onChange(!on) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, color = c.textPrimary, fontSize = 16.sp, modifier = Modifier.weight(1f))
        androidx.compose.material3.Switch(checked = on, onCheckedChange = null)
    }
}

private val ShellMode.seeAllLabel: String
    get() = when (this) {
        ShellMode.Home -> "See all in Sessions"
        ShellMode.Code -> "See all in Code sessions"
        else -> "See all"
    }

/**
 * The ACI rail's views (A5; web src/shell/rail/AciRailViews.tsx): "Views ⋯", the Big cards two to a row (live line:
 * "Recent: host" for Browser, "2 of 3 online" for Computers), then every other shown view in the user's order, the one
 * on screen lit. ⋯ edits the same store as ACI home's ✎ sheet: show / hide, Big, Move up / down, Done.
 * Test ids: `drawerAciViewsLabel`, `drawerAciEdit`, `drawerAciDone`, `drawerAciBig_<id>`, `drawerAciBigPreview_<id>`, `drawerAciRow_<id>`,
 * `drawerAciEditRow_<id>`, `drawerAciHide_<id>`, `drawerAciBigToggle_<id>`, `drawerAciUp_<id>`, `drawerAciDown_<id>`.
 */
private fun LazyListScope.aciRailViews(
    views: com.allternit.feature.computer.AciViewsState,
    editing: Boolean,
    active: String?,
    /** The rows whose Big cards play their preview loop now (Shell IA 3A1); empty = posters. */
    playKeys: Set<Any>,
    onEditing: (Boolean) -> Unit,
    onOpen: (String) -> Unit,
    onChange: ((com.allternit.feature.computer.AciViewsState) -> com.allternit.feature.computer.AciViewsState) -> Unit,
) {
    item(key = "aci-views-label") {
        val c = AllternitTheme.colors
        Row(
            Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 8.dp).testTag("drawerAciViewsLabel"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("Views", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f).semantics { heading() })
            if (editing) {
                Box(
                    Modifier.heightIn(min = 40.dp).clip(RoundedCornerShape(10.dp)).testTag("drawerAciDone")
                        .clickable(role = Role.Button, onClick = { onEditing(false) }).padding(horizontal = 12.dp),
                    contentAlignment = Alignment.Center,
                ) { Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
            } else {
                Box(
                    Modifier.size(40.dp).clip(CircleShape).testTag("drawerAciEdit")
                        .clickable(role = Role.Button, onClickLabel = "Edit the views", onClick = { onEditing(true) })
                        .semantics { contentDescription = "Edit the views" },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_dots_three), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(20.dp)) }
            }
        }
    }
    if (editing) {
        views.order.forEachIndexed { index, id ->
            item(key = "aci-edit-$id") {
                AciEditRow(
                    id = id,
                    hidden = id in views.hidden,
                    big = id in views.big,
                    canUp = index > 0,
                    canDown = index < views.order.lastIndex,
                    onHide = { onChange { it.toggleHidden(id) } },
                    onBig = { onChange { it.toggleBig(id) } },
                    onMove = { by -> onChange { s -> s.order.indexOf(id).let { from -> s.move(from, from + by) } } },
                )
            }
        }
        return
    }
    val shown = views.visible
    val big = shown.filter { it in views.big }
    big.chunked(2).forEachIndexed { i, pair ->
        val rowKey = "aci-big-$i"
        item(key = rowKey) {
            Row(
                Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Min).padding(horizontal = 8.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                pair.forEach { id -> AciBigCard(id, lit = active == id, play = rowKey in playKeys, onClick = { onOpen(id) }, modifier = Modifier.weight(1f).fillMaxHeight()) }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
    items(shown.filter { it !in views.big }, key = { "aci-row-$it" }) { id ->
        AciViewRow(id, lit = active == id, onClick = { onOpen(id) })
    }
}

/**
 * A Big card on the ACI rail: the view's hero preview (poster, or the muted loop while [play]; Shell IA 3A1), then
 * icon, name and one live line. A tap opens the view.
 */
@Composable
private fun AciBigCard(id: String, lit: Boolean, play: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val meta = com.allternit.feature.computer.AciViews.meta(id)
    val line = when (id) {
        "browser" -> com.allternit.feature.computer.AciBrowserRecent.current(context)?.let { "Recent: ${it.host.ifEmpty { it.url }}" } ?: "Start page"
        "computers" -> com.allternit.feature.computer.AciComputersStore.state.keyLine
        // The live line ACI home loaded ("15 projects", "No models yet"); the blurb until then.
        else -> com.allternit.feature.computer.AciKeyLines.of(id) ?: meta.blurb.substringBefore('.')
    }
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier
            .clip(shape)
            .background(if (lit) c.fillNeutral else c.bgPrimary)
            .border(1.dp, c.borderSubtle, shape)
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .semantics(mergeDescendants = true) {
                contentDescription = "${meta.label}, $line"
                if (lit) stateDescription = "Open"
            }
            .padding(10.dp)
            .testTag("drawerAciBig_$id"),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (hasAciCardPreview(id)) {
            AciCardPreview(
                id, play,
                Modifier.fillMaxWidth().aspectRatio(ACI_CARD_PREVIEW_RATIO).clip(RoundedCornerShape(8.dp)).testTag("drawerAciBigPreview_$id"),
            )
            Spacer(Modifier.height(2.dp))
        }
        Icon(painterResource(meta.icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
        Text(meta.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(line, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** An ACI view row on the rail (the same row shape as the drawer's other rows). */
@Composable
private fun AciViewRow(id: String, lit: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val meta = com.allternit.feature.computer.AciViews.meta(id)
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (lit) c.fillNeutral else Color.Transparent)
            .testTag("drawerAciRow_$id")
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .semantics { if (lit) stateDescription = "Open" }
            .heightIn(min = 44.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(meta.icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(meta.label, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/**
 * A row while editing the ACI rail: − / + (hide / show), Big, Move up / down, and a grip to drag (A5 gap c: the same drag
 * as ACI home's ✎ sheet, a drag of half a row moves it one place). Every drag has its visible tap (Move up / down).
 */
@Composable
private fun AciEditRow(
    id: String, hidden: Boolean, big: Boolean, canUp: Boolean, canDown: Boolean,
    onHide: () -> Unit, onBig: () -> Unit, onMove: (Int) -> Unit,
) {
    val c = AllternitTheme.colors
    val meta = com.allternit.feature.computer.AciViews.meta(id)
    val rowPx = with(LocalDensity.current) { 44.dp.toPx() }
    var dragging by remember { mutableStateOf(false) }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    // The grip's gesture outlives recompositions: read the latest bounds and mover.
    val up by androidx.compose.runtime.rememberUpdatedState(canUp)
    val down by androidx.compose.runtime.rememberUpdatedState(canDown)
    val move by androidx.compose.runtime.rememberUpdatedState(onMove)
    @Composable
    fun small(icon: Int, label: String, tag: String, enabled: Boolean = true, onClick: () -> Unit) {
        Box(
            Modifier.size(36.dp).clip(CircleShape).testTag(tag)
                .clickable(enabled = enabled, role = Role.Button, onClickLabel = label, onClick = onClick)
                .semantics { contentDescription = label },
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(icon), contentDescription = null, tint = if (enabled) c.textSecondary else c.borderStrong, modifier = Modifier.size(16.dp)) }
    }
    Row(
        Modifier.fillMaxWidth()
            .zIndex(if (dragging) 1f else 0f)
            .graphicsLayer { translationY = if (dragging) dragOffset else 0f; shadowElevation = if (dragging) 8f else 0f }
            .background(c.bgPrimary)
            .padding(start = 8.dp, end = 4.dp).heightIn(min = 44.dp).testTag("drawerAciEditRow_$id"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        small(if (hidden) DesignR.drawable.ph_plus_circle else DesignR.drawable.ph_minus_circle_fill, if (hidden) "Show ${meta.label}" else "Hide ${meta.label}", "drawerAciHide_$id", onClick = onHide)
        Row(
            Modifier.weight(1f).padding(start = 6.dp).alpha(if (hidden) 0.45f else 1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(painterResource(meta.icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
            Text(meta.label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box(
            Modifier.heightIn(min = 36.dp).clip(RoundedCornerShape(8.dp)).testTag("drawerAciBigToggle_$id")
                .clickable(role = Role.Switch, onClickLabel = if (big) "Make ${meta.label} a normal row" else "Make ${meta.label} a Big card", onClick = onBig)
                .semantics { stateDescription = if (big) "Big card" else "Normal row" }
                .padding(horizontal = 4.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "Big", color = if (big) c.textPrimary else c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(if (big) c.borderStrong.copy(alpha = 0.35f) else c.fillNeutral).padding(horizontal = 8.dp, vertical = 3.dp),
            )
        }
        small(DesignR.drawable.ph_arrow_up, "Move ${meta.label} up", "drawerAciUp_$id", enabled = canUp) { onMove(-1) }
        small(DesignR.drawable.ph_arrow_down, "Move ${meta.label} down", "drawerAciDown_$id", enabled = canDown) { onMove(1) }
        Box(
            Modifier.size(36.dp)
                .pointerInput(id) {
                    detectDragGestures(
                        onDragStart = { dragging = true; dragOffset = 0f },
                        onDragEnd = { dragging = false; dragOffset = 0f },
                        onDragCancel = { dragging = false; dragOffset = 0f },
                    ) { change, amount ->
                        change.consume()
                        dragOffset += amount.y
                        if (dragOffset > rowPx / 2 && down) { move(1); dragOffset -= rowPx }
                        else if (dragOffset < -rowPx / 2 && up) { move(-1); dragOffset += rowPx }
                    }
                }
                .clearAndSetSemantics {}
                .testTag("drawerAciGrip_$id"),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(DesignR.drawable.ph_dots_three_vertical), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(16.dp)) }
    }
}

/** The Bots row: a normal drawer row (Bots mode glyph at row-icon size, played once on press, "Bots" in row text) with the waiting-bots badge (test id `drawerBotsRow`). */
@Composable
private fun BotsRow(waiting: Int, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    var press by remember { mutableIntStateOf(0) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .testTag("drawerBotsRow")
            .clickable(role = Role.Button, onClickLabel = "Opens Bots", onClick = { press++; onClick() })
            .semantics { contentDescription = if (waiting > 0) "Bots, $waiting unread" else "Bots" }
            .heightIn(min = 44.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Motion plays once per press; ModeGlyph keeps it still when system animations are off.
        com.allternit.core.design.ModeGlyph(com.allternit.core.design.ModeGlyphKind.Bots, tint = c.textPrimary, size = 20.dp, playKey = press)
        Text("Bots", color = c.textPrimary, fontSize = 16.sp)
        Spacer(Modifier.weight(1f))
        if (waiting > 0) ModeDialBadge(waiting)
    }
}

/** "See all in Sessions" under Recents (test id `recentsSeeAll`). */
@Composable
private fun SeeAllRow(label: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .testTag("recentsSeeAll")
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick)
            .heightIn(min = 40.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Text(label, color = c.textSecondary, fontSize = 14.sp)
        Icon(painterResource(DesignR.drawable.ph_caret_right), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(11.dp))
    }
}

/** More: the one bottom row; opens ACI, which holds every view (test id `drawerMore`). */
@Composable
private fun MoreRow(onClick: () -> Unit, onCustomize: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(c.bgPrimary)
            .padding(start = 8.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier
                .weight(1f)
                .clip(RoundedCornerShape(10.dp))
                .testTag("drawerMore")
                .clickable(role = Role.Button, onClickLabel = "Opens ACI", onClick = onClick)
                .heightIn(min = 44.dp)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_dots_three), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
            // D1 (Eoj 12-05): "ACI" with the long name in small type under it (web row, ai #1663).
            Column(verticalArrangement = Arrangement.spacedBy(0.dp)) {
                Text("ACI", color = c.textPrimary, fontSize = 16.sp)
                Text("Allternit Computer Interface", color = c.textSecondary, fontSize = 12.sp)
            }
        }
        // The ⋯ starts customize: sections, views, recents (a visible tap, no long-press).
        Box(
            Modifier.size(44.dp).clip(CircleShape).testTag("drawerMoreCustomize")
                .clickable(role = Role.Button, onClickLabel = "Customize the rail", onClick = onCustomize)
                .semantics { contentDescription = "Customize the rail" },
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(DesignR.drawable.ph_dots_three), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(20.dp)) }
    }
}

/**
 * `phone-drawer-top-modes`: the pixel wordmark and the
 * solid mode orb at the right; its pill opens LEFT over the wordmark (Shell IA 12-04). Search lives in the footer.
 */
@Composable
private fun DrawerHeader(
    mode: ShellMode,
    botsWaiting: Int,
    onPickMode: (ShellMode) -> Unit,
    /** Wordmark tap: the home page of the current mode (Shell IA 12-04 A-home). */
    onHome: () -> Unit = {},
    onCreateBot: (() -> Unit)? = null,
    onSearch: () -> Unit,
    pullArmed: Boolean = false,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var orbOpen by remember { mutableStateOf(false) }
    BackHandler(enabled = orbOpen) { orbOpen = false }
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 14.dp, top = 6.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // ShellWordmark: A://TERNIT on Home; ACI shows its word alone (Eoj 2026-11-24); the Bots rail shows A://BOTS.
        Box(
            modifier = Modifier.padding(start = 8.dp).weight(1f).heightIn(min = 44.dp).testTag("shellWordmark${mode.raw}"),
            contentAlignment = Alignment.CenterStart,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                val homeLabel = when (mode) {
                    ShellMode.Home -> "Go to Home"
                    ShellMode.Code -> "Go to Code home"
                    ShellMode.Aci -> "Go to ACI home"
                    else -> "Go to Bots home"
                }
                Row(
                    modifier = Modifier
                        .heightIn(min = 44.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .testTag("drawerWordmarkHome")
                        .clickable(role = Role.Button, onClickLabel = homeLabel) {
                            PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                            onHome()
                        }
                        .semantics { contentDescription = homeLabel },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                when {
                    mode == ShellMode.Code -> GizziCodeWordmark(height = 15.dp)
                    // The Bots rail: pixel A:// mark + BOTS, matching the A://BOTS row that opens it (Shell IA 12-04).
                    mode == ShellMode.Bots -> {
                        com.allternit.core.design.AProtocolMark(height = 16.dp)
                        PixelWordmark(height = 16.dp, suffix = "BOTS", wordOnly = true)
                    }
                    mode.wordmarkSuffix.isNotEmpty() -> PixelWordmark(height = 16.dp, suffix = mode.wordmarkSuffix, wordOnly = true)
                    else -> PixelWordmark(height = 16.dp)
                }
                }
                // Bots: "+" on the BOTS label creates a bot (RAIL-SPEC section 1).
                if (onCreateBot != null) Box(
                    Modifier.size(44.dp).clickable(role = Role.Button, onClickLabel = "Create bot", onClick = onCreateBot).testTag("drawerCreateBot"),
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_plus), contentDescription = "Create bot", tint = c.textSecondary, modifier = Modifier.size(18.dp)) }
            }
        }
        if (pullArmed) {
            // Past the pull threshold: the blue Search pill; releasing the pull opens search, a tap does too.
            Row(
                modifier = Modifier
                    .height(40.dp)
                    .clip(CircleShape)
                    .background(Color(0xFF2563EB))
                    .testTag("drawerPullSearch")
                    .clickable(role = Role.Button, onClickLabel = "Search chats, projects and bots", onClick = onSearch)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_magnifying_glass), contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                Text("Search", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            }
        }
        // The resting orb keeps the waiting badge A1 gave it (botsWaiting); the A://BOTS row carries its own.
        ModeOrb(
            mode = mode,
            expanded = orbOpen,
            onExpandedChange = { orbOpen = it },
            onPick = { orbOpen = false; onPickMode(it) },
            onOpenHub = null,
            botsWaiting = botsWaiting,
            popupAlignment = Alignment.TopEnd,
        )
    }
}

/** How far the rail list is pulled down before the search button becomes the Search pill (iOS pullThreshold 60). */
private val PullSearchThreshold = 60.dp

/** 40dp glass circle (`phone-round-btn`): Search. */
@Composable
private fun RoundButton(icon: Int, label: String, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    GlassCircleButton(onClick = onClick, contentDescription = label, modifier = Modifier.testTag(testTag)) {
        Icon(painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
    }
}

/** Recents · filter (iOS recentsLabel; View all became the See all row, Eoj 12-05). */
@Composable
private fun RecentsLabel(
    filtered: Boolean,
    status: RecentsStatusFilter,
    date: RecentsDateFilter,
    onStatus: (RecentsStatusFilter) -> Unit,
    onDate: (RecentsDateFilter) -> Unit,
) {
    val c = AllternitTheme.colors
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 34.dp).padding(start = 20.dp, end = 14.dp, top = 12.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text("Recents", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f).semantics { heading() })
        Box {
            Box(
                modifier = Modifier
                    .size(36.dp)
                    .clip(CircleShape)
                    .testTag("recentsFilter")
                    .clickable(role = Role.Button, onClickLabel = if (filtered) "Filter recents (filtered)" else "Filter recents") { menu = true }
                    .semantics { contentDescription = if (filtered) "Filter recents (filtered)" else "Filter recents" },
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(DesignR.drawable.ph_sliders_horizontal), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
                if (filtered) Box(Modifier.align(Alignment.TopEnd).padding(top = 6.dp, end = 6.dp).size(6.dp).clip(CircleShape).background(c.textPrimary))
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
                Text("Status", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
                RecentsStatusFilter.entries.forEach { f -> MenuRow(icon = null, title = f.label, checked = f == status) { onStatus(f) } }
                Text("Last activity", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
                RecentsDateFilter.entries.forEach { f -> MenuRow(icon = null, title = f.label, checked = f == date) { onDate(f) } }
            }
        }
    }
}

/** iOS FriendlyInlineStateView (offline): amber tile, title and line, then a small Retry pill. */
@Composable
private fun InlineError(title: String, message: String, onRetry: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 16.dp).testTag("drawerRecentsError")) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Top) {
            Box(
                Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(AllternitStatic.StatusWarning.copy(alpha = 0.16f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(com.allternit.core.design.R.drawable.ph_wifi_slash), contentDescription = null, tint = AllternitStatic.StatusWarning, modifier = Modifier.size(18.dp))
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(message, color = c.textSecondary, fontSize = 14.sp, lineHeight = 19.sp)
            }
        }
        Text(
            "Retry",
            color = c.textPrimary,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier
                .padding(top = 10.dp)
                .shadow(3.dp, CircleShape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.08f))
                .clip(CircleShape)
                .background(c.bgPrimary)
                .border(1.dp, c.borderSubtle, CircleShape)
                .testTag("drawerRecentsRetry")
                .clickable(role = Role.Button, onClick = onRetry)
                .padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}

/** The Arc empty state: icon tile, title, line, and the mode's New button (iOS emptyState). */
@Composable
private fun EmptyStateDrawer(title: String, message: String, newLabel: String, onNew: () -> Unit, art: com.allternit.core.design.EmptyArtKind) {
    val c = AllternitTheme.colors
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 40.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        com.allternit.core.design.EmptyArt(art)
        Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 12.dp))
        Text(message, color = c.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 8.dp))
        Row(
            modifier = Modifier
                .padding(top = 20.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(c.accentPrimary)
                .testTag("drawerEmptyNew")
                .clickable(role = Role.Button, onClick = onNew)
                .padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_note_pencil), contentDescription = null, tint = c.onAccent, modifier = Modifier.size(13.dp))
            Text(newLabel, color = c.onAccent, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        }
    }
}

@Composable
internal fun RecentRow(session: AgentSession, store: ShellSessionsStore, unread: Boolean = false, onPinChanged: () -> Unit = {}, picked: Boolean = false, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var renaming by remember { mutableStateOf(false) }
    var draft by remember { mutableStateOf("") }
    var failure by remember { mutableStateOf<String?>(null) }
    var confirmDelete by remember { mutableStateOf(false) }
    // Terminal runs (ACI) keep their own name and are not archived from here.
    val editable = !session.isTerminal
    val hold = rememberHoldFor(
        session,
        editable = editable,
        onRename = if (editable) ({ draft = session.name.orEmpty(); renaming = true }) else null,
        onArchive = if (editable) ({ scope.launch { store.setArchived(session.id, true)?.let { failure = it } } }) else null,
        onDelete = { confirmDelete = true },
        onPinChanged = onPinChanged,
    )
    com.allternit.core.design.SessionHoldOverlay(hold)
    if (renaming) androidx.compose.material3.AlertDialog(
        onDismissRequest = { renaming = false },
        title = { Text("Rename") },
        text = { androidx.compose.material3.OutlinedTextField(value = draft, onValueChange = { draft = it }, singleLine = true) },
        confirmButton = {
            androidx.compose.material3.TextButton(onClick = {
                renaming = false
                val next = draft.trim()
                if (next.isNotEmpty() && next != session.name.orEmpty()) scope.launch { store.rename(session.id, next)?.let { failure = it } }
            }) { Text("Save") }
        },
        dismissButton = { androidx.compose.material3.TextButton(onClick = { renaming = false }) { Text("Cancel") } },
    )
    if (confirmDelete) androidx.compose.material3.AlertDialog(
        onDismissRequest = { confirmDelete = false },
        title = { Text(if (session.isTerminal) "End and delete?" else "Delete this chat?") },
        text = { Text("“${session.title}” will be deleted for good.") },
        confirmButton = {
            androidx.compose.material3.TextButton(onClick = {
                confirmDelete = false
                scope.launch { store.delete(session.id)?.let { failure = it } }
            }) { Text("Delete", color = AllternitStatic.StatusError) }
        },
        dismissButton = { androidx.compose.material3.TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
    )
    failure?.let { message ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { failure = null },
            title = { Text("Something went wrong") },
            text = { Text(message) },
            confirmButton = { androidx.compose.material3.TextButton(onClick = { failure = null }) { Text("OK") } },
        )
    }
    com.allternit.core.design.QuietSessionRow(
        title = session.title,
        emphasized = picked,
        onLongClick = hold::show,
        time = relativeTime(session.timestampMillis),
        testTag = "recentRow${session.id}",
        onClick = onClick,
        leading = { com.allternit.core.design.QuietSessionGlyph(sessionIcon(session)) },
        status = {
            if (unread) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(AllternitStatic.AccentChat).testTag("recentUnread${session.id}"))
            }
            if (session.isTerminal) {
                Text(
                    text = "TERMINAL",
                    color = c.textSecondary,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .background(c.borderStrong.copy(alpha = c.borderStrong.alpha * 0.5f))
                        .padding(horizontal = 5.dp, vertical = 1.dp),
                )
            }
        },
    )
}

/**
 * `phone-rail-foot` (iOS footer): account (status menu, Settings), Search, and the dark New pill.
 * Mounted at the bottom in the rail's own colour; the New menu opens upward from the pill.
 */
@Composable
private fun DrawerFooter(
    mode: ShellMode,
    account: Account?,
    onSettings: () -> Unit,
    onSearch: () -> Unit,
    onNew: () -> Unit,
    newOptions: List<NewOption>,
    /** "New section" in the New menu (Home and Code); null hides it. */
    onNewSection: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var newMenu by remember { mutableStateOf(false) }
    // The New pill is a glass pill (press scale .94); a tap opens the New menu upward (Shell IA 12-04 DECISIONS item 2,
    // as phone web P3 and iOS I5).
    val pillSource = remember { MutableInteractionSource() }
    val pillPressed by pillSource.collectIsPressedAsState()
    val pillScale by animateFloatAsState(if (pillPressed) 0.94f else 1f, spring(dampingRatio = 0.49f, stiffness = 600f), label = "newPillPress")
    val name = account?.displayName ?: "Not signed in"
    Row(
        modifier = modifier
            .fillMaxWidth()
            // One rail colour top to bottom: the footer is the rail's own colour, no separate band.
            .background(c.bgPrimary)
            .navigationBarsPadding()
            .padding(start = 14.dp, end = 14.dp, top = 8.dp, bottom = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // The account row: "Name · Status" with a dot; the menu holds the 4 statuses and "Account settings" (iOS UserStatusAccountMenu).
        var statusMenu by remember { mutableStateOf(false) }
        var status by remember { mutableStateOf(com.allternit.core.api.UserStatus.Online) }
        val statusClient = remember { com.allternit.core.api.UserStatusClient(ShellApi.okHttp, com.allternit.core.api.ApiConfig().cloudBaseUrl) }
        val statusScope = androidx.compose.runtime.rememberCoroutineScope()
        androidx.compose.runtime.LaunchedEffect(account?.userId) {
            if (account != null) statusClient.get()?.let { status = it }
        }
        Box {
            GlassCircleButton(
                onClick = { statusMenu = true },
                contentDescription = "$name, ${status.title}",
                modifier = Modifier.testTag("drawerSettings"),
                size = 44.dp,
            ) {
                AccountAvatar(account, size = 30)
            }
            Box(
                Modifier.align(Alignment.BottomEnd).padding(4.dp).size(10.dp).clip(CircleShape)
                    .background(statusColor(status))
                    .border(1.5.dp, c.bgPrimary, CircleShape),
            )
            DropdownMenu(expanded = statusMenu, onDismissRequest = { statusMenu = false }) {
                androidx.compose.material3.DropdownMenuItem(
                    enabled = false,
                    text = { Text("$name · ${status.title}", color = c.textSecondary, fontSize = 13.sp) },
                    onClick = {},
                )
                com.allternit.core.api.UserStatus.entries.forEach { item ->
                    androidx.compose.material3.DropdownMenuItem(
                        text = {
                            Column {
                                Text(item.title, color = c.textPrimary, fontSize = 15.sp)
                                if (item.subline.isNotEmpty()) Text(item.subline, color = c.textSecondary, fontSize = 12.sp)
                            }
                        },
                        leadingIcon = { Box(Modifier.size(8.dp).clip(CircleShape).background(statusColor(item))) },
                        trailingIcon = if (status == item) ({ Icon(painterResource(DesignR.drawable.ph_check), contentDescription = "Current", tint = c.textPrimary, modifier = Modifier.size(16.dp)) }) else null,
                        onClick = {
                            statusMenu = false
                            val previous = status
                            status = item
                            statusScope.launch { if (!statusClient.set(item)) status = previous }
                        },
                    )
                }
                androidx.compose.material3.HorizontalDivider()
                androidx.compose.material3.DropdownMenuItem(
                    text = { Text("Account settings", color = c.textPrimary, fontSize = 15.sp) },
                    onClick = { statusMenu = false; onSettings() },
                )
            }
        }
        val meetingsContext = androidx.compose.ui.platform.LocalContext.current
        androidx.compose.runtime.LaunchedEffect(account) { com.allternit.feature.meetings.MeetingsStore.refreshFlag(meetingsContext, signedIn = account != null) }
        // iOS keeps the agenda watched app-wide: banners post with the Meetings screen closed.
        androidx.compose.runtime.LaunchedEffect(account) { com.allternit.feature.meetings.MeetingsStore.watch(meetingsContext, signedIn = account != null) }
        RoundButton(DesignR.drawable.ph_magnifying_glass, "Search chats, projects and bots", "drawerSearch", onSearch)
        Spacer(Modifier.weight(1f))
        Box {
        Row(
            modifier = Modifier
                .graphicsLayer { scaleX = pillScale; scaleY = pillScale }
                .shadow(6.dp, CircleShape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.12f))
                .clip(CircleShape)
                .background(c.textPrimary)
                .testTag("drawerNewPill")
                // Tap opens the New menu (iOS I5 newPill Menu, phone web P3); no press-and-hold.
                .clickable(
                    interactionSource = pillSource,
                    indication = null,
                    role = Role.Button,
                    onClickLabel = "Open the New menu",
                ) {
                    PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                    newMenu = true
                }
                .semantics { contentDescription = "New" }
                .height(44.dp)
                .padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_plus), contentDescription = null, tint = c.bgPrimary, modifier = Modifier.size(18.dp))
            Text("New", color = c.bgPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium)
        }
        DropdownMenu(
            expanded = newMenu,
            onDismissRequest = { newMenu = false },
            shape = RoundedCornerShape(16.dp),
            containerColor = c.bgPrimary,
        ) {
            // Home / Code: the contract order (New chat, New Code session, New automation task, New project, New section),
            // then the phone extras Quick task and Continue CLI session (DECISIONS "New menu extras", iOS I5).
            // ACI and the Bots rail have no contract items: the mode's own new item (the old tap) comes first.
            val split = newOptions.indexOfLast { it.id in CONTRACT_NEW_IDS } + 1
            if (split == 0) {
                MenuRow(
                    if (mode == ShellMode.Aci) DesignR.drawable.ph_globe else com.allternit.core.design.R.drawable.ph_note_pencil,
                    mode.newLabel, testTag = "drawerNewmode",
                ) {
                    newMenu = false
                    onNew()
                }
            }
            newOptions.take(split).forEach { option ->
                MenuRow(option.icon, option.label, testTag = "drawerNew${option.id}") {
                    newMenu = false
                    option.action()
                }
            }
            if (onNewSection != null) MenuRow(com.allternit.core.design.R.drawable.ph_folder_plus, "New section", testTag = "drawerNewSection") {
                newMenu = false
                onNewSection()
            }
            newOptions.drop(split).forEach { option ->
                MenuRow(option.icon, option.label, testTag = "drawerNew${option.id}") {
                    newMenu = false
                    option.action()
                }
            }
        }
        }
    }
}

/** The ids of the Home / Code contract New items in [NewOption] (ShellIA.newMenuItems without New section, which the drawer owns). */
private val CONTRACT_NEW_IDS = setOf("chat", "code", "automation", "project")

/** A way to start from the New pill's menu (iOS HistorySidebarView NewOption). */
internal data class NewOption(val id: String, val label: String, val icon: Int, val action: () -> Unit)

/** Presence dot colours, as iOS UserStatusDot: green, blue, red, gray. */
private fun statusColor(s: com.allternit.core.api.UserStatus): Color = when (s) {
    com.allternit.core.api.UserStatus.Online -> Color(0xFF16A34A)
    com.allternit.core.api.UserStatus.Autopilot -> Color(0xFF2563EB)
    com.allternit.core.api.UserStatus.Dnd -> Color(0xFFDC2626)
    com.allternit.core.api.UserStatus.Away -> Color(0xFF9CA3AF)
}

/** The account initial in a neutral circle (iOS avatarInitial on BorderStrong). */
@Composable
internal fun AccountAvatar(account: Account?, size: Int) {
    val c = AllternitTheme.colors
    val initial = account?.displayName?.firstOrNull()?.uppercaseChar()?.toString() ?: "?"
    Box(
        modifier = Modifier.size(size.dp).clip(CircleShape).background(c.borderStrong),
        contentAlignment = Alignment.Center,
    ) {
        Text(initial, color = c.textPrimary, fontSize = (size * 0.43f).sp, fontWeight = FontWeight.SemiBold)
    }
}

/** Width helper so the shell and the drawer agree: min(80% of the screen, 360dp), iOS WorkspaceShell `sidebarWidth`. */
internal fun drawerWidth(screenWidth: androidx.compose.ui.unit.Dp): androidx.compose.ui.unit.Dp =
    minOf(screenWidth * 0.80f, 360.dp)

// MARK: - Hold preview wiring (shared by the drawer rows and the overview cards)

/** Last message lines per session, loaded once per app run (`GET agent-sessions/:id/messages`). */
private val holdLineCache = java.util.concurrent.ConcurrentHashMap<String, List<com.allternit.core.design.SessionHoldLine>>()

private suspend fun loadHoldLines(id: String): List<com.allternit.core.design.SessionHoldLine>? {
    holdLineCache[id]?.let { return it }
    val r = ShellApi.api.listAgentSessionMessages(id) as? com.allternit.core.api.ApiResult.Ok ?: return null
    val lines = r.value.takeLast(8).mapNotNull { m ->
        val t = m.content.trim()
        if (t.isEmpty()) null else com.allternit.core.design.SessionHoldLine(user = m.role == "user", text = t)
    }.takeLast(3)
    if (lines.isNotEmpty()) holdLineCache[id] = lines
    return lines
}

/** Shares the session as plain text through the system sheet; returns an error sentence or null. */
private suspend fun shareHeldSession(context: android.content.Context, s: AgentSession): String? {
    val r = ShellApi.api.listAgentSessionMessages(s.id) as? com.allternit.core.api.ApiResult.Ok
        ?: return "Couldn't load “${s.title}” to share. Check your connection and try again."
    val text = buildString {
        append(s.title).append("\n\n")
        r.value.filter { it.content.isNotBlank() }.forEach { append(if (it.role == "user") "You: " else "Assistant: ").append(it.content.trim()).append("\n\n") }
    }.trim()
    val send = android.content.Intent(android.content.Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(android.content.Intent.EXTRA_SUBJECT, s.title)
        putExtra(android.content.Intent.EXTRA_TEXT, text)
    }
    context.startActivity(android.content.Intent.createChooser(send, "Share chat").addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
    return null
}

/**
 * The hold preview for one session: Pin/Unpin (local, as the rail pins), Rename, Share, Archive. Rename and
 * Archive are left out when the handler is null (session types that cannot do them). There is no "Move to
 * project" on Android yet, so the menu does not list it.
 */
@Composable
internal fun rememberHoldFor(
    s: AgentSession,
    editable: Boolean,
    onRename: (() -> Unit)?,
    onArchive: (() -> Unit)?,
    onDelete: (() -> Unit)? = null,
    onPinChanged: () -> Unit = {},
): com.allternit.core.design.SessionHoldState {
    val context = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    return com.allternit.core.design.rememberSessionHold(
        title = s.title,
        actions = {
            val pinned = s.id in RailPinPrefs.pinned(context)
            buildList {
                add(com.allternit.core.design.SessionHoldAction(if (pinned) "Unpin" else "Pin", if (pinned) DesignR.drawable.ph_push_pin_slash else DesignR.drawable.ph_push_pin) {
                    val now = RailPinPrefs.pinned(context)
                    RailPinPrefs.set(context, if (pinned) now - s.id else now + s.id)
                    onPinChanged()
                })
                if (editable && onRename != null) add(com.allternit.core.design.SessionHoldAction("Rename", DesignR.drawable.ph_note_pencil) { onRename() })
                add(com.allternit.core.design.SessionHoldAction("Share", DesignR.drawable.ph_export) {
                    scope.launch {
                        shareHeldSession(context, s)?.let { android.widget.Toast.makeText(context, it, android.widget.Toast.LENGTH_LONG).show() }
                    }
                })
                if (editable && onArchive != null) add(com.allternit.core.design.SessionHoldAction("Archive", DesignR.drawable.ph_tray) { onArchive() })
                onDelete?.let { del -> add(com.allternit.core.design.SessionHoldAction("Delete", DesignR.drawable.ph_trash, destructive = true) { del() }) }
            }
        },
        load = { loadHoldLines(s.id) },
    )
}

/**
 * Opens a computer terminal from the shell's live rows: the workspace routes it into Code (MainActivity.openLiveUrl,
 * the blocked-push path). From the drawer, a Back closes the drawer over it.
 */
internal fun openComputerTerminal(context: android.content.Context, terminalId: String, closeDrawer: Boolean) {
    var ctx: android.content.Context? = context
    while (ctx is android.content.ContextWrapper && ctx !is MainActivity) ctx = ctx.baseContext
    val activity = ctx as? MainActivity ?: return
    activity.openLiveUrl("/terminal/$terminalId")
    if (closeDrawer) activity.onBackPressedDispatcher.onBackPressed()
}
