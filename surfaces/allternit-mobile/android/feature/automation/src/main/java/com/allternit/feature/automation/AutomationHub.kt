package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import com.allternit.core.design.BlockText
import com.allternit.core.design.DockSpec
import com.allternit.core.design.DockingBlockTitle
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.FilterPills
import com.allternit.core.design.GlassCircleButton
import com.allternit.core.design.GlassPill
import com.allternit.core.design.IntroKeys
import com.allternit.core.design.IntroSeenStore
import com.allternit.core.design.IntroSheet
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.SlidingSegmented
import com.allternit.core.design.TabPage
import com.allternit.core.design.wrapLines
import com.allternit.core.design.SectionLabel as PolishSectionLabel
import com.allternit.feature.artifacts.glassSurface
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryFilterMenu
import com.allternit.feature.artifacts.LibraryFilterRow
import com.allternit.feature.artifacts.LibraryFilterTitle
import com.allternit.feature.artifacts.LibraryNewPill
import com.allternit.feature.artifacts.LibraryTopSearch
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.bots.RoutineRule
import com.allternit.feature.bots.RoutineScheduleEditor
import com.allternit.feature.chat.ChatBackend
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.R as DesignR
import androidx.compose.runtime.CompositionLocalProvider
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.dockLeadAnchor

/** What the shell gives Automation (iOS AutomationTasksPhoneView's bindings): the relay, the menu button, sign-in. */
class AutomationHost(
    val signedIn: Boolean,
    val backend: ChatBackend,
    val menuButton: @Composable () -> Unit,
    val openSignIn: () -> Unit,
    /** First-visit intro state (`introAutomationSeenAt`). Null means no intro (the shell wires it in). */
    val introStore: IntroSeenStore? = null,
    /** Opens the chat (host session id) that holds a runtime card: the Tasks screen's "Open live card". */
    val openSession: (String) -> Unit = {},
    /** Opens a chat by session id (a watch row). */
    val openChat: (String) -> Unit = {},
    /** Opens Settings, MCP servers, Events (a rule row, or a watch row with no chat). */
    val openEvents: () -> Unit = {},
    /** Opens the Webhooks settings page (a webhook row). */
    val openWebhooks: () -> Unit = {},
)

private enum class Top(val label: String) { Scheduled("Scheduled"), Board("Board"), Templates("Templates") }

/** A starter for the New task sheet (Desktop's TASK_TEMPLATES, name, description and prompt word for word; custom-task left out as on web). */
private class TaskTemplate(val name: String, val line: String, val type: TaskType, val icon: Int, val instruction: String)
private val TEMPLATES = listOf(
    TaskTemplate("Review Recent Code", "Review recent commits and provide feedback", TaskType.Routine, DesignR.drawable.ph_code, "Review the recent code changes and provide constructive feedback:"),
    TaskTemplate("Update Documentation", "Generate or update docs from code changes", TaskType.Routine, DesignR.drawable.ph_file_text, "Review recent code changes and update the documentation accordingly:"),
    TaskTemplate("Check Dependencies", "Check for outdated or vulnerable dependencies", TaskType.Routine, DesignR.drawable.ph_shield, "Check the project dependencies and report on status:"),
    TaskTemplate("Summarize Activity", "Summarize recent project activity for stakeholders", TaskType.Routine, DesignR.drawable.ph_chart_bar, "Summarize the recent project activity for stakeholders:"),
    TaskTemplate("Monitor & Alert", "Monitor metrics/logs and alert on conditions", TaskType.Routine, DesignR.drawable.ph_gear, "Monitor the specified metrics and report any issues:"),
    TaskTemplate("Organize Files", "Auto-organize files based on rules", TaskType.Routine, DesignR.drawable.ph_file_text, "Organize files according to the specified rules:"),
    TaskTemplate("Content Curation", "Find and summarize relevant content", TaskType.Routine, DesignR.drawable.ph_magnifying_glass, "Search for and summarize relevant content on the topic:"),
    TaskTemplate("Prepare PR Summary", "Generate PR description from branch changes", TaskType.Routine, DesignR.drawable.ph_code, "Review the branch changes and prepare a comprehensive PR summary:"),
    TaskTemplate("Smart Project Backup", "Intelligent backup of important project files", TaskType.Routine, DesignR.drawable.ph_archive, "Create a backup of the project, prioritizing important files:"),
)
/** SPEC batch 2 section 4: the one pill row, by state. */
private enum class StatePill(val label: String) { All("All"), Scheduled("Scheduled"), Running("Running"), Paused("Paused") }
/** Icons follow iOS TaskTab.icon (calendar check, target, clock, repeat, cpu). */
private enum class TaskTab(val label: String, val type: TaskType?, val icon: Int) {
    All("All", null, DesignR.drawable.ph_calendar_check),
    Goals("Goals", TaskType.Goal, DesignR.drawable.ph_target),
    Routines("Routines", TaskType.Routine, DesignR.drawable.ph_clock),
    Loops("Loops", TaskType.Loop, DesignR.drawable.ph_repeat),
    Heartbeats("Agent Heartbeats", TaskType.Heartbeat, DesignR.drawable.ph_cpu),
    /** MCP Events 4.12 (web "Events" pill): event rules, watches and webhooks, no task type. */
    Events("Events", null, DesignR.drawable.ph_lightning),
}
/** FEEDBACK 48: View is one button that cycles List, Grid, Deck, Graph, Calendar (iOS AutomationTasksPhoneView). */
internal enum class RoutinesView(val label: String) { List("List"), Grid("Grid"), Deck("Deck"), Graph("Graph"), Calendar("Calendar") }
private enum class TaskSort(val label: String) { Date("Date"), Name("Name"), Type("Type") }

