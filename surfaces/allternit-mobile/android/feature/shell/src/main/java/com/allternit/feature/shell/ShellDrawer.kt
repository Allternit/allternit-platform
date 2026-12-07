package com.allternit.feature.shell

import com.allternit.core.design.GizziCodeWordmark
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.MatrixLogo
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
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
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR

/**
 * The drawer (iOS HistorySidebarView, phone Arc drawer), sessions only. Top line: the pixel
 * wordmark, Needs you and Search. Then Recents with "View all ›" and the filter, the session
 * rows (mode glyph, title, unread dot), and a floating footer: the account avatar (Settings)
 * bottom-left and the dark New pill bottom-right. Pages (Projects, Artifacts, Automation Tasks,
 * Customize, ACI rows, Phones, Meetings) live in the wordmark pages menu, not here.
 */
@Composable
internal fun ShellDrawer(
    mode: ShellMode,
    account: Account?,
    store: ShellSessionsStore,
    /** A mode picked in the drawer's mode orb (tap-only; Shelves is the composer orb's hold). */
    onPickMode: (ShellMode) -> Unit,
    /** Bots' waiting count on the mode orb (iOS drawer orb badge). */
    botsWaiting: Int = 0,
    onRow: (RailRow) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onNew: () -> Unit,
    onSettings: () -> Unit,
    onRetry: () -> Unit,
    onSearch: () -> Unit,
    onViewAll: () -> Unit,
    /** The drawer's Bots and ACI rows (they left the mode switcher, Eoj 12-05): closes the drawer and opens that mode. */
    onOpenMode: (ShellMode) -> Unit = onPickMode,
    onInbox: () -> Unit = {},
    inboxCount: Int = 0,
    newOptions: List<NewOption> = emptyList(),
    /**
     * Bots mode's rail (RAIL-SPEC-R75-77): the shell fills it from feature:bots (`botsDrawerRail`), since feature:bots
     * cannot be reached from here without a cycle the other way. Non-null in Bots mode replaces Recents.
     */
    botsRail: (LazyListScope.() -> Unit)? = null,
    /** The "+" on the BOTS label: create a bot. */
    onCreateBot: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    var status by remember { mutableStateOf(RecentsStatusFilter.All) }
    var date by remember { mutableStateOf(RecentsDateFilter.All) }
    val filtered = status != RecentsStatusFilter.All || date != RecentsDateFilter.All
    val now = System.currentTimeMillis()
    val recents = store.sessions
        .filter { it.belongs(mode) }
        .filter {
            when (status) {
                RecentsStatusFilter.All, RecentsStatusFilter.Active -> !it.archived
                RecentsStatusFilter.Completed, RecentsStatusFilter.Archived -> it.archived
            }
        }
        .filter { s -> date.days?.let { d -> now - s.timestampMillis <= d * 86_400_000L } ?: true }
    // The "On <computer>" group (Code only): one live-sessions fetch per reveal, keyed to the recents load.
    val context = LocalContext.current
    // Recents preview: the setting, plus what "Show N more" opened (Desktop recentsExtra, iOS recentsExtra). Edit rail changes the setting.
    var recentsCount by remember { androidx.compose.runtime.mutableIntStateOf(RailRecentsPrefs.count(context)) }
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
            DrawerHeader(mode = mode, onCreateBot = if (mode == ShellMode.Bots) onCreateBot else null, onInbox = onInbox, inboxCount = inboxCount, onSearch = onSearch, pullProgress = (pull / thresholdPx).coerceIn(0f, 1f), pullArmed = armed)
            val rail = if (mode == ShellMode.Bots && account != null) botsRail else null
            LazyColumn(state = listState, modifier = Modifier.fillMaxWidth().weight(1f).nestedScroll(pullConnection)) {
              if (rail != null) rail() else {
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
                    recents.isEmpty() -> item(key = "recents-empty") {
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
                            RecentRow(session, store, unread = store.isUnread(session)) { onOpenSession(session) }
                        }
                        // "Show N more" (N = min(10, left)), then "Show less", then "See all" (Eoj 12-05, Desktop R1, iOS). Each can be switched off in Edit rail.
                        val remaining = recents.size - visibleRecents.size
                        if (recentsMore && remaining > 0) item(key = "recents-more") {
                            DrawerActionRow("Show ${minOf(RailRecentsPrefs.MORE_STEP, remaining)} more", DesignR.drawable.ph_caret_down, "recentsShowMore") {
                                recentsExtra += RailRecentsPrefs.MORE_STEP
                            }
                        } else if (recentsMore && recentsExtra > 0) item(key = "recents-less") {
                            DrawerActionRow("Show less", DesignR.drawable.ph_caret_up, "recentsShowLess") { recentsExtra = 0 }
                        }
                        if (recentsSeeAll) item(key = "recents-see-all") {
                            DrawerActionRow("See all", DesignR.drawable.ph_list_bullets, "recentsSeeAll", trailing = recents.size.toString(), onClick = onViewAll)
                        }
                    }
                }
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
                // The end of the drawer's sections: Add to rail (opens Edit rail), then the Bots and ACI rows
                // (they left the mode switcher, Eoj 12-05). Taps only.
                item(key = "rail-add") { DrawerActionRow("Add to rail", DesignR.drawable.ph_plus, "railAdd") { editRail = true } }
                if (mode != ShellMode.Bots) item(key = "rail-bots") {
                    DrawerActionRow("Bots", DesignR.drawable.ph_cpu, "railBots") { onOpenMode(ShellMode.Bots) }
                }
                if (mode != ShellMode.Aci) item(key = "rail-aci") {
                    DrawerActionRow("ACI", DesignR.drawable.ph_squares_four, "railAci") { onOpenMode(ShellMode.Aci) }
                }
              }
                // Room for the floating footer.
                item(key = "foot-space") { Spacer(Modifier.height(92.dp)) }
            }
        }
        DrawerFooter(
            mode = mode,
            account = account,
            onSettings = onSettings,
            onNew = onNew,
            newOptions = newOptions,
            modifier = Modifier.align(Alignment.BottomCenter),
        )
    }
    if (editRail) EditRailSheet(
        count = recentsCount,
        more = recentsMore,
        seeAll = recentsSeeAll,
        onCount = { recentsCount = it; RailRecentsPrefs.setCount(context, it) },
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

/** `phone-drawer-top-modes`: the mode dial, the wordmark, Inbox and Search (iOS header). */
@Composable
private fun DrawerHeader(mode: ShellMode, onCreateBot: (() -> Unit)? = null, onInbox: () -> Unit, inboxCount: Int, onSearch: () -> Unit, pullProgress: Float = 0f, pullArmed: Boolean = false) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 14.dp, top = 6.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // ShellWordmark: A://TERNIT on Home; Bots and ACI show their word alone (Eoj 2026-11-24).
        Box(
            modifier = Modifier.padding(start = 8.dp).weight(1f).heightIn(min = 44.dp).testTag("shellWordmark${mode.raw}"),
            contentAlignment = Alignment.CenterStart,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                when {
                    mode == ShellMode.Code -> GizziCodeWordmark(height = 15.dp)
                    mode.wordmarkSuffix.isNotEmpty() -> PixelWordmark(height = 16.dp, suffix = mode.wordmarkSuffix, wordOnly = true)
                    else -> PixelWordmark(height = 16.dp)
                }
                // Bots: "+" on the BOTS label creates a bot (RAIL-SPEC section 1).
                if (onCreateBot != null) Box(
                    Modifier.size(44.dp).clickable(role = Role.Button, onClickLabel = "Create bot", onClick = onCreateBot).testTag("drawerCreateBot"),
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_plus), contentDescription = "Create bot", tint = c.textSecondary, modifier = Modifier.size(18.dp)) }
            }
        }
        // A skipped Ready item pulses the badge once (iOS readyBadgePulse); reduced motion dims it instead.
        val reducedMotion = rememberReducedMotion()
        val pulse = remember { androidx.compose.animation.core.Animatable(0f) }
        val pulseTick = ReadySignals.badgePulse
        LaunchedEffect(pulseTick) {
            if (pulseTick > 0) {
                pulse.animateTo(1f, spring(dampingRatio = 0.6f, stiffness = 400f))
                kotlinx.coroutines.delay(350)
                pulse.animateTo(0f, spring(dampingRatio = 0.8f, stiffness = 300f))
            }
        }
        Box {
            RoundButton(com.allternit.core.design.R.drawable.ph_tray, if (inboxCount > 0) "Needs you, $inboxCount waiting" else "Needs you", "drawerInbox", onInbox)
            if (inboxCount > 0) {
                // The waiting count (iOS inbox badge on the drawer's Inbox button).
                Text(
                    if (inboxCount > 99) "99+" else "$inboxCount",
                    color = Color.White,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .graphicsLayer {
                            val s = if (reducedMotion) 1f else 1f + 0.18f * pulse.value
                            scaleX = s
                            scaleY = s
                            alpha = if (reducedMotion) 1f - 0.6f * pulse.value else 1f
                        }
                        .clip(CircleShape)
                        .background(AllternitStatic.AccentChat)
                        .padding(horizontal = 5.dp, vertical = 1.dp)
                        .testTag("drawerInboxCount"),
                )
            }
        }
        if (pullArmed) {
            // Past the threshold: the blue Search pill; releasing the pull opens search, a tap does too.
            Row(
                modifier = Modifier
                    .height(40.dp)
                    .clip(CircleShape)
                    .background(Color(0xFF2563EB))
                    .testTag("drawerSearch")
                    .clickable(role = Role.Button, onClickLabel = "Search chats, projects and bots", onClick = onSearch)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_magnifying_glass), contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                Text("Search", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            }
        } else {
            Box(Modifier.graphicsLayer { scaleX = 1f + 0.25f * pullProgress; scaleY = 1f + 0.25f * pullProgress }) {
                RoundButton(DesignR.drawable.ph_magnifying_glass, "Search chats, projects and bots", "drawerSearch", onSearch)
            }
        }
    }
}

