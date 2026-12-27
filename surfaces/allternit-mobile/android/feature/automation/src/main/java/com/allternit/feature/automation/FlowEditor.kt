package com.allternit.feature.automation

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.allternit.core.design.R as DesignR

@Composable
private fun rememberChoices(store: AutomationStore): FlowChoices {
    val context = LocalContext.current
    return produceState(FlowChoices(), store) { value = FlowChoices.load(context, store.api.backend) }.value
}

/** The edit sheet of a one-step task: when it starts, what it does, its brain, its runs. */
@Composable
internal fun TaskSheet(store: AutomationStore, state: EditorState, onRun: (String) -> Unit, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val choices = rememberChoices(store)
    val step = state.def.steps.firstOrNull() ?: return
    val id = step.str("id").orEmpty()
    var leaving by remember { mutableStateOf(false) }
    var shown by remember { mutableIntStateOf(0) }
    val leave: () -> Unit = { if (state.changed) leaving = true else onClose() }
    // Swiping the sheet away and then staying opens it again.
    key(shown) { LibrarySheet(title = if (state.saved) "Task" else "New task", testTag = "automationTaskSheet", onDismiss = leave, trailing = LibrarySheetAction("Close", testTag = "automationTaskClose", onClick = leave)) {
        Column(
            Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).imePadding().padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            EditorNotices(state)
            LibraryField("Name", state.def.name, "What to call it", "automationTaskName") { state.set("name" to js(it.take(80))) }
            FieldLabel("Starts")
            StartEditor(state.def.start, choices) { state.set("start" to it) }
            val bots = store.bots.map { it.id to it.name }
            MenuField("Who does it", bots, step.str("botId")?.ifBlank { null }, "automationTaskBot", if (bots.isEmpty()) "Create a bot first" else "Pick a bot") { b -> state.step(id) { it.with("botId" to js(b)) } }
            LibraryField("What to do", step.str("instructions").orEmpty(), "Say what should happen", "automationTaskWords", singleLine = false, minHeight = 96) { v -> state.step(id) { it.with("instructions" to js(v.take(8000))) } }
            AddStep(state, id, null, wide = true) { }
            BrainPicker(state, choices, step.str("brain") ?: state.def.brain, "The bot's own") { v ->
                // A brain the step holds itself wins, so the change goes where the old one was.
                if (step.str("brain") != null) state.step(id) { if (v == null) it.without("brain") else it.with("brain" to v) } else state.set("brain" to (v ?: JsonNull))
            }
            EditorEnd(store, state, onRun, onClose)
        }
        EditorFoot(store, state, onRun, onClose)
    } }
    EditorSheets(state, choices, leaving, { leaving = false; shown++ }, onClose)
}

/** A workflow from top to bottom: what starts it, then every step in the order it runs. Tap a step to change it. */
@Composable
internal fun WorkflowScreen(store: AutomationStore, state: EditorState, onRun: (String) -> Unit, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val choices = rememberChoices(store)
    var open by remember { mutableStateOf<String?>(null) }
    var starting by remember { mutableStateOf(false) }
    var leaving by remember { mutableStateOf(false) }
    val leave: () -> Unit = { if (state.changed) leaving = true else onClose() }
    AutoScaffold(state.def.name.ifBlank { "New workflow" }, onBack = leave, backTag = "automationWorkflowBack") {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).imePadding().padding(horizontal = 16.dp, vertical = 8.dp)) {
            EditorNotices(state)
            LibraryField("Name", state.def.name, "What to call it", "automationWorkflowName") { state.set("name" to js(it.take(80))) }
            Box(Modifier.padding(top = 14.dp)) {
                StepCard(DesignR.drawable.ph_lightning, "Starts", startWords(state.def.start), null, state.problems.filter { it.stepId == null && it.field == "start" }, false, "automationWorkflowStart") { starting = true }
            }
            AddStep(state, null, null) { open = it }
            FlowEdit.ordered(state.def.steps).forEach { s ->
                val id = s.str("id").orEmpty()
                val kind = s.str("kind")
                val side = s.child("branch")?.let { b -> if (b.str("is") == "yes") "If yes" else "If no" }
                val together = s.words("after").size > 1
                StepCard(
                    stepIcon(kind), s.str("title")?.ifBlank { null } ?: stepLabel(kind), stepLine(s, store), listOfNotNull(side, if (together) "After ${s.words("after").size} steps" else null).joinToString(" · ").ifEmpty { null },
                    state.problemsOf(id), kind == "ask", "automationStep_$id",
                ) { open = id }
                if (kind == "if") Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    AddStep(state, id, "yes", label = "Add under yes") { open = it }
                    AddStep(state, id, "no", label = "Add under no") { open = it }
                } else AddStep(state, id, null) { open = it }
            }
            Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                BrainPicker(state, choices, state.def.brain, "Each bot's own") { v -> state.set("brain" to (v ?: JsonNull)) }
                EditorEnd(store, state, onRun, onClose)
            }
        }
        EditorFoot(store, state, onRun, onClose)
    }
    if (starting) LibrarySheet(title = "Starts", testTag = "automationStartSheet", onDismiss = { starting = false }, trailing = LibrarySheetAction("Done", bold = true, testTag = "automationStartDone") { starting = false }) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(20.dp)) { StartEditor(state.def.start, choices) { state.set("start" to it) } }
    }
    open?.let { id -> StepSheet(store, state, id, choices, onClose = { open = null }) }
    EditorSheets(state, choices, leaving, { leaving = false }, onClose)
}

