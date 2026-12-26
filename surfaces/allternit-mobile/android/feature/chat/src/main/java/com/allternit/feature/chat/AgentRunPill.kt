package com.allternit.feature.chat

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.rememberReducedMotion
import com.allternit.core.design.runtimeLogo
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/*
 * The chat's agent pill (iOS AgentRunPill, web components/agent-run-tree/AgentRunRow.tsx): under a
 * reply's steps when it handed work to two or more agents. Closed, it is the faces of who is
 * working. A tap opens it in place to the list of agents, the newest line between them and the
 * totals; a row opens to its model, spend, failure reason, Retry and Resume. Details opens the
 * full run tree ([AgentRunTreeSheet]).
 */

// MARK: - What the pill reads from the tree

/** Every agent under this one in tree order, with its depth (1 = handed out by the root). */
internal val RunNode.agents: List<Pair<RunNode, Int>>
    get() = buildList { walk { n, depth -> if (depth > 0) add(n to depth) } }

/** Running agents the runtime can stop. Stopping one also stops the agents under it, so those are left out. */
internal val RunNode.stoppable: List<RunNode>
    get() = children.flatMap { if (it.isControllable && it.status.isLive && it.taskId != null) listOf(it) else it.stoppable }

/** This agent or one under it is still at work. */
private val RunNode.hasLive: Boolean get() = status.isLive || children.any { it.hasLive }

/** Wall time of the whole hand-off; null when no agent reports a start. */
internal fun RunNode.runElapsedMs(now: Long): Long? {
    val started = agents.map { it.first }.filter { it.startedAt != null }
    val first = started.minOfOrNull { it.startedAt!! } ?: return null
    return (started.maxOf { it.finishedAt ?: now } - first).coerceAtLeast(0)
}

/** One readable line of at most 200 characters, or nothing for a raw JSON result. */
private fun messageText(text: String): String {
    val line = text.replace(Regex("</?[a-zA-Z_]+>"), " ").trim().replace(Regex("\\s+"), " ")
    if (line.startsWith("{") || line.startsWith("[")) return ""
    return if (line.length > 200) line.take(199) + "…" else line
}

/**
 * The newest line between two agents. Runtimes that report `lastMessage` are taken at their word;
 * for older ones the newest hand-back (output) or hand-out (task) stands in.
 */
internal val RunNode.latestMessage: AgentMessageLine?
    get() {
        val all = agents.map { it.first }
        fun display(who: String): String {
            val last = who.substringAfterLast('/')
            if (last.lowercase() in setOf("root", "main", "parent", "lead")) return name
            return all.firstOrNull { it.id == who || it.taskId == who || it.childSessionId == who || it.path == who || (it.slug != null && it.slug == SubagentNames.slug(last)) }?.name ?: who
        }
        fun newest(lines: List<AgentMessageLine>) = lines.reduceOrNull { best, line -> if ((line.at ?: 0.0) >= (best.at ?: 0.0)) line else best }

        newest(all.mapNotNull { it.lastMessage }.filter { messageText(it.text).isNotEmpty() })?.let {
            return AgentMessageLine(display(it.from), display(it.to), messageText(it.text), it.at)
        }
        fun visit(parent: RunNode): List<AgentMessageLine> = parent.children.flatMap { child ->
            listOf(
                AgentMessageLine(parent.name, child.name, messageText(child.task), child.startedAt?.toDouble()),
                AgentMessageLine(child.name, parent.name, if (child.status.isLive) "" else messageText(child.output.orEmpty()), child.finishedAt?.toDouble()),
            ).filter { it.text.isNotEmpty() } + visit(child)
        }
        return newest(visit(this))
    }

private fun count(n: Int) = if (n == 1) "1 agent" else "$n agents"

/** The buttons say Pause and Resume, so an interrupted run reads "Paused". */
private val RunStatus.pillLabel get() = if (this == RunStatus.Interrupted) "Paused" else label

