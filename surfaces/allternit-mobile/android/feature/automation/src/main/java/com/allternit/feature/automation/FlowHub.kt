package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.DeletionReceipts
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.BlockText
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.DockSpec
import com.allternit.core.design.DockingBlockTitle
import com.allternit.core.design.Haptics
import com.allternit.core.design.IntroKeys
import com.allternit.core.design.IntroSheet
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.wrapLines
import com.allternit.feature.artifacts.EventsOverview
import com.allternit.feature.artifacts.LibraryFilterMenu
import com.allternit.feature.artifacts.LibraryFilterRow
import com.allternit.feature.artifacts.LibraryFilterTitle
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryNewPill
import com.allternit.feature.artifacts.LibraryTopSearch
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.eventTasksFromOverview
import com.allternit.feature.artifacts.filterEventTasks
import com.allternit.feature.artifacts.glassSurface
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonPrimitive
import com.allternit.core.design.R as DesignR

private enum class HubTab(val label: String) { All("All"), Tasks("Tasks"), Workflows("Workflows"), Templates("Templates") }
private enum class HubStart(val label: String, val icon: Int) {
    Any("Any start", DesignR.drawable.ph_calendar_check), Time("On a time", DesignR.drawable.ph_clock),
    Event("On an event", DesignR.drawable.ph_lightning), Ask("When you ask", DesignR.drawable.ph_hand_tap)
}
private enum class HubState(val label: String, val icon: Int) {
    Any("Everything", DesignR.drawable.ph_list), On("On", DesignR.drawable.ph_check_circle), Off("Off", DesignR.drawable.ph_pause_circle),
    NeedsYou("Needs you", DesignR.drawable.ph_hand)
}
/** Pages the filter menu opens in place of the list. */
private enum class HubPage { List, Board, Heartbeats }

private const val PAGE_TITLE = "Automation Tasks"
private const val HEADER_HEIGHT = 52

/** What the editor opens on: a new task, or one that is there. */
internal data class EditTarget(val def: FlowDef, val routine: AutoTask? = null, val notes: List<String> = emptyList(), val notice: String? = null)

