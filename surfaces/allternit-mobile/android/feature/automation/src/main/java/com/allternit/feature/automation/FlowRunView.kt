package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.rememberReducedMotion
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject

/** One run, live: each step as it goes, and whatever it needs from the person. A yes to texts, calls and app actions opens the review. */
@Composable
internal fun FlowRunScreen(store: AutomationStore, runId: String, onReview: (String) -> Unit, onBack: () -> Unit) {
    val c = AllternitTheme.colors
    val flows = store.flows
    val scope = rememberCoroutineScope()
    var error by remember(runId) { mutableStateOf<String?>(null) }
    var again by remember(runId) { mutableIntStateOf(0) }
    val run = flows.runs[runId]
    DisposableEffect(runId) { flows.watch(runId, true); onDispose { flows.watch(runId, false) } }
    LaunchedEffect(runId, again) { error = null; error = flows.loadRun(runId) }

    AutoScaffold(run?.name?.ifBlank { null } ?: "Run", onBack = onBack, backTag = "automationRunBack", trailing = {
        if (run != null && !run.isFinal && flows.place != FlowPlace.Account) ActionLink("Stop", "automationRunStop", enabled = runId !in flows.busy) { scope.launch { flows.stop(runId) } }
    }) {
        when {
            run == null && error != null -> Box(Modifier.fillMaxWidth().padding(20.dp)) { ErrorState("Couldn't load this run", error.orEmpty(), { again++ }) }
            run == null -> Loading()
            else -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) { StateTag(runStateWords(run.state), stateColor(run.state), "automationRunState") }
                    val at = parseTime(run.startedAt ?: run.createdAt)
                    if (at > 0) Text("Started ${relativeTime(at).lowercase()}", color = c.textSecondary, fontSize = 13.sp)
                    if (run.test) Text("Test, nothing is sent", color = c.textSecondary, fontSize = 13.sp)
                }
                (flows.notice ?: error)?.let { NoticeLine(it, Modifier.padding(top = 10.dp), action = "Reload") { flows.notice = null; again++ } }
                run.waiting?.takeIf { run.state == "waiting" }?.let { NoticeLine(it.message.ifBlank { waitingWords(it.reason) }, Modifier.padding(top = 10.dp), error = false) }
                run.error?.takeIf { run.isFinal && run.state != "done" }?.let { NoticeLine(it, Modifier.padding(top = 10.dp)) }
                if (flows.place == FlowPlace.Account) NoticeLine("Your computer is off, so the steps can't be shown. They come back when it does.", Modifier.padding(top = 10.dp), error = false)
                Box(Modifier.height(14.dp))
                val steps = run.def?.steps?.let { FlowEdit.ordered(it) }.orEmpty()
                val states = run.steps.orEmpty().associateBy { it.stepId }
                steps.forEachIndexed { i, s ->
                    val id = s.str("id").orEmpty()
                    if (i > 0) StepLine()
                    RunStep(store, run, s, states[id], onReview)
                }
                // A need with no step to show it on (a summary only, or a step this app was not told about).
                run.needsYou?.takeIf { n -> steps.none { it.str("id") == n.stepId } }?.let { n ->
                    NeedPart(store, run, n, null, onReview)
                }
            }
        }
    }
}

internal fun waitingWords(reason: String): String = when (reason) {
    "computer_busy" -> "Your computer is busy. This goes on when it's free."
    "phone_offline" -> "Waiting for your phone. Open Allternit on it."
    "desktop_closed" -> "Open Allternit Desktop"
    "timer" -> "Waiting for the time to pass"
    "event" -> "Waiting for something to happen"
    "call" -> "On the call"
    else -> UPDATE_TO_SEE
}