/** What the chip beside "Leads N agents" says. */
private fun summary(nodes: List<RunNode>): Pair<String, RunStatus> {
    val live = nodes.count { it.status.isLive }
    if (live > 0) return "$live at work" to RunStatus.Running
    for (s in listOf(RunStatus.Failed, RunStatus.Interrupted, RunStatus.Stopped)) {
        val n = nodes.count { it.status == s }
        if (n > 0) return "$n ${s.pillLabel.lowercase()}" to s
    }
    return "Done" to RunStatus.Done
}

private const val LIST_MAX = 6

// MARK: - The pill

@Composable
internal fun AgentRunPill(steps: List<ToolCallRecord>, sessionId: String?, streaming: Boolean, backend: ChatBackend?, onDetails: () -> Unit, onSendPrompt: ((String) -> Unit)?) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    val state = remember(sessionId, backend) { SessionTasksState(sessionId, backend) }
    // A chat can hold many finished pills: one stops asking once its reply ended and no agent runs, and a Resume starts it again.
    val live = RunTreeBuilder.subagents(state.tasks).any { RunTreeBuilder.node(it).hasLive }
    LaunchedEffect(state, streaming, live) { state.poll { !streaming && RunTreeBuilder.subagents(state.tasks).none { RunTreeBuilder.node(it).hasLive } } }
    // What the person chose; null = open by itself while the reply runs, folded once it ends.
    var chosen by rememberSaveable { mutableStateOf<Boolean?>(null) }
    val open = chosen ?: streaming
    val root = RunTreeBuilder.tree("Main agent", steps, state.tasks)
    val shape = RoundedCornerShape(if (open) 18.dp else 26.dp)
    Box(Modifier.padding(vertical = 4.dp).clip(shape).background(c.bgPanel).border(1.dp, c.borderSubtle, shape)) {
        AnimatedContent(
            targetState = open,
            transitionSpec = {
                val ms = if (reduced) 0 else 260
                (fadeIn(tween(ms)) togetherWith fadeOut(tween(ms / 2))).using(SizeTransform { _, _ -> tween(ms) })
            },
            label = "agentPill",
        ) { isOpen ->
            if (isOpen) PillCard(root, state, sessionId != null, onClose = { chosen = false }, onDetails = onDetails, onSendPrompt = onSendPrompt.takeIf { !streaming })
            else ClosedPill(root) { chosen = true }
        }
    }
}

