package com.allternit.feature.projects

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.launch

/*
 * Al's coordinator cards (projects gaps G1, G3, G4): Android twin of the iOS ProjectAl* views in
 * BotProjectPage.swift. They render inside the one ProjectConversation list, so day dividers,
 * waiting cards and thread chips are unchanged. No animation anywhere, so there is nothing to
 * turn off when animations are off.
 */

@Composable
private fun cardModifier(c: com.allternit.core.design.AllternitColorScheme) =
    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPanel).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))

/** The greeting: role text and the starters as a list. [onStarter] gets `start_thread`, `add_repo` or `weekly_update`. */
@Composable
fun AlGreetingCard(payload: ProjectGreetingPayload, onStarter: (String) -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Al", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            Text(" · coordinator", color = c.textTertiary, fontSize = 12.sp)
        }
        Text(
            "Ask me anything and I answer here. For bigger work I start threads and hand them to a bot or an agent. When a thread finishes I post an update in this chat. You can change my instructions, add repos, or ask me for scheduled updates.",
            color = c.textSecondary, fontSize = 13.5.sp,
        )
        Column(cardModifier(c)) {
            payload.starters.forEachIndexed { i, s ->
                if (i > 0) Box(Modifier.fillMaxWidth().height(0.5.dp).background(c.borderSubtle))
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable { onStarter(s.id) }.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(s.title, color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium)
                        s.hint?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp) }
                    }
                    Text("›", color = c.textTertiary, fontSize = 16.sp)
                }
            }
        }
    }
}

private fun plural(n: Int, one: String, many: String) = "$n ${if (n == 1) one else many}"

/** The working checklist: reading, planned, starting, then the planned tasks. */
@Composable
fun AlWorkingCard(payload: ProjectWorkingPayload) {
    val c = AllternitTheme.colors
    val order = listOf("reading", "planned", "starting")
    val at = order.indexOf(payload.phase ?: "reading").coerceAtLeast(0)
    val tasks = payload.tasks.orEmpty()
    val followUps = tasks.count { !it.kept && (it.existing || it.reopened) }
    val threadCount = tasks.count { !it.kept } - followUps
    val starting = "Starting ${plural(threadCount, "thread", "threads")}"
    val sending = plural(followUps, "follow-up", "follow-ups")
    val steps = listOf(
        "Reading ${plural(payload.messageCount ?: 0, "message", "messages")}",
        "Planned ${plural(tasks.size, "task", "tasks")}",
        if (followUps == 0) starting else if (threadCount > 0) "$starting · sending $sending" else "Sending $sending",
    )
    Column(
        cardModifier(c).widthIn(max = 360.dp).padding(horizontal = 12.dp, vertical = 10.dp)
            .semantics { contentDescription = "Al is working. ${steps[at]}" },
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text("✦ ${steps[at]}", color = c.textSecondary, fontSize = 12.5.sp)
        steps.forEachIndexed { i, text ->
            val mark = if (i < at) "✓" else if (i == at) "◐" else "○"
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(mark, color = if (i == at) c.textPrimary else c.textTertiary, fontSize = 13.sp)
                Text(text, color = if (i > at) c.textTertiary else c.textPrimary, fontSize = 13.sp)
            }
        }
        if (at >= 1 && tasks.isNotEmpty()) {
            Box(Modifier.fillMaxWidth().height(0.5.dp).background(c.borderSubtle))
            tasks.forEach { t ->
                Column {
                    Text(t.title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text("from message${if (t.fromMessages.size == 1) "" else "s"} ${t.fromMessages.joinToString(", ")}", color = c.textTertiary, fontSize = 11.5.sp)
                        t.worker?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp) }
                        if (t.kept) {
                            Text("Al keeps this", color = c.textTertiary, fontSize = 11.5.sp,
                                modifier = Modifier.clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 7.dp, vertical = 1.dp))
                        }
                    }
                }
            }
        }
    }
}