@Composable
internal fun ActionLink(label: String, testTag: String, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).testTag(testTag).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
        Text(label, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** The line that joins two step cards. */
@Composable
internal fun StepLine() { Box(Modifier.padding(start = 31.dp).width(2.dp).height(14.dp).background(AllternitTheme.colors.borderStrong)) }

@Composable
private fun RunStep(store: AutomationStore, run: FlowRun, step: JsonObject, state: FlowStepState?, onReview: (String) -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    val s = state?.state ?: "pending"
    val need = run.needsYou?.takeIf { it.stepId == step.str("id") && !run.isFinal }
    var open by remember(run.id, step.str("id")) { mutableStateOf(false) }
    val output = state?.result?.let { stepOutput(it) }
    Column(
        Modifier.fillMaxWidth().clip(shape).border(if (need != null) 2.dp else 1.dp, if (need != null) stateColor("needs_you") else c.borderSubtle, shape)
            .testTag("automationRunStep_${step.str("id")}").padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(Modifier.semantics(mergeDescendants = true) { stateDescription = runStateWords(s) }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            IconTile(stepIcon(step.str("kind")))
            Column(Modifier.weight(1f)) {
                Text(step.str("title") ?: stepLabel(step.str("kind")), color = if (s == "pending" || s == "skipped") c.textSecondary else c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(runStateWords(s) + if ((state?.tries ?: 0) > 1) " · try ${state?.tries}" else "", color = if (s == "pending" || s == "skipped") c.textTertiary else stateColor(s), fontSize = 13.sp)
            }
            if (s == "running") {
                if (rememberReducedMotion()) Text("…", color = c.textSecondary, fontSize = 18.sp) else CircularProgressIndicator(Modifier.size(18.dp), color = c.textSecondary, strokeWidth = 2.dp)
            }
        }
        state?.errorMessage?.let { Text(it, color = stateColor("failed"), fontSize = 13.sp) }
        if (step.str("kind") in setOf("bot", "code", "plan")) readsLine(state?.result)?.let { Text(it, color = c.textTertiary, fontSize = 13.sp) }
        if (!output.isNullOrBlank()) {
            if (open) Text(output, color = c.textPrimary, fontSize = 14.sp, lineHeight = 20.sp)
            ActionLink(if (open) "Hide the result" else "Show the result", "automationRunResult_${step.str("id")}") { open = !open }
        }
        if (need != null) NeedPart(store, run, need, state, onReview)
        else if (s == "result_unknown" && !run.isFinal) NeedPart(store, run, FlowHold("result_unknown", step.str("id"), "", null, null), state, onReview)
        else if (s == "failed" && !run.isFinal) RetryRow(store, run, step.str("id").orEmpty())
    }
}

/** A step's result in plain words: its own text first, otherwise every value it gave. */
internal fun stepOutput(o: JsonObject): String? {
    val main = listOf("text", "summary", "stdout").firstNotNullOfOrNull { k -> o.str(k)?.takeIf { it.isNotBlank() } }
    return main ?: plainValue(JsonObject(o - "reads")).takeIf { it != "Nothing" }
}

/** A bot, code or plan step uses the web or the person's apps, never both: say which was off. */
internal fun readsLine(result: JsonObject?): String? = when (result.str("reads")) {
    "web" -> "Your apps were off for this step."
    "apps" -> "Web was off for this step."
    else -> null
}

@Composable
private fun RetryRow(store: AutomationStore, run: FlowRun, step: String) {
    val scope = rememberCoroutineScope()
    Row { FootButton("Try again", "automationRunRetry", filled = true, enabled = run.id !in store.flows.busy) { scope.launch { store.flows.retry(run.id, step) } } }
}

/** What the run is asking for. Only an approval opens the review; nothing here says yes to a send. */
@Composable
private fun NeedPart(store: AutomationStore, run: FlowRun, need: FlowHold, state: FlowStepState?, onReview: (String) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val flows = store.flows
    val step = need.stepId.orEmpty()
    val free = run.id !in flows.busy
    var note by remember(run.id, step) { mutableStateOf("") }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        val line = need.message.ifBlank {
            when (need.reason) {
                "approval" -> "Read it, then say yes or no."
                "result_unknown" -> "We lost contact, so we can't tell if it happened."
                "brain" -> "Connect a brain to go on."
                "sign_in" -> "An app needs you to sign in again."
                "shortcut_missing" -> "Add the shortcut on your iPhone first."
                "open_desktop" -> "Open Allternit Desktop."
                "interrupted" -> "This was cut off. Try it again when you're ready."
                "plan_consent" -> "Read and accept how your plan is used first."
                else -> if (need.reason == "question") "" else UPDATE_TO_SEE
            }
        }
        if (line.isNotBlank()) Text(line, color = c.textPrimary, fontSize = 15.sp)
        when (need.reason) {
            "approval" -> need.approvalId?.let { id -> Row { FootButton("Review", "automationRunReview", filled = true) { onReview(id) } } }
            "question" -> {
                LibraryField("", note, "Add a note (optional)", "automationRunNote", singleLine = false) { note = it.take(2000) }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    FootButton("No", "automationRunNo", filled = false, enabled = free) { scope.launch { flows.answer(run.id, step, false, note) } }
                    FootButton("Yes", "automationRunYes", filled = true, enabled = free) { scope.launch { flows.answer(run.id, step, true, note) } }
                }
            }
            "result_unknown" -> {
                Text("Check first: look in your messages, your calls or the app. It is never sent again by itself.", color = c.textSecondary, fontSize = 13.sp)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    FootButton("It didn't happen", "automationRunNotOut", filled = false, enabled = free) { scope.launch { flows.settle(run.id, step, false) } }
                    FootButton("It happened", "automationRunWentOut", filled = true, enabled = free) { scope.launch { flows.settle(run.id, step, true) } }
                }
            }
            // A plan's consent is read and accepted in the task's own editor, where the plan was picked.
            "plan_consent" -> PlanConsentPart(store, run, step)
            "brain", "sign_in", "shortcut_missing", "open_desktop", "interrupted" -> RetryRow(store, run, step)
            else -> Unit
        }
    }
}

/** The same disclosure as the editor, for a run that stopped on it. */
@Composable
private fun PlanConsentPart(store: AutomationStore, run: FlowRun, step: String) {
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val def = run.def
    val plan = planBrain(def?.steps?.firstOrNull { it.str("id") == step }.str("brain") ?: def?.brain)
    if (plan == null) { RetryRow(store, run, step); return }
    Row { FootButton("Read and accept", "automationRunConsent", filled = true) { open = true } }
    if (open) PlanDisclosure(
        plan, busy = run.id in store.flows.busy, error = error,
        onAccept = { scope.launch { when (val r = store.flows.client.accept(plan.vendor)) { is FlowResult.Ok -> { open = false; store.flows.retry(run.id, step) }; is FlowResult.Fail -> error = r.message } } },
        // Another brain is picked in the task itself; this run keeps the copy it started with.
        onCloud = { open = false; store.flows.notice = "Open the task and pick Allternit Cloud, then run it again." },
        onDismiss = { open = false },
    )
}