/** FEEDBACK 48: the dot-word title reads AUTOMATION TASKS again. */
private const val PAGE_TITLE = "Automation Tasks"
private const val HEADER_HEIGHT = 52

/** The drawer's Automation Tasks row (iOS AutomationTasksPhoneView; the Scheduled / Board pair is iOS's Tasks bar). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AutomationRoot(host: AutomationHost) {
    val c = AllternitTheme.colors
    val store = remember(host.backend) { AutomationStore(AutomationApi(host.backend)) }
    val scope = rememberCoroutineScope()
    var top by remember { mutableStateOf(Top.Scheduled) }
    var tab by remember { mutableStateOf(TaskTab.All) }
    var view by remember { mutableStateOf(RoutinesView.List) }
    var sort by remember { mutableStateOf(TaskSort.Date) }
    var query by remember { mutableStateOf("") }
    var searchOpen by remember { mutableStateOf(false) }
    var pill by remember { mutableStateOf(StatePill.All) }
    var filterOpen by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<AutoTask?>(null) }
    var creating by remember { mutableStateOf(false) }
    var template by remember { mutableStateOf<TaskTemplate?>(null) }
    var slotCron by remember { mutableStateOf<String?>(null) }
    var local by remember { mutableStateOf(false) }
    var hbAgent by remember { mutableStateOf<String?>(null) }
    var refreshing by remember { mutableStateOf(false) }
    var eventsOverview by remember { mutableStateOf<com.allternit.feature.artifacts.EventsOverview?>(null) }
    var showIntro by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()

    val deleteRevision by com.allternit.core.api.DeletionReceipts.revision.collectAsState()
    LaunchedEffect(store, host.signedIn, deleteRevision) { if (host.signedIn) { store.load(); eventsOverview = loadEventsOverview() } }
    LaunchedEffect(host.introStore, host.signedIn) {
        val intro = host.introStore ?: return@LaunchedEffect
        if (!host.signedIn) return@LaunchedEffect
        intro.refresh()
        showIntro = !intro.isSeen(IntroKeys.AUTOMATION)
    }

    if (local) {
        AutomationLocalScreen(host, onBack = { local = false })
        return
    }

    val density = LocalDensity.current
    val statusTop = with(density) { WindowInsets.statusBars.getTop(density).toDp() }
    val titleTop = statusTop + HEADER_HEIGHT.dp + 4.dp
    val titleLines = remember { wrapLines(PAGE_TITLE).size }
    val titleHeight = (titleLines * DockSpec.BH + (titleLines - 1) * 0.36f * DockSpec.BH).dp
    val newTask = { slotCron = null; template = null; creating = true }
    val listMode = view != RoutinesView.Calendar || tab == TaskTab.Goals

    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("automationHub")) {
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = { scope.launch { refreshing = true; store.load(); eventsOverview = loadEventsOverview(); refreshing = false } },
            modifier = Modifier.fillMaxSize(),
        ) {
            LazyColumn(
                Modifier.fillMaxSize().testTag("automationList"), state = listState,
                contentPadding = PaddingValues(top = titleTop, bottom = 96.dp),
            ) {
                item("page") {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Spacer(Modifier.fillMaxWidth().height(titleHeight).semantics { heading(); contentDescription = PAGE_TITLE })
                        if (host.signedIn && top == Top.Scheduled) {
                            AutomationHybridHero(
                                onCreate = { text -> slotCron = null; template = TaskTemplate("", "", TaskType.Routine, DesignR.drawable.ph_clock, text); creating = true },
                                onTemplate = { h -> slotCron = null; template = TEMPLATES.firstOrNull { it.name == h.name }; creating = true },
                            )
                            PillRow(StatePill.entries, pill, { it.label }, { "automationPill" + it.name }, Modifier.testTag("automationTabs")) { pill = it }
                            if (store.noComputer) NoComputerLine(store.tasks.size, onConnect = { scope.launch { store.load() } })
                        }
                    }
                }
                // Event rules, watches and webhooks (C10 + C14): under All and Events; the state pills read Paused only.
                val eventRows = if (tab != TaskTab.All && tab != TaskTab.Events) emptyList() else com.allternit.feature.artifacts.filterEventTasks(
                    com.allternit.feature.artifacts.eventTasksFromOverview(eventsOverview) { store.botName(it) }, query,
                ).filter { pill == StatePill.All || (pill == StatePill.Paused && it.paused) }
                val shown = run {
                    val base = store.tasks.filter { tab != TaskTab.Events && (tab.type == null || it.type == tab.type) }.filter { t ->
                        val running = store.live[t.id]?.running == true || t.key in store.runningKeys
                        when (pill) {
                            StatePill.All -> true
                            StatePill.Running -> running
                            StatePill.Paused -> !t.isActive
                            StatePill.Scheduled -> t.isActive && !running
                        }
                    }.filter { query.isBlank() || it.name.contains(query, true) || it.instruction.contains(query, true) }
                    when (sort) {
                        TaskSort.Name -> base.sortedBy { it.name.lowercase() }
                        TaskSort.Type -> base.sortedBy { it.type.ordinal }
                        TaskSort.Date -> base.sortedByDescending { parseTime(it.createdAt) }
                    }
                }
                when {
                    !host.signedIn -> item("signedOut") { EmptyState("Sign in to see your automations", "Routines, goals and loops run on your bots, so they belong to your account.", Modifier.padding(horizontal = 20.dp), "Sign in", host.openSignIn) }
                    top == Top.Templates -> items(TEMPLATES, key = { "tpl" + it.name }) { t ->
                        Box(Modifier.padding(horizontal = 14.dp, vertical = 5.dp)) { TemplateCard(t) { slotCron = null; template = t; creating = true } }
                    }
                    top == Top.Board -> item("board") { Box(Modifier.fillParentMaxHeight()) { TasksBoardScreen(host, onScheduled = { top = Top.Scheduled }) } }
                    else -> {
                        store.actionError?.let { err -> item("actionError") { Text(err, color = com.allternit.core.design.AllternitStatic.StatusError, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp).testTag("automationActionError")) } }
                        when {
                            store.loading && !store.loaded -> item("loading") { Box(Modifier.fillParentMaxHeight(0.5f)) { Loading() } }
                            store.noComputer -> item("noComputerEmpty") { NoTasksBox(null, null, null) }
                            store.error != null && store.tasks.isEmpty() -> item("error") { ErrorState("Couldn't load your automations", store.error.orEmpty(), { scope.launch { store.load() } }) }
                            tab == TaskTab.Events -> item("events") {
                                if (eventRows.isEmpty()) EmptyState(if (query.isBlank()) "No events or webhooks yet" else "No events match your search", "Add event rules and webhooks from the Catalog.", Modifier.padding(horizontal = 20.dp))
                                else AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) })
                            }
                            tab == TaskTab.Heartbeats && view == RoutinesView.List -> item("heartbeats") { Box(Modifier.fillParentMaxHeight()) { HeartbeatsTab(store, hbAgent) { hbAgent = it } } }
                            view == RoutinesView.Graph -> {
                                item("graph") {
                                    Box(Modifier.fillParentMaxHeight()) {
                                        AutomationGraph(store, if (tab == TaskTab.Goals) shown else shown.filter { it.type != TaskType.Goal }, all = tab == TaskTab.All, onOpen = { selected = it })
                                    }
                                }
                                if (eventRows.isNotEmpty()) item("eventsGraph") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                            }
                            view == RoutinesView.Calendar && tab != TaskTab.Goals -> {
                                item("calendar") { Box(Modifier.fillParentMaxHeight()) { AutomationCalendar(store, shown.filter { it.type != TaskType.Goal }, onOpen = { selected = it }, onNewAt = { cron -> slotCron = cron; creating = true }) } }
                                if (eventRows.isNotEmpty()) item("eventsCalendar") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                            }
                            shown.isEmpty() && eventRows.isEmpty() -> item("empty") { NoTasksBox(tab.type, query.ifBlank { null }, newTask) }
                            else -> {
                                if (shown.isEmpty()) Unit
                                else if (view == RoutinesView.Deck) item("deck") { TaskDeck(store, shown, onOpen = { selected = it }) }
                                else if (view == RoutinesView.Grid) items(shown.chunked(2), key = { row -> row.first().key }) { row ->
                                    Row(Modifier.padding(horizontal = 14.dp, vertical = 5.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                        row.forEach { t -> Box(Modifier.weight(1f)) { TaskCard(store, t, onOpen = { selected = t }) } }
                                        if (row.size == 1) Spacer(Modifier.weight(1f))
                                    }
                                } else items(shown, key = { it.key }) { t -> Box(Modifier.padding(horizontal = 14.dp, vertical = 5.dp)) { TaskCard(store, t, onOpen = { selected = t }) } }
                                if (eventRows.isNotEmpty()) item("events") { AutomationEventRows(eventRows, view, store::botName, onOpen = { openEventRow(host, it) }) }
                                item("local") { Box(Modifier.padding(horizontal = 6.dp)) { LocalLink { local = true } } }
                                if (store.heartbeatsAway && (tab == TaskTab.Heartbeats || tab == TaskTab.All)) item("away") {
                                    Text("Agent heartbeats live on your computer. Connect it to see them here.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 22.dp, vertical = 8.dp))
                                }
                            }
                        }
                    }
                }
            }
        }

        // The title is drawn over the page, under the header buttons, and docks into the bar as the list scrolls.
        // A1: it lands 12 dp after the glass menu, which reports its edge with dockLeadAnchor in this scope.
        CompositionLocalProvider(LocalDockLeadState provides remember { DockLeadState() }) {
        DockingBlockTitle(
            PAGE_TITLE, listState, Modifier.fillMaxSize(),
            barCenter = statusTop + (HEADER_HEIGHT / 2).dp, top = titleTop,
        )

        // SPEC batch 2: the standard bar. Search opens the field at the top, in place of the bar (Cancel closes).
        Box(Modifier.statusBarsPadding()) {
            if (searchOpen) LibraryTopSearch(true, query, "Search tasks", "automationSearch", onCancel = { searchOpen = false; query = "" }) { query = it }
            else LibraryHeader(
                title = "", onBack = null, leading = { Box(Modifier.glassSurface(CircleShape), contentAlignment = Alignment.Center) { host.menuButton() } }, glass = true,
                trailing = {
                    if (host.signedIn) {
                        LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search tasks", "automationSearchButton") { searchOpen = true }
                        LibraryFilterMenu(
                            open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter tasks", testTag = "automationFilter",
                            dot = tab != TaskTab.All || sort != TaskSort.Date || top != Top.Scheduled,
                        ) {
                            LibraryFilterTitle("Type")
                            TaskTab.entries.forEach { t ->
                                LibraryFilterRow(t.label + (t.type?.let { ty -> " · " + store.of(ty).size } ?: ""), t.icon, top == Top.Scheduled && tab == t, "automationTab" + t.name) { tab = t; top = Top.Scheduled }
                            }
                            LibraryFilterTitle("Sort")
                            TaskSort.entries.forEach { o -> LibraryFilterRow(o.label, DesignR.drawable.ph_arrows_down_up, sort == o, "automationSort" + o.name) { sort = o } }
                            LibraryFilterTitle("Show")
                            LibraryFilterRow("Board", DesignR.drawable.ph_columns, top == Top.Board, "automationTopBoard") { top = if (top == Top.Board) Top.Scheduled else Top.Board }
                            LibraryFilterRow("Templates", DesignR.drawable.ph_file_text, top == Top.Templates, "automationTopTemplates") { top = if (top == Top.Templates) Top.Scheduled else Top.Templates }
                        }
                        AutoViewButton(view) { view = it }
                    }
                },
            )
        }
        }

        if (host.signedIn) {
            LibraryNewPill("New task", "automationNew", onClick = newTask)
        }
    }

    if (showIntro) {
        IntroSheet(
            title = "Work that runs without you.",
            line = "Set a goal, a routine on a schedule, or a loop. It runs on your computer and reports back.",
            eyebrow = { BlockText("AUTOMATION TASKS", height = 8.dp, color = PolishGlass.Coral) },
            hero = { AutomationIntroHero() },
            onContinue = {
                showIntro = false
                scope.launch { host.introStore?.markSeen(IntroKeys.AUTOMATION) }
            },
        )
    }

    selected?.let { t ->
        val current = store.tasks.firstOrNull { it.key == t.key } ?: t
        AutomationTaskDetailSheet(store, current, onClose = { selected = null })
    }
    if (creating) AutomationWizardSheet(store, kind = template?.type, slotCron = slotCron, onClose = { creating = false; template = null }, presetName = template?.name.orEmpty(), presetInstruction = template?.instruction.orEmpty())
}

/** The empty box under "Your tasks": a clock, the title and one grey line (no computer, filtered, or nothing yet). */
@Composable
private fun NoTasksBox(type: TaskType?, query: String?, onNew: (() -> Unit)?) {
    val c = AllternitTheme.colors
    if (query != null) {
        EmptyBox(
            "No matches", "Nothing matches that search.", Modifier.padding(horizontal = 14.dp).testTag("automationEmpty"),
            onClick = null,
            art = com.allternit.core.design.EmptyArtKind.Search,
        )
    } else {
        EmptyBox(
            if (type == null || type == TaskType.Heartbeat) "No automation tasks yet" else "No ${type.plural.lowercase()} yet",
            if (type == null || type == TaskType.Heartbeat) "Tap New task to set up your first Goal, Routine or Loop." else "Tap New task to set up your first ${type.label}.",
            Modifier.padding(horizontal = 14.dp).testTag("automationEmpty"),
            onClick = onNew,
            art = com.allternit.core.design.EmptyArtKind.Bell,
        )
    }
}