/** Why a PR cannot merge now, or null when it is open, green and mergeable. */
private fun prBlocker(pr: ProjectMergePr): String? {
    val state = pr.state ?: "open"
    if (state != "open") return if (state == "draft") "is a draft" else "is $state"
    val failed = pr.failed ?: 0
    val running = pr.running ?: 0
    if (failed > 0) return "$failed check${if (failed == 1) "" else "s"} failed"
    if (running > 0) return "$running of ${pr.total ?: running} checks still running"
    if (pr.mergeable == false) return "has a merge conflict"
    return null
}

private fun everyText(every: String): String {
    val t = every.trim()
    val n = t.dropLast(1).toIntOrNull() ?: return "every $every"
    return when (t.lastOrNull()) {
        'm' -> if (n >= 60 && n % 60 == 0) "every ${n / 60} h" else "every $n min"
        'h' -> "every $n h"
        'd' -> "every $n day${if (n == 1) "" else "s"}"
        else -> "every $every"
    }
}

private fun skipText(reason: String?) = when (reason) {
    "stale" -> "moved since you saw it"
    "checks" -> "checks not green"
    else -> "closed"
}

/** A merge or watch card. Approve / Deny go through [ProjectGapsClient]; the person's OK is the only thing that acts. */
@Composable
fun AlActionCard(
    projectId: String, payload: ProjectActionPayload,
    onChanged: () -> Unit, onConnectGithub: () -> Unit, onOpenRoutines: () -> Unit,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var current by remember { mutableStateOf(payload) }
    LaunchedEffect(payload) { current = payload }
    var busy by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    var needsGithub by remember { mutableStateOf(false) }

    val isMerge = current.type == "merge"
    val prs = current.mergePrs.orEmpty()
    val pending = current.state == "pending"
    val hasBlocker = prs.any { prBlocker(it) != null }
    val canApprove = pending && !busy && (!isMerge || (prs.isNotEmpty() && !hasBlocker))

    fun run(call: suspend () -> ProjectActionPayload) {
        busy = true; note = null; needsGithub = false
        scope.launch {
            try {
                current = call()
                onChanged()
            } catch (e: ProjectsGapError) {
                when (e) {
                    is ProjectsGapError.Stale -> {
                        note = "This changed while you were looking. Showing the latest."
                        try { current = ProjectGapsClient.action(projectId, current.actionId) }
                        catch (_: Exception) { note = "This changed and I could not reload it. Try again." }
                    }
                    is ProjectsGapError.PersonRequired -> note = "Approve this from a signed-in app."
                    is ProjectsGapError.GithubNotConnected -> { needsGithub = true; note = "GitHub is not connected." }
                    is ProjectsGapError.Expired -> note = "This request expired. Ask Al again."
                    else -> note = e.message ?: "That did not go through. Try again."
                }
            } catch (_: Exception) {
                note = "That did not go through. Try again."
            } finally {
                busy = false
            }
        }
    }

    val stateText = when (current.state) {
        "approved" -> "Approved. Working on it…"
        "denied" -> "Denied. Nothing was changed."
        "done" -> "Done"
        "failed" -> current.error?.let { "Failed: $it" } ?: "Failed"
        "expired" -> "This request expired. Ask Al again."
        else -> "Waiting for your OK"
    }

    Column(cardModifier(c)) {
        Text(
            if (isMerge) "Merge pull requests" else "Keep watch: ${current.watchName.orEmpty()}",
            color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
        )
        Box(Modifier.fillMaxWidth().height(0.5.dp).background(c.borderSubtle))
        if (isMerge) {
            prs.forEach { pr ->
                val why = prBlocker(pr)
                val merged = current.merged?.any { it.repo == pr.repo && it.number == pr.number } ?: false
                val skipped = current.skipped?.firstOrNull { it.repo == pr.repo && it.number == pr.number }
                Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Row {
                        Text("${pr.repo}#${pr.number} ", color = c.textSecondary, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                        Text(pr.title.orEmpty(), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    }
                    val mergeable = if (pr.mergeable == false) "conflict" else if (pr.mergeable == true) "mergeable" else "mergeable unknown"
                    Text("${pr.passed ?: 0} passed · ${pr.failed ?: 0} failed · ${pr.running ?: 0} running · ${pr.total ?: 0} total · $mergeable", color = c.textTertiary, fontSize = 11.5.sp)
                    if (merged) Text("merged", color = c.textTertiary, fontSize = 11.5.sp)
                    skipped?.let { Text("skipped: ${skipText(it.reason)}", color = c.textTertiary, fontSize = 11.5.sp) }
                    if (pending && why != null) Text(why, color = AllternitStatic.StatusWarning, fontSize = 11.5.sp)
                }
                Box(Modifier.fillMaxWidth().height(0.5.dp).background(c.borderSubtle))
            }
        } else {
            Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                current.watchPrompt?.let { Text(it, color = c.textSecondary, fontSize = 13.sp) }
                current.watchEvery?.let { Text(everyText(it), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
            }
        }
        Column(Modifier.fillMaxWidth().background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                if (pending) {
                    Button(
                        enabled = canApprove,
                        onClick = {
                            val approvals = if (isMerge) prs.map { ActionApproval(it.repo, it.number, it.headSha.orEmpty()) } else null
                            run { ProjectGapsClient.approveAction(projectId, current.actionId, approvals) }
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = c.textPrimary, contentColor = c.bgPanel),
                    ) { Text(if (isMerge) "Merge ${prs.size}" else "Start watching", fontSize = 12.5.sp) }
                    OutlinedButton(enabled = !busy, onClick = { run { ProjectGapsClient.denyAction(projectId, current.actionId) } }) {
                        Text("Deny", color = c.textPrimary, fontSize = 12.5.sp)
                    }
                } else {
                    Text(stateText, color = c.textSecondary, fontSize = 12.5.sp)
                }
                if (!isMerge && current.state == "done" && current.routineId != null) {
                    // No pause call on Android yet: the Routines pane pauses it.
                    OutlinedButton(onClick = onOpenRoutines) { Text("Pause in Routines", color = c.textPrimary, fontSize = 12.5.sp) }
                }
                if (needsGithub) {
                    Button(onClick = onConnectGithub, colors = ButtonDefaults.buttonColors(containerColor = c.textPrimary, contentColor = c.bgPanel)) {
                        Text("Connect GitHub", fontSize = 12.5.sp)
                    }
                }
            }
            if (pending && isMerge && hasBlocker) {
                Text("Approve is off until every listed PR is green and mergeable. Ask Al to check again.", color = c.textTertiary, fontSize = 11.5.sp)
            }
            note?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
        }
    }
}

/** "Watch reported · text". */
@Composable
fun AlWatchLine(text: String) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth()) {
        Text("Watch reported", color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
        if (text.isNotEmpty()) Text(" · $text", color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

/** Synthesis / fanout thread chips with "Ready for your review". */
@Composable
fun AlThreadChips(refs: List<ProjectThreadRef>, ready: Set<String>, onOpen: (String) -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        refs.forEach { ref ->
            Row(
                cardModifier(c).heightIn(min = 44.dp).clickable { onOpen(ref.id) }.padding(horizontal = 10.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(ref.title ?: "Thread", color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                ref.prs?.firstOrNull()?.let { Text("#${it.number}", color = c.textSecondary, fontSize = 11.sp) }
                ref.status?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp) }
                if (ref.id in ready) {
                    Text("Ready for your review", color = c.textPrimary, fontSize = 11.sp, fontWeight = FontWeight.Medium,
                        modifier = Modifier.clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 7.dp, vertical = 1.dp))
                }
            }
        }
    }
}