/** How far the rail list is pulled down before the search button becomes the Search pill (iOS pullThreshold 60). */
private val PullSearchThreshold = 60.dp

/** 40dp glass circle (`phone-round-btn`): Inbox and Search. */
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
internal fun RecentRow(session: AgentSession, store: ShellSessionsStore, unread: Boolean = false, onClick: () -> Unit) {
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
 * `phone-rail-foot` (iOS footer): the account avatar in its ring (Settings) bottom-left and the
 * mode's dark floating New pill bottom-right.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DrawerFooter(
    mode: ShellMode,
    account: Account?,
    onSettings: () -> Unit,
    onNew: () -> Unit,
    newOptions: List<NewOption>,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var newMenu by remember { mutableStateOf(false) }
    // The New pill is a glass pill (press scale .94) that keeps its press-and-hold menu.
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
        horizontalArrangement = Arrangement.spacedBy(10.dp),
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
        androidx.compose.runtime.LaunchedEffect(account) {
            if (account == null) { com.allternit.feature.phones.PhonesUnread.clear(); return@LaunchedEffect }
            while (true) { com.allternit.feature.phones.PhonesUnread.refresh(); kotlinx.coroutines.delay(60_000) }
        }
        val meetingsContext = androidx.compose.ui.platform.LocalContext.current
        androidx.compose.runtime.LaunchedEffect(account) { com.allternit.feature.meetings.MeetingsStore.refreshFlag(meetingsContext, signedIn = account != null) }
        // iOS keeps the agenda watched app-wide: banners post with the Meetings screen closed.
        androidx.compose.runtime.LaunchedEffect(account) { com.allternit.feature.meetings.MeetingsStore.watch(meetingsContext, signedIn = account != null) }
        Spacer(Modifier.weight(1f))
        Box {
        Row(
            modifier = Modifier
                .graphicsLayer { scaleX = pillScale; scaleY = pillScale }
                .shadow(6.dp, CircleShape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.12f))
                .clip(CircleShape)
                .background(c.textPrimary)
                .testTag("drawerNewPill")
                // Tap starts the mode's new item; press and hold opens more ways to start (iOS newPill Menu).
                .combinedClickable(
                    interactionSource = pillSource,
                    indication = null,
                    role = Role.Button,
                    onLongClickLabel = "More ways to start",
                    onLongClick = if (newOptions.isEmpty()) null else ({
                        Haptics.perform(view, Haptics.Kind.Tap)
                        newMenu = true
                    }),
                ) {
                    PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                    onNew()
                }
                .semantics { contentDescription = "${mode.newLabel}. Press and hold for more ways to start" }
                .height(44.dp)
                .padding(horizontal = 18.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_plus), contentDescription = null, tint = c.bgPrimary, modifier = Modifier.size(18.dp))
            Text(mode.newLabel, color = c.bgPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium)
        }
        DropdownMenu(
            expanded = newMenu,
            onDismissRequest = { newMenu = false },
            shape = RoundedCornerShape(16.dp),
            containerColor = c.bgPrimary,
        ) {
            newOptions.forEach { option ->
                MenuRow(option.icon, option.label, testTag = "drawerNew${option.id}") {
                    newMenu = false
                    option.action()
                }
            }
        }
        }
    }
}

/** A press-and-hold way to start from the New pill (iOS HistorySidebarView NewOption). */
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