@Composable
private fun TemplateCard(t: TaskTemplate, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).clip(shape).border(1.dp, c.borderSubtle, shape).testTag("automationTemplate_" + t.name)
            .clickable(role = Role.Button, onClickLabel = "Use template " + t.name, onClick = onClick).padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            Icon(painterResource(t.icon), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(t.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text(t.line, color = c.textSecondary, fontSize = 12.sp)
        }
        Text(t.type.label, color = c.textTertiary, fontSize = 11.sp)
    }
}

@Composable
private fun LocalLink(onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).testTag("automationLocalLink").clickable(role = Role.Button, onClick = onClick).padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Column {
            Text("On this computer", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text("Routines and loops the computer runs itself", color = c.textSecondary, fontSize = 12.sp)
        }
        Text("›", color = c.textTertiary, fontSize = 22.sp)
    }
}

/** A run row (iOS RoutineRunRowView + AutomationTaskCard): type, schedule in words, next run or the live step, the strip, Run now / Stop and the switch. */
@Composable
internal fun TaskCard(store: AutomationStore, t: AutoTask, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val live = store.live[t.id]
    val running = t.key in store.runningKeys
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).testTag("automationTask_${t.id}")
            .clickable(role = Role.Button, onClick = onOpen).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    TypeTag(t.type)
                    t.badge?.let { Text(it, color = c.textSecondary, fontSize = 11.sp) }
                    if (t.madeByAgent) Text("Made by a bot", color = c.textTertiary, fontSize = 11.sp)
                }
                Text(displayName(t.name), color = if (t.isActive) c.textPrimary else c.textTertiary, fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            if (t.canRun) AutoSwitch(t.isActive, "${t.name} on or off", "automationToggle_${t.id}") { scope.launch { store.toggle(t) } }
        }
        if (t.type == TaskType.Goal) {
            LinearProgressIndicator(progress = { ((t.progress ?: 0.0) / 100.0).toFloat().coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth(), color = c.accentCode, trackColor = c.borderSubtle)
            Text(listOfNotNull("${(t.progress ?: 0.0).toInt()}%", t.priority, t.targetDate?.let { "by $it" }, store.botName(t.agentId)).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
        } else {
            Text(CronWords.of(t), color = c.textSecondary, fontSize = 13.sp)
            val line = when {
                live?.running == true -> "Running · " + (live.steps.lastOrNull() ?: "starting")
                else -> listOfNotNull(CronWords.nextLabel(t.nextRunAt)?.let { "Next $it" }, store.botName(t.agentId)?.let { "by $it" }).joinToString(" · ")
            }
            if (line.isNotEmpty()) Text(line, color = if (live?.running == true) stateColor("running") else c.textTertiary, fontSize = 12.sp)
            if (t.runs.isNotEmpty()) RunStrip(t.runs)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ActionPill(if (running) "Running…" else "Run now", "automationRun_${t.id}", enabled = !running && t.isActive) { scope.launch { store.runNow(t) } }
                if (live?.running == true && live.canStop) ActionPill("Stop", "automationStop_${t.id}", destructive = true) { scope.launch { store.stop(t) } }
            }
        }
    }
}