@Composable
private fun StepCard(icon: Int, title: String, line: String, tag: String?, problems: List<FlowProblem>, yes: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    val warn = stateColor("needs_you")
    Column(
        Modifier.fillMaxWidth().clip(shape).border(if (yes || problems.isNotEmpty()) 2.dp else 1.dp, if (problems.isNotEmpty()) stateColor("failed") else if (yes) warn else c.borderSubtle, shape)
            .testTag(testTag).clickable(role = Role.Button, onClickLabel = "Change it", onClick = onClick).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            IconTile(icon)
            Column(Modifier.weight(1f)) {
                tag?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium) }
                Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (line.isNotBlank()) Text(line, color = c.textSecondary, fontSize = 13.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
            }
        }
        problems.forEach { Text(it.message, color = stateColor("failed"), fontSize = 13.sp) }
    }
}

/** What a step does, in one line, with references read as words. */
private fun stepLine(s: JsonObject, store: AutomationStore): String {
    val bot = store.botName(s.str("botId") ?: s.str("fromBot"))
    val main = when (s.str("kind")) {
        "bot", "code" -> listOfNotNull(bot, s.str("instructions")).filter { it.isNotBlank() }.joinToString(": ")
        "app" -> listOfNotNull(s.str("connectorId"), s.str("tool")).filter { it.isNotBlank() }.joinToString(" · ") { plainKey(it.replace('.', ' ')) }
        "command" -> s.str("command")
        "if", "ask" -> s.str("question") ?: if (s.words("covers").isNotEmpty()) "You read it all and say yes" else null
        "text" -> listOfNotNull(when (s.str("from")) { "my_iphone" -> "From my iPhone"; "my_android" -> "From my Android"; else -> bot?.let { "From $it" } }, s.str("body")).filter { it.isNotBlank() }.joinToString(": ")
        "call" -> listOfNotNull(bot, s.str("purpose")).filter { it.isNotBlank() }.joinToString(": ")
        "draft" -> s.str("body")
        "wait" -> s.num("forSeconds")?.toLong()?.let { n -> if (n % 86400 == 0L) "${n / 86400} days" else if (n % 3600 == 0L) "${n / 3600} hours" else "${n / 60} minutes" } ?: if (s.child("event").str("type") == "reply") "For a reply" else "For GitHub checks"
        "iphone" -> s.str("shortcut") ?: s.str("action")?.let { plainKey(it.replace('.', ' ')) }
        "plan" -> s.str("goal")
        "all", "replay" -> null
        else -> "It stays as it is"
    }
    return main.orEmpty().replace(Regex("\\{\\{[^}]*\\}\\}"), "…")
}