@Composable
private fun ClosedPill(root: RunNode, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val nodes = root.agents.map { it.first }
    // Four faces rather than three and a lonely "+1".
    val faces = nodes.take(if (nodes.size == 4) 4 else 3)
    val (label, status) = summary(nodes)
    Row(
        // The tag goes first: clearing the semantics below would drop it.
        Modifier.testTag("agentPill").height(52.dp).clickable(role = Role.Button, onClick = onOpen).padding(start = 9.dp, end = 16.dp)
            .clearAndSetSemantics { contentDescription = "Show ${count(nodes.size)}, $label" },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy((-7).dp)) { faces.forEach { PillFace(it, 32.dp) } }
        if (nodes.size > faces.size) Text("+${nodes.size - faces.size}", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        if (status != RunStatus.Done && !status.isLive) StatusMark(status)
        Icon(painterResource(DesignR.drawable.ph_caret_down), null, tint = c.textSecondary, modifier = Modifier.size(12.dp))
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PillCard(root: RunNode, state: SessionTasksState, hasSession: Boolean, onClose: () -> Unit, onDetails: () -> Unit, onSendPrompt: ((String) -> Unit)?) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val agents = root.agents
    val nodes = agents.map { it.first }
    val (label, status) = summary(nodes)
    var openRow by rememberSaveable { mutableStateOf<String?>(null) }
    var stopping by remember { mutableStateOf(false) }
    var stopError by remember { mutableStateOf<String?>(null) }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val live = nodes.any { it.status.isLive }
    LaunchedEffect(live) { now = System.currentTimeMillis(); while (live) { delay(1000); now = System.currentTimeMillis() } }

    Column(Modifier.widthIn(max = 400.dp).fillMaxWidth().padding(vertical = 8.dp).testTag("agentPillCard")) {
        Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.size(32.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_git_fork), null, tint = c.textPrimary, modifier = Modifier.size(15.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(root.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Leads ${count(nodes.size)}", color = c.textSecondary, fontSize = 12.sp, maxLines = 1)
                    Text(
                        label, color = if (status == RunStatus.Done) c.textSecondary else c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1,
                        modifier = Modifier.clip(CircleShape).background(statusColor(status).copy(alpha = 0.18f)).padding(horizontal = 7.dp, vertical = 1.dp),
                    )
                }
            }
            Box(Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onClose).semantics { contentDescription = "Collapse agents" }, contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_x), null, tint = c.textPrimary, modifier = Modifier.size(15.dp))
            }
        }
        Column(Modifier.padding(start = 29.dp, end = 14.dp)) {
            val shown = if (agents.size <= LIST_MAX + 1) agents else agents.take(LIST_MAX)
            shown.forEach { (node, depth) ->
                PillRow(node, depth, now, openRow == node.id, state, onSendPrompt) { openRow = if (openRow == node.id) null else node.id }
            }
            if (agents.size > shown.size) Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onDetails).padding(start = 32.dp), contentAlignment = Alignment.CenterStart) {
                Text("Show all ${agents.size} agents", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
        }
        root.latestMessage?.let { m ->
            Column(
                Modifier.padding(start = 14.dp, end = 14.dp, top = 6.dp).fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 8.dp)
                    .semantics(mergeDescendants = true) {}.testTag("agentPillMessage"),
            ) {
                Text("${m.from} → ${m.to}", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { contentDescription = "${m.from} to ${m.to}" })
                Text(m.text, color = c.textPrimary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        var cost = 0.0
        var tokens = 0
        nodes.forEach { cost += it.cost ?: 0.0; tokens += it.tokens }
        val stoppable = if (hasSession) root.stoppable.mapNotNull { it.taskId } else emptyList()
        FlowRow(Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, top = 8.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            Row(Modifier.heightIn(min = 48.dp), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
                root.runElapsedMs(now)?.let { Stat("Time", RunFormat.elapsed(it)) }
                Stat("Finished", "${nodes.count { it.status == RunStatus.Done }}/${nodes.size}")
                if (tokens > 0) Stat("Tokens", RunFormat.tokens(tokens).removeSuffix(" tok").uppercase())
                if (cost > 0) Stat("Cost", RunFormat.cost(cost))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PillButton("Details", onClick = onDetails)
                if (stoppable.isNotEmpty()) PillButton(if (stopping) "Stopping…" else "Stop", enabled = !stopping) {
                    stopping = true
                    stopError = null
                    scope.launch {
                        try { if (!state.stopAll(stoppable)) stopError = "Couldn't stop them. Try again." } finally { stopping = false }
                    }
                }
            }
        }
        stopError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 14.dp)) }
    }
}