/** The Automation Tasks page: say it, then everything that runs without you as a list, a calendar or a graph. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AutomationRoot(host: AutomationHost) {
    val c = AllternitTheme.colors
    val store = remember(host.backend) { AutomationStore(AutomationApi(host.backend)) }
    val flows = store.flows
    val scope = rememberCoroutineScope()
    var tab by rememberSaveable { mutableStateOf(HubTab.All) }
    var view by rememberSaveable { mutableStateOf(RoutinesView.List) }
    var start by rememberSaveable { mutableStateOf(HubStart.Any) }
    var state by rememberSaveable { mutableStateOf(HubState.Any) }
    var page by rememberSaveable { mutableStateOf(HubPage.List) }
    var query by remember { mutableStateOf("") }
    var searchOpen by remember { mutableStateOf(false) }
    var filterOpen by remember { mutableStateOf(false) }
    var newOpen by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<AutoTask?>(null) }
    var editing by remember { mutableStateOf<EditTarget?>(null) }
    var wizard by remember { mutableStateOf(false) }
    var preset by remember { mutableStateOf<TaskTemplate?>(null) }
    var slotCron by remember { mutableStateOf<String?>(null) }
    var runOpen by remember { mutableStateOf<String?>(null) }
    var reviewing by remember { mutableStateOf<String?>(null) }
    var drafting by remember { mutableStateOf(false) }
    var local by remember { mutableStateOf(false) }
    var hbAgent by remember { mutableStateOf<String?>(null) }
    var refreshing by remember { mutableStateOf(false) }
    var events by remember { mutableStateOf<EventsOverview?>(null) }
    var showIntro by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()

    val deleteRevision by DeletionReceipts.revision.collectAsState()
    LaunchedEffect(store, host.signedIn, deleteRevision) { if (host.signedIn) { store.load(); events = loadEventsOverview() } }
    LaunchedEffect(store, host.signedIn) { if (host.signedIn) flows.follow { store.load() } }
    LaunchedEffect(host.introStore, host.signedIn) {
        val intro = host.introStore ?: return@LaunchedEffect
        if (!host.signedIn) return@LaunchedEffect
        intro.refresh()
        showIntro = !intro.isSeen(IntroKeys.AUTOMATION)
    }

    val botId = store.bots.firstOrNull()?.id.orEmpty()
    fun fresh(words: String, name: String = "", cron: String? = null, notice: String? = null) =
        EditTarget(FlowEdit.fresh(name, words, botId, cron ?: CronWords.DEFAULT_CRON, tz()), notice = notice)
    fun newTask(words: String = "", name: String = "", cron: String? = null) {
        if (flows.canEdit) editing = fresh(words, name, cron)
        else { slotCron = cron; preset = TaskTemplate(name, "", TaskType.Routine, DesignR.drawable.ph_clock, words); wizard = true }
    }
    fun newWorkflow() {
        val one = FlowEdit.fresh("", "", botId, CronWords.DEFAULT_CRON, tz())
        editing = EditTarget(one.withSteps(FlowEdit.add(one.steps, "do", "bot").first))
    }
    /** Words to steps on the computer; with no brain or no computer the form opens with the words in it. */
    fun create(words: String) {
        if (flows.place != FlowPlace.Computer) { newTask(words); return }
        drafting = true
        scope.launch {
            when (val r = flows.client.draft(words, null)) {
                is FlowResult.Ok -> editing = EditTarget(r.value.first, notes = r.value.second)
                is FlowResult.Fail -> editing = fresh(words, notice = if (r.code == "no_brain") "Connect a brain and Gizzi can set this up from your words. You can also fill it in here." else r.message)
            }
            drafting = false
        }
    }
    fun open(t: AutoTask) {
        when {
            t.type == TaskType.Flow -> scope.launch {
                val d = flows.defs[t.id] ?: flows.client.flow(t.id, flows.api).let { r -> if (r is FlowResult.Fail) flows.notice = r.message; r.orNull() }
                if (d != null) editing = EditTarget(d)
            }
            // A one-step task on a time opens in the same editor. Anything the routine routes can't change here keeps its own sheet.
            t.type == TaskType.Routine && t.isCron && t.config != null && !t.agentId.isNullOrEmpty() && flows.place == FlowPlace.Computer ->
                editing = EditTarget(FlowEdit.fresh(t.name, t.instruction, t.agentId, t.scheduleExpression, t.zone ?: tz()).with("enabled" to JsonPrimitive(t.isActive)), routine = t)
            else -> selected = t
        }
    }

    if (local) { AutomationLocalScreen(host, onBack = { local = false }); return }
    val review: @Composable () -> Unit = {
        reviewing?.let { id -> AutomationReviewSheet(host.backend, id, onAnswered = { scope.launch { runOpen?.let { flows.loadRun(it) }; store.load() } }, onClose = { reviewing = null }) }
    }
    runOpen?.let { id -> FlowRunScreen(store, id, onReview = { reviewing = it }, onBack = { runOpen = null }); review(); return }
    // One step opens as a sheet over the list; adding a step turns the same edit into the workflow screen.
    val editor = editing?.let { target -> remember(target) { EditorState(target, store) } }
    val openRun: (String) -> Unit = { editing = null; runOpen = it }
    if (editor != null && !editor.oneStep) { WorkflowScreen(store, editor, onRun = openRun, onClose = { editing = null }); return }

    val density = LocalDensity.current
    val statusTop = with(density) { WindowInsets.statusBars.getTop(density).toDp() }
    val titleTop = statusTop + HEADER_HEIGHT.dp + 4.dp
    val titleLines = remember { wrapLines(PAGE_TITLE).size }
    val titleHeight = (titleLines * DockSpec.BH + (titleLines - 1) * 0.36f * DockSpec.BH).dp

    val shown = store.tasks.filter { t ->
        (tab == HubTab.All || (tab == HubTab.Workflows) == t.isWorkflow && t.type != TaskType.Goal) &&
            when (state) { HubState.Any -> true; HubState.On -> t.isActive; HubState.Off -> !t.isActive; HubState.NeedsYou -> t.state == "needs_you" } &&
            when (start) {
                HubStart.Any -> true
                HubStart.Time -> t.type != TaskType.Goal && t.scheduleType != "manual"
                HubStart.Event -> t.item?.start.str("kind") == "event"
                HubStart.Ask -> t.type != TaskType.Goal && t.scheduleType == "manual" && t.item?.start.str("kind") != "event"
            } &&
            (query.isBlank() || t.name.contains(query, true) || t.instruction.contains(query, true) || t.startsWords.contains(query, true))
    }.sortedWith(compareBy<AutoTask> { if (it.state == "needs_you") 0 else 1 }.thenBy { parseTime(it.nextRunAt).takeIf { ms -> ms > 0 } ?: Long.MAX_VALUE }.thenBy { it.name.lowercase() })
    // Event rules, watches and webhooks keep their own settings pages; here they sit under what starts on an event.
    val eventRows = if (tab == HubTab.Workflows || start == HubStart.Time || start == HubStart.Ask) emptyList()
    else filterEventTasks(eventTasksFromOverview(events) { store.botName(it) }, query).filter { state == HubState.Any || (state == HubState.Off) == it.paused && state != HubState.NeedsYou }

    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("automationHub")) {
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = { scope.launch { refreshing = true; store.load(); events = loadEventsOverview(); refreshing = false } },
            modifier = Modifier.fillMaxSize(),
        ) {
            LazyColumn(Modifier.fillMaxSize().testTag("automationList"), state = listState, contentPadding = PaddingValues(top = titleTop, bottom = 120.dp)) {
                item("page") {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Spacer(Modifier.fillMaxWidth().height(titleHeight).semantics { heading(); contentDescription = PAGE_TITLE })
                        if (host.signedIn && page == HubPage.List) {
                            AutomationHybridHero(busy = drafting, onCreate = ::create)
                            PillRow(HubTab.entries, tab, { it.label }, { "automationPill" + it.name }, Modifier.testTag("automationTabs")) { tab = it }
                            when (flows.place) {
                                FlowPlace.Account -> NoticeLine(NO_COMPUTER_NOTE, error = false, action = "Look again") { scope.launch { store.load() } }
                                FlowPlace.OldComputer -> NoticeLine(if (store.noComputer) "No computer connected. Connect one to set things up." else "$UPDATE_COMPUTER to make workflows.", error = false)
                                else -> Unit
                            }
                            (flows.notice ?: store.actionError ?: flows.failure.takeIf { store.tasks.isNotEmpty() })?.let { NoticeLine(it, action = "OK") { flows.notice = null; store.actionError = null } }
                        }
                    }
                }
                when {
                    !host.signedIn || flows.place == FlowPlace.SignedOut -> item("signedOut") { EmptyState("Sign in to see your tasks", "They run on your bots, so they belong to your account.", Modifier.padding(horizontal = 20.dp), "Sign in", host.openSignIn) }
                    page == HubPage.Board -> item("board") { Box(Modifier.fillParentMaxHeight()) { TasksBoardScreen(host, onScheduled = { page = HubPage.List }) } }
                    page == HubPage.Heartbeats -> item("heartbeats") { Box(Modifier.fillParentMaxHeight()) { HeartbeatsTab(store, hbAgent) { hbAgent = it } } }
                    tab == HubTab.Templates -> items(TEMPLATES, key = { "tpl" + it.name }) { t -> Box(Modifier.padding(horizontal = 14.dp, vertical = 5.dp)) { TemplateCard(t) { newTask(t.instruction, t.name) } } }
                    store.loading && !store.loaded -> item("loading") { Box(Modifier.fillParentMaxHeight(0.5f)) { Loading() } }
                    store.tasks.isEmpty() && (flows.failure ?: store.error) != null && flows.place != FlowPlace.Account -> item("error") { ErrorState("Couldn't load your tasks", (flows.failure ?: store.error).orEmpty(), { scope.launch { store.load() } }) }
                    view == RoutinesView.Calendar -> {
                        item("calendar") { Box(Modifier.fillParentMaxHeight()) { AutomationCalendar(store, shown, onOpen = ::open, onNewAt = { newTask(cron = it) }) } }
                        if (eventRows.isNotEmpty()) item("eventsCalendar") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                    }
                    shown.isEmpty() && eventRows.isEmpty() -> item("empty") { NoTasksBox(null, query.ifBlank { null }) { newOpen = true } }
                    view == RoutinesView.Graph -> {
                        item("graph") { Box(Modifier.fillParentMaxHeight()) { AutomationGraph(store, shown.filter { it.type != TaskType.Goal }, all = tab == HubTab.All, onOpen = ::open) } }
                        if (eventRows.isNotEmpty()) item("eventsGraph") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                    }
                    else -> {
                        items(shown, key = { it.key }) { t ->
                            Column(Modifier.padding(horizontal = 16.dp)) {
                                val run = t.item?.lastRun?.id.takeIf { t.type == TaskType.Flow }
                                TaskRow(t, onOpen = { open(t) }, onOpenRun = run?.let { id -> { runOpen = id } }, onToggle = { scope.launch { store.toggle(t) } })
                                HorizontalDivider(color = c.borderSubtle)
                            }
                        }
                        if (eventRows.isNotEmpty()) item("events") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                    }
                }
            }
        }

        CompositionLocalProvider(LocalDockLeadState provides remember { DockLeadState() }) {
            DockingBlockTitle(PAGE_TITLE, listState, Modifier.fillMaxSize(), barCenter = statusTop + (HEADER_HEIGHT / 2).dp, top = titleTop)
            Box(Modifier.statusBarsPadding()) {
                if (searchOpen) LibraryTopSearch(true, query, "Search tasks", "automationSearch", onCancel = { searchOpen = false; query = "" }) { query = it }
                else LibraryHeader(
                    title = "", onBack = null, leading = { Box(Modifier.glassSurface(CircleShape), contentAlignment = Alignment.Center) { host.menuButton() } }, glass = true,
                    trailing = {
                        if (host.signedIn) {
                            LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search tasks", "automationSearchButton") { searchOpen = true }
                            LibraryFilterMenu(
                                open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter tasks", testTag = "automationFilter",
                                dot = start != HubStart.Any || state != HubState.Any || page != HubPage.List,
                            ) {
                                LibraryFilterTitle("Starts")
                                HubStart.entries.forEach { s -> LibraryFilterRow(s.label, s.icon, start == s, "automationStart" + s.name) { start = s; page = HubPage.List } }
                                LibraryFilterTitle("Show")
                                HubState.entries.forEach { s -> LibraryFilterRow(s.label, s.icon, state == s, "automationShow" + s.name) { state = s; page = HubPage.List } }
                                LibraryFilterTitle("More")
                                LibraryFilterRow("Board", DesignR.drawable.ph_columns, page == HubPage.Board, "automationTopBoard") { page = if (page == HubPage.Board) HubPage.List else HubPage.Board }
                                LibraryFilterRow("Agent heartbeats", DesignR.drawable.ph_heartbeat, page == HubPage.Heartbeats, "automationHeartbeats") { page = if (page == HubPage.Heartbeats) HubPage.List else HubPage.Heartbeats }
                                LibraryFilterRow("On this computer", DesignR.drawable.ph_desktop, false, "automationLocalLink") { filterOpen = false; local = true }
                            }
                            ViewCycleButton(view) { view = it; page = HubPage.List }
                        }
                    },
                )
            }
        }

        if (host.signedIn) {
            LibraryNewPill("New", "automationNew") { if (flows.canEdit) newOpen = true else wizard = true }
            // The menu opens from the New button.
            Box(Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(end = 16.dp, bottom = 84.dp)) {
                DropdownMenu(expanded = newOpen, onDismissRequest = { newOpen = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
                    NewRow("Task", "One step", DesignR.drawable.ph_check) { newOpen = false; newTask() }
                    if (flows.canEdit) NewRow("Workflow", "Many steps, with checks and your yes", DesignR.drawable.ph_path) { newOpen = false; newWorkflow() }
                    if (flows.place == FlowPlace.Computer) NewRow("Goal, loop or heartbeat", "The other kinds", DesignR.drawable.ph_target) { newOpen = false; slotCron = null; preset = null; wizard = true }
                }
            }
        }
    }

    if (showIntro) IntroSheet(
        title = "Work that runs without you.",
        line = "On a time, when something happens, or when you ask. You say yes before anything is sent.",
        eyebrow = { BlockText("AUTOMATION TASKS", height = 8.dp, color = PolishGlass.Coral) },
        hero = { AutomationIntroHero() },
        onContinue = { showIntro = false; scope.launch { host.introStore?.markSeen(IntroKeys.AUTOMATION) } },
    )
    if (editor != null) TaskSheet(store, editor, onRun = openRun, onClose = { editing = null })
    selected?.let { t -> AutomationTaskDetailSheet(store, store.tasks.firstOrNull { it.key == t.key } ?: t, onClose = { selected = null }) }
    if (wizard) AutomationWizardSheet(store, kind = preset?.type, slotCron = slotCron, onClose = { wizard = false; preset = null; slotCron = null }, presetName = preset?.name.orEmpty(), presetInstruction = preset?.instruction.orEmpty())
    review()
}

@Composable
private fun NewRow(title: String, line: String, icon: Int, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    DropdownMenuItem(
        text = {
            Column(Modifier.padding(vertical = 6.dp)) {
                Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(line, color = c.textSecondary, fontSize = 12.sp)
            }
        },
        leadingIcon = { Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp)) },
        onClick = onClick, modifier = Modifier.testTag("automationNew_$title"),
    )
}

/** One button; each tap goes to the next view, and its icon is the view you are in. */
@Composable
private fun ViewCycleButton(selected: RoutinesView, onPick: (RoutinesView) -> Unit) {
    val view = LocalView.current
    val next = RoutinesView.entries[(selected.ordinal + 1) % RoutinesView.entries.size]
    Box(
        Modifier.size(44.dp).testTag("automationViewCycle").clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onPick(next) }
            .semantics { contentDescription = "View: ${selected.label}. Show ${next.label.lowercase()}" },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(selected.icon), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp)) }
}