/** iOS AutomationScheduleLogic.displayName: a routine named from a slug reads as words. */
internal fun displayName(name: String): String = name.trim().let { n -> if (n.isNotEmpty() && !n.contains(' ') && (n.contains('-') || n.contains('_'))) n.replace('-', ' ').replace('_', ' ').replaceFirstChar { it.uppercase() } else n }

/** iOS AutomationTaskDetailSheet: what it does, when, who runs it, the run history, and the actions. */
@Composable
internal fun AutomationTaskDetailSheet(store: AutomationStore, t: AutoTask, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var confirmDelete by remember { mutableStateOf(false) }
    var editTime by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var runs by remember { mutableStateOf<List<RunRecord>>(emptyList()) }
    LaunchedEffect(t.key) { if (t.type == TaskType.Loop) runs = store.api.loopRuns(t.id).orNull().orEmpty() }
    LibrarySheet(title = displayName(t.name), testTag = "automationDetail", onDismiss = onClose, leading = LibrarySheetAction("Close", testTag = "automationDetailClose", onClick = onClose)) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            InfoRow("Type", t.type.label)
            InfoRow("State", t.status.replaceFirstChar { it.uppercase() }, stateColor(t.status))
            if (t.type != TaskType.Goal) {
                InfoRow("Schedule", CronWords.of(t))
                CronWords.nextLabel(t.nextRunAt)?.let { InfoRow("Next run", it) }
                if (parseTime(t.lastRunAt) > 0) InfoRow("Last run", relativeTime(parseTime(t.lastRunAt)))
            } else {
                InfoRow("Progress", "${(t.progress ?: 0.0).toInt()}%")
                t.priority?.let { InfoRow("Priority", it.replaceFirstChar { c -> c.uppercase() }) }
                t.targetDate?.let { InfoRow("Target date", it) }
            }
            store.botName(t.agentId)?.let { InfoRow("Run by", it) }
            store.goalName(t.goalId)?.let { InfoRow("Goal", it) }
            val body = t.instruction.ifBlank { t.description }
            if (body.isNotBlank()) { SectionLabel("Instructions"); Text(body, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp).testTag("automationDetailInstructions")) }
            if (t.runs.isNotEmpty()) {
                SectionLabel("Run history")
                Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    RunStrip(t.runs)
                    t.runs.take(8).forEach { r ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(r.status.replaceFirstChar { it.uppercase() }, color = stateColor(r.status), fontSize = 13.sp, modifier = Modifier.weight(1f))
                            Text(listOfNotNull(parseTime(r.startedAt).takeIf { it > 0 }?.let { relativeTime(it) }, r.durationMs?.let { "${(it / 1000).toInt()}s" }).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
                        }
                    }
                }
            }
            if (runs.isNotEmpty()) {
                SectionLabel("Runs")
                Column(Modifier.padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    runs.take(10).forEach { r ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(r.status.replaceFirstChar { it.uppercase() }, color = stateColor(r.status), fontSize = 13.sp, modifier = Modifier.weight(1f))
                            Text(r.error ?: r.output?.take(40).orEmpty(), color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(2f))
                        }
                    }
                }
            }
            store.actionError?.let { Text(it, color = com.allternit.core.design.AllternitStatic.StatusError, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
            Row(Modifier.padding(horizontal = 20.dp, vertical = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (t.canRun) ActionPill("Run now", "automationDetailRun", filled = true, enabled = t.isActive && t.key !in store.runningKeys) { scope.launch { store.runNow(t) } }
                if (t.canRun) ActionPill(if (t.isActive) "Pause" else "Resume", "automationDetailToggle") { scope.launch { store.toggle(t) } }
                if (t.canRun && t.isCron) ActionPill("Change time", "automationDetailTime") { editTime = true }
                if (t.type == TaskType.Goal) ActionPill(if (t.status == "completed") "Reopen" else "Mark done", "automationDetailGoalDone") { scope.launch { store.setGoal(t, if (t.status == "completed") "active" else "completed", if (t.status == "completed") null else 100.0) } }
            }
            Row(Modifier.padding(horizontal = 20.dp)) { ActionPill("Delete", "automationDetailDelete", destructive = true, deferDelete = false) { confirmDelete = true } }
        }
    }
    if (editTime) {
        RoutineScheduleEditor(
            title = "Change time", initial = RoutineRule.fromCron(t.scheduleExpression) ?: RoutineRule(RoutineRule.Repeat.Daily, 9 * 60, days = RoutineRule.ALL_DAYS),
            saving = saving, error = null, onCancel = { editTime = false },
            onSave = { rule -> scope.launch { saving = true; if (store.setCron(t, rule.cron)) editTime = false; saving = false } },
        )
    }
    if (confirmDelete) {
        LibrarySheet(title = "Delete this ${t.type.label.lowercase()}?", testTag = "automationDeleteConfirm", onDismiss = { confirmDelete = false }, leading = LibrarySheetAction("Cancel", testTag = "automationDeleteCancel") { confirmDelete = false }) {
            Text("Undo appears only when the runtime supports it. Older runtimes may delete permanently.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            Row(Modifier.padding(20.dp)) { ActionPill("Delete", "automationDeleteYes", filled = true, destructive = true) { scope.launch { if (store.delete(t)) { confirmDelete = false; onClose() } else confirmDelete = false } } }
        }
    }
}

/** FEEDBACK 48 (PLAN-1130 decision 3): one button; each tap cycles List, Grid, Deck, Graph, Calendar, and its icon shows the CURRENT layout. */
@Composable
private fun AutoViewButton(selected: RoutinesView, onPick: (RoutinesView) -> Unit) {
    val haptic = androidx.compose.ui.platform.LocalHapticFeedback.current
    val next = RoutinesView.entries[(selected.ordinal + 1) % RoutinesView.entries.size]
    val icon = when (selected) {
        RoutinesView.List -> DesignR.drawable.ph_list_bullets
        RoutinesView.Grid -> DesignR.drawable.ph_squares_four
        RoutinesView.Deck -> DesignR.drawable.ph_columns
        RoutinesView.Graph -> DesignR.drawable.ph_graph
        RoutinesView.Calendar -> DesignR.drawable.ph_calendar_blank
    }
    Box(
        Modifier.size(44.dp).testTag("automationViewCycle")
            .clickable(role = Role.Button) {
                haptic.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.TextHandleMove)
                onPick(next)
            }
            .semantics { contentDescription = "Layout: ${selected.label}. Show as ${next.label.lowercase()}" },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp)) }
}