/** One agent. A tap opens what it is running on, what it cost and why it failed. */
@Composable
private fun PillRow(node: RunNode, depth: Int, now: Long, open: Boolean, state: SessionTasksState, onSendPrompt: ((String) -> Unit)?, onToggle: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val line = c.borderStrong
    Column(
        // The hand-off line: down from the agent above, then across to this one.
        Modifier.padding(start = (minOf(depth - 1, 3) * 16).dp).drawBehind {
            val x = (-14).dp.toPx()
            val y = 24.dp.toPx()
            drawLine(line, Offset(x, (-24).dp.toPx()), Offset(x, y), 1.dp.toPx())
            drawLine(line, Offset(x, y), Offset((-3).dp.toPx(), y), 1.dp.toPx())
        },
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClickLabel = if (open) "Hide the details" else "Show the details", onClick = onToggle)
                .clearAndSetSemantics { contentDescription = "${node.name}, ${node.task}, ${node.status.pillLabel}" }
                .alpha(if (node.status == RunStatus.Queued || node.status == RunStatus.Stopped) 0.55f else 1f),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PillFace(node, 24.dp)
            Text(
                buildAnnotatedString { withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(node.name) }; append("  ${node.task}") },
                color = c.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
            )
            StatusMark(node.status)
        }
        if (open) Column(Modifier.padding(start = 32.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (node.task.isNotEmpty()) Text(node.task, color = c.textPrimary, fontSize = 12.sp)
            val facts = listOfNotNull(node.status.pillLabel, node.model, RunFormat.spend(node.cost, node.tokens), node.elapsedMs(now)?.takeIf { it >= 1000 }?.let(RunFormat::elapsed))
            Text(facts.joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
            val taskId = node.taskId
            if (node.status == RunStatus.Failed) {
                Text(node.error ?: "It stopped with an error and gave no reason.", color = AllternitStatic.StatusError, fontSize = 12.sp)
                if (onSendPrompt != null) PillButton("Retry", label = "Retry ${node.name}") { onSendPrompt(RunTreeBuilder.retryPrompt(node)) }
            } else if (node.status == RunStatus.Interrupted && node.isControllable && taskId != null) {
                val busy = taskId in state.busy
                PillButton(if (busy) "Resuming…" else "Resume", enabled = !busy, label = "Resume ${node.name}") { scope.launch { state.control("resume", taskId) } }
                state.actionError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp) }
            }
        }
    }
}

@Composable
private fun Stat(label: String, value: String) {
    val c = AllternitTheme.colors
    Column(Modifier.semantics(mergeDescendants = true) {}) {
        Text(label, color = c.textSecondary, fontSize = 12.sp, maxLines = 1)
        Text(value, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

/** A 32 dp outlined button on a 48 dp target. */
@Composable
private fun PillButton(title: String, enabled: Boolean = true, label: String = title, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 48.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            title, color = c.textPrimary.copy(alpha = if (enabled) 1f else 0.5f), fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1,
            modifier = Modifier.border(1.dp, c.borderStrong, RoundedCornerShape(9.dp)).padding(horizontal = 12.dp, vertical = 7.dp),
        )
    }
}

/** The maker's logo when the model is known, else the agent's own face. */
@Composable
private fun PillFace(node: RunNode, size: Dp) {
    val logo = remember(node.modelId) { runtimeLogo(node.modelId) }
    Box(
        Modifier.size(size).clip(CircleShape).background(Color.White).border(1.dp, AllternitTheme.colors.borderStrong, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        if (logo != null) Image(painterResource(logo), null, contentScale = ContentScale.Fit, modifier = Modifier.size((size.value * 0.54f).dp))
        else SubagentFace(node.slug ?: node.name, node.name, node.status == RunStatus.Running, size - 2.dp)
    }
}

@Composable
private fun statusColor(status: RunStatus): Color = when (status) {
    RunStatus.Running -> AllternitStatic.StatusInfo
    RunStatus.Done -> AllternitTheme.colors.textPrimary
    RunStatus.Failed -> AllternitStatic.StatusError
    RunStatus.Interrupted -> AllternitStatic.StatusWarning
    RunStatus.Queued, RunStatus.Stopped -> AllternitTheme.colors.textTertiary
}

@Composable
private fun StatusMark(status: RunStatus) {
    val tint = statusColor(status)
    if (status == RunStatus.Running) {
        CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = tint)
        return
    }
    val icon = when (status) {
        RunStatus.Done -> DesignR.drawable.ph_check_circle
        RunStatus.Failed -> DesignR.drawable.ph_warning_circle_fill
        RunStatus.Interrupted -> DesignR.drawable.ph_pause_circle
        RunStatus.Stopped -> DesignR.drawable.ph_stop_circle
        else -> DesignR.drawable.ph_circle_dashed
    }
    Icon(painterResource(icon), null, tint = tint, modifier = Modifier.size(16.dp))
}
