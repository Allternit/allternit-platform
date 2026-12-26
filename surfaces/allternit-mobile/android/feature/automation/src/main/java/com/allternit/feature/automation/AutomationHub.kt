package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.ui.res.painterResource
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.IntroSeenStore
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.bots.RoutineRule
import com.allternit.feature.bots.RoutineScheduleEditor
import com.allternit.feature.chat.ChatBackend
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.R as DesignR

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

/** A starter for the New task sheet (Desktop's TASK_TEMPLATES, name, description and prompt word for word; custom-task left out as on web). */
internal class TaskTemplate(val name: String, val line: String, val type: TaskType, val icon: Int, val instruction: String)
internal val TEMPLATES = listOf(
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
/** One button goes round them, like the approved phone design: List, Calendar, Graph. */
internal enum class RoutinesView(val label: String, val icon: Int) {
    List("List", DesignR.drawable.ph_list_bullets), Calendar("Calendar", DesignR.drawable.ph_calendar_blank), Graph("Graph", DesignR.drawable.ph_graph)
}

/** The empty box under "Your tasks": a clock, the title and one grey line (no computer, filtered, or nothing yet). */
@Composable
internal fun NoTasksBox(type: TaskType?, query: String?, onNew: (() -> Unit)?) {
    val c = AllternitTheme.colors
    if (query != null) {
        EmptyBox(
            "No matches", "Nothing matches that search.", Modifier.padding(horizontal = 14.dp).testTag("automationEmpty"),
            onClick = null,
            art = com.allternit.core.design.EmptyArtKind.Search,
        )
    } else {
        EmptyBox(
            if (type == null || type == TaskType.Heartbeat) "No automation tasks yet" else "Nothing here yet",
            if (type == null || type == TaskType.Heartbeat) "Say what should happen, or tap New." else "Tap New task to set up your first ${type.label}.",
            Modifier.padding(horizontal = 14.dp).testTag("automationEmpty"),
            onClick = onNew,
            art = com.allternit.core.design.EmptyArtKind.Bell,
        )
    }
}

@Composable
internal fun TemplateCard(t: TaskTemplate, onClick: () -> Unit) {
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
    }
}

@Composable
internal fun LocalLink(onClick: () -> Unit) {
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