/** The plus between steps. Its menu opens from it. */
@Composable
private fun AddStep(state: EditorState, afterId: String?, branch: String?, wide: Boolean = false, label: String = "Add a step", onAdded: (String) -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(12.dp)
    Box {
        if (wide) Column(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(shape).border(1.dp, c.borderStrong, shape).testTag("automationAddAnother").clickable(role = Role.Button) { open = true }.padding(horizontal = 14.dp, vertical = 10.dp),
        ) {
            Text("Add another step", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text("Turns this task into a workflow", color = c.textSecondary, fontSize = 13.sp)
        } else Row(
            Modifier.heightIn(min = 44.dp).clip(CircleShape).testTag("automationAdd_${afterId ?: "first"}${branch?.let { "_$it" } ?: ""}").clickable(role = Role.Button, onClickLabel = label) { open = true }
                .semantics { contentDescription = label }.padding(horizontal = 20.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            if (branch != null) Text(label, color = c.textSecondary, fontSize = 13.sp)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
            STEP_KINDS.forEach { k ->
                DropdownMenuItem(
                    text = {
                        Column(Modifier.widthIn(max = 260.dp).padding(vertical = 6.dp)) {
                            Text(k.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                            Text(k.line, color = c.textSecondary, fontSize = 12.sp)
                        }
                    },
                    leadingIcon = { Icon(painterResource(k.icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp)) },
                    onClick = { open = false; val (steps, id) = FlowEdit.add(state.def.steps, afterId, k.kind, branch); state.steps(steps); onAdded(id) },
                    modifier = Modifier.testTag("automationAddKind_${k.kind}"),
                )
            }
        }
    }
}

/** What the words changed, what is missing, and a newer version saved somewhere else. */
@Composable
private fun EditorNotices(state: EditorState) {
    val gone = state.problems.filter { p -> p.stepId == null || state.def.steps.none { it.str("id") == p.stepId } || state.oneStep }
    val stale = state.newer
    if (gone.isEmpty() && stale == null && state.notice == null && state.target.notes.isEmpty()) return
    Column(Modifier.padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        state.notice?.let { NoticeLine(it) }
        if (stale != null) {
            NoticeLine("This was changed on another device after you opened it. Nothing of yours is saved yet.")
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                FootButton("See the new one", "automationTakeNewer", filled = true) { state.takeNewer() }
                FootButton("Keep mine", "automationKeepMine", filled = false) { state.keepMine(); state.notice = "Tap Save to put yours in its place." }
            }
        }
        gone.map { it.message }.distinct().forEach { NoticeLine(it) }
        if (state.problems.isNotEmpty() && gone.isEmpty()) NoticeLine("Some steps need a bit more. They are marked below.")
        if (state.target.notes.isNotEmpty() && !state.saved) NoticeLine(state.target.notes.joinToString("\n"), error = false)
    }
}

/** On or off, when it stops, the last runs and Delete. */
@Composable
private fun EditorEnd(store: AutomationStore, state: EditorState, onRun: (String) -> Unit, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val flowId = state.def.id
    var deleting by remember { mutableStateOf(false) }
    LaunchedEffect(flowId) { if (flowId.isNotEmpty()) store.flows.loadRuns(flowId) }
    WebhookPart(store, state)
    if (state.saved) Row(verticalAlignment = Alignment.CenterVertically) {
        Text("On", color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        AutoSwitch(state.def.enabled, "On or off", "automationEnabled") { state.set("enabled" to JsonPrimitive(!state.def.enabled)) }
    }
    Column {
        FieldLabel("Stops")
        Text("When you turn it off. It also pauses after 3 failed runs in a row.", color = c.textSecondary, fontSize = 13.sp)
    }
    val runs = if (flowId.isNotEmpty()) store.flows.runsOf(flowId).take(10) else emptyList()
    if (runs.isNotEmpty()) Column {
        FieldLabel("Runs")
        runs.forEach { r ->
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("automationRun_${r.id}").clickable(role = Role.Button, onClickLabel = "Open the run") { onRun(r.id) }, verticalAlignment = Alignment.CenterVertically) {
                Text(relativeTime(parseTime(r.startedAt ?: r.createdAt)), color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                Text(runStateWords(r.state), color = stateColor(r.state), fontSize = 13.sp)
            }
        }
    }
    state.routine?.let { t ->
        // An older one-step task answers live here; there is no run page for it.
        val live = store.live[t.id]
        if (t.key in store.runningKeys) Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            FieldLabel("Running now")
            (live?.text ?: live?.steps?.lastOrNull())?.takeIf { it.isNotBlank() }?.let { Text(it, color = c.textPrimary, fontSize = 14.sp) }
            if (live?.canStop == true) ActionLink("Stop", "automationTaskStop") { scope.launch { store.stop(t) } }
        }
    }
    state.routine?.runs?.takeIf { it.isNotEmpty() }?.let { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { FieldLabel("Last runs"); RunStrip(it) } }
    if (state.saved) ActionLink("Delete", "automationDelete") { deleting = true }
    if (deleting) AskSheet("Delete this?", "It won't start again. Anything it has not sent yet is cancelled.", "Delete", "automationDeleteAsk", onNo = { deleting = false }, onYes = {
        deleting = false
        scope.launch {
            val row = state.routine ?: store.tasks.firstOrNull { it.type == TaskType.Flow && it.id == flowId }
            if (row != null && store.delete(row)) onClose() else state.notice = store.flows.notice ?: store.actionError ?: "It couldn't be deleted. Try again."
        }
    })
}

@Composable
private fun EditorFoot(store: AutomationStore, state: EditorState, onRun: (String) -> Unit, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val working = state.busy || state.def.id in store.flows.busy || state.routine?.let { it.key in store.runningKeys } == true
    Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (state.saved) FootButton("Run now", "automationRunNow", filled = false, enabled = !working && !state.dirty) {
            scope.launch {
                val t = state.routine
                if (t != null) { store.runNow(t); state.notice = store.actionError }
                else { val run = store.flows.run(state.def.id); if (run != null) onRun(run.id) else state.notice = store.flows.notice }
            }
        }
        FootButton(if (state.busy) "Saving…" else if (state.saved) "Save" else "Turn on", "automationSave", filled = true, enabled = !working && state.dirty) {
            scope.launch { if (state.save()) { val one = state.oneStep; store.load(); if ((one && !state.needsAddress) || state.def.id.isEmpty()) onClose() } }
        }
    }
}

/** The plan's terms, and leaving with changes. */
@Composable
private fun EditorSheets(state: EditorState, choices: FlowChoices, leaving: Boolean, onStay: () -> Unit, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    state.asking?.let { a ->
        PlanDisclosure(
            a.plan, state.busy, state.askError, onAccept = { scope.launch { state.acceptPlan() } },
            onCloud = {
                state.asking = null
                val cloud = choices.cloud
                if (cloud != null) a.apply(js(cloud)) else state.notice = "No Allternit Cloud model is offered to you right now. Pick another brain."
            },
            onDismiss = { state.asking = null },
        )
    }
    if (leaving) AskSheet("Leave without saving?", "Your changes are not kept.", "Leave", "automationLeave", onNo = onStay, onYes = onClose)
}