/** The type's mark glyph (iOS TaskTab.icon). */
private fun typeIcon(type: TaskType): Int = when (type) {
    TaskType.Goal -> DesignR.drawable.ph_target
    TaskType.Routine -> DesignR.drawable.ph_clock
    TaskType.Loop -> DesignR.drawable.ph_repeat
    TaskType.Heartbeat -> DesignR.drawable.ph_cpu
}

/**
 * FEEDBACK 48 Deck (PLAN-1130 decisions 1 + 3): paged task cards, w = min(screen - 64, 320), h = round(w * 1.2).
 * Each card: a 28 dp mark, the name (16 sp semibold, 2 lines), a status pill, the schedule, next run, last result,
 * and Run now / Pause through the store's existing actions. A tap opens the task's detail sheet.
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun TaskDeck(store: AutomationStore, tasks: List<AutoTask>, onOpen: (AutoTask) -> Unit) {
    val screenW = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp
    val w = minOf(screenW - 64, 320)
    val h = kotlin.math.round(w * 1.2f).toInt()
    val pager = androidx.compose.foundation.pager.rememberPagerState { tasks.size }
    androidx.compose.foundation.pager.HorizontalPager(
        state = pager,
        pageSize = androidx.compose.foundation.pager.PageSize.Fixed(w.dp),
        pageSpacing = 12.dp,
        contentPadding = PaddingValues(horizontal = ((screenW - w) / 2).coerceAtLeast(16).dp),
        modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("automationDeck"),
        key = { tasks[it].key },
    ) { i -> DeckCard(store, tasks[i], Modifier.size(w.dp, h.dp)) { onOpen(tasks[i]) } }
}

@Composable
private fun DeckCard(store: AutomationStore, t: AutoTask, modifier: Modifier, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val live = store.live[t.id]
    val running = t.key in store.runningKeys || live?.running == true
    val mark = markColor(t.type)
    val shape = RoundedCornerShape(18.dp)
    val status = when {
        running -> "running"
        !t.isActive -> "paused"
        else -> t.status.ifBlank { "active" }
    }
    val statusText = when (status) { "running" -> "Running"; "paused" -> "Paused"; "active" -> if (t.type == TaskType.Goal) "Active" else "Scheduled"; else -> status.replaceFirstChar { it.uppercase() } }
    Column(
        modifier.clip(shape).background(c.bgPrimary).border(1.dp, c.borderSubtle, shape).testTag("automationDeckCard_${t.id}")
            .clickable(role = Role.Button, onClickLabel = "Open ${displayName(t.name)}", onClick = onOpen).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.size(28.dp).clip(RoundedCornerShape(8.dp)).background(mark.copy(alpha = 0.16f)), contentAlignment = Alignment.Center) {
                Icon(painterResource(typeIcon(t.type)), null, tint = mark, modifier = Modifier.size(16.dp))
            }
            Spacer(Modifier.weight(1f))
            Box(Modifier.clip(CircleShape).background(stateColor(status).copy(alpha = 0.14f)).padding(horizontal = 10.dp, vertical = 3.dp).testTag("automationDeckStatus_${t.id}")) {
                Text(statusText, color = stateColor(status), fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }
        Text(displayName(t.name), color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (t.type == TaskType.Goal) {
            LinearProgressIndicator(progress = { ((t.progress ?: 0.0) / 100.0).toFloat().coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth(), color = c.accentCode, trackColor = c.borderSubtle)
            Text(listOfNotNull("${(t.progress ?: 0.0).toInt()}%", t.targetDate?.let { "by $it" }).joinToString(" · "), color = c.textSecondary, fontSize = 13.sp)
        } else {
            Text(CronWords.of(t), color = c.textSecondary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val next = if (live?.running == true) "Running · " + (live.steps.lastOrNull() ?: "starting") else CronWords.nextLabel(t.nextRunAt)?.let { "Next $it" } ?: "No run scheduled"
            Text(next, color = if (live?.running == true) stateColor("running") else c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val last = t.runs.firstOrNull()
            Text(
                if (last == null) "No runs yet" else "Last run: " + last.status.replaceFirstChar { it.uppercase() } + (parseTime(last.startedAt).takeIf { it > 0 }?.let { " · " + relativeTime(it) } ?: ""),
                color = if (last == null) c.textTertiary else stateColor(last.status), fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (t.runs.isNotEmpty()) RunStrip(t.runs)
        }
        Spacer(Modifier.weight(1f))
        store.botName(t.agentId)?.let { Text("by $it", color = c.textTertiary, fontSize = 12.sp, maxLines = 1) }
        if (t.canRun) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ActionPill(if (t.key in store.runningKeys) "Running…" else "Run now", "automationDeckRun_${t.id}", filled = true, enabled = t.isActive && t.key !in store.runningKeys) { scope.launch { store.runNow(t) } }
            ActionPill(if (t.isActive) "Pause" else "Resume", "automationDeckToggle_${t.id}") { scope.launch { store.toggle(t) } }
        }
    }
}
