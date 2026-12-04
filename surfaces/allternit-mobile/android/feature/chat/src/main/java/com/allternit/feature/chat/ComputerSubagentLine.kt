package com.allternit.feature.chat

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PolishHaptic
import com.allternit.core.design.R as DesignR
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull

/*
 * Agents wall, Android step A3 (iOS ACIComputerSubagentLine + ToolCallRecord.isComputerSubagent; PLAN pick P9).
 * The computer variant of the chat's subagent row: "Ada · Reminders (computer)", a live status, and Open. When the child
 * finished it also offers "Message from Ada (computer) ›", which expands to the report back.
 *
 * feature:computer depends on this module, not the other way round, so the live status comes through
 * [ComputerSubagents.source], which the shell fills with the Computers module's agents hub.
 */

/** What the Agents store knows about one child run, in plain values (null fields mean unknown). */
data class ComputerSubagentInfo(
    val agentName: String?,
    val app: String?,
    /** working | needs_you | paused | stopped | done | failed; null when only a `computer.subtask` event has been seen. */
    val status: String?,
    val step: String?,
    val stepCount: Int,
    val stopReason: String?,
    /** started | step | finished from `computer.subtask`, or null. */
    val subtaskPhase: String?,
    val goal: String?,
    val message: String?,
)

/** The Computers module's side of the chat line. Reads are Compose state, so a status change recomposes the line. */
interface ComputerSubagentSource {
    /** A line appeared: connect to the agents stream (counted; the last release disconnects). */
    fun retain(backend: ChatBackend)
    fun release()
    fun info(runId: String): ComputerSubagentInfo?
    /** Open: switch to Computers and scroll to that agent's tile. */
    fun open(runId: String)
}

object ComputerSubagents {
    @Volatile var source: ComputerSubagentSource? = null
}

private val COMPUTER_MEMBERS = setOf("runsubtask", "runskill", "runparallel")

/**
 * The computer toolset's `run_subtask` / `run_skill` / `run_parallel` (the member is the tool's own name or rides in
 * `input.action`). Drawn as a computer subagent line, not folded into "Used N tools".
 */
val ToolCallRecord.isComputerSubagent: Boolean
    get() {
        val n = ToolDescriber.normalized(toolName)
        if (COMPUTER_MEMBERS.any { n.endsWith(it) }) return true
        val action = ToolDescriber.normalized(input?.str("action") ?: input?.str("member") ?: "")
        return n.contains("computer") && action in COMPUTER_MEMBERS
    }

/** The result JSON; also reads a `content[0].text` wrapper (the MCP result shape). */
private val ToolCallRecord.outputJson: JsonObject?
    get() {
        fun parse(t: String): JsonObject? = runCatching { Json.parseToJsonElement(t) }.getOrNull() as? JsonObject
        val o = output?.let(::parse) ?: return null
        if (o.str("run_id") != null) return o
        val inner = ((o["content"] as? JsonArray)?.firstOrNull() as? JsonObject)?.str("text")?.let(::parse)
        return inner ?: o
    }

/**
 * The CHILD's own run id (`sess_9:t1a2b3c4`), from the tool RESULT. Never the input's `run_id`: that is the parent
 * (the gizzi session). Null until the result arrives.
 */
val ToolCallRecord.computerRunId: String?
    get() = listOf(outputJson?.str("run_id"), outputJson?.str("child_run_id")).firstOrNull { !it.isNullOrEmpty() }

private val ToolCallRecord.computerOutputStatus: String? get() = outputJson?.str("status")

/** The child's report back, when the result has one. */
private val ToolCallRecord.computerOutputMessage: String? get() = outputJson?.let { it.str("message") ?: it.str("summary") }

private enum class SubStatus(val word: String) { Working("Working"), NeedsYou("Needs you"), Paused("Paused"), Stopped("Stopped"), Done("Done"), Failed("Failed"), Unknown("Unknown") }

private fun subStatusOf(raw: String?) = when (raw) {
    "working" -> SubStatus.Working
    "needs_you" -> SubStatus.NeedsYou
    "paused" -> SubStatus.Paused
    "stopped" -> SubStatus.Stopped
    "done" -> SubStatus.Done
    "failed" -> SubStatus.Failed
    else -> SubStatus.Unknown
}

@Composable
internal fun ComputerSubagentLine(call: ToolCallRecord, streaming: Boolean, backend: ChatBackend?) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val source = ComputerSubagents.source
    DisposableEffect(source, backend) {
        if (source != null && backend != null) source.retain(backend)
        onDispose { if (source != null && backend != null) source.release() }
    }
    var messageOpen by remember { mutableStateOf(false) }

    val runId = call.computerRunId
    val info = runId?.let { source?.info(it) }
    val bot = info?.agentName?.takeIf { it.isNotEmpty() } ?: (call.input?.str("agent_name") ?: call.input?.str("bot")).orEmpty()
    val app = info?.app?.takeIf { it.isNotEmpty() } ?: call.input?.str("app").orEmpty()
    val title = listOf(bot.ifEmpty { "Computer agent" }, app).filter { it.isNotEmpty() }.joinToString(" · ") + " (computer)"

    val outStatus = call.computerOutputStatus
    val status = when {
        info?.status != null -> subStatusOf(info.status)
        info?.subtaskPhase != null ->
            if (info.subtaskPhase == "finished") (if (call.state == ToolState.Failed || outStatus == "failed") SubStatus.Failed else SubStatus.Done) else SubStatus.Working
        else -> when (call.state) {
            ToolState.Running -> if (streaming) SubStatus.Working else SubStatus.Stopped
            ToolState.Failed -> SubStatus.Failed
            ToolState.Done -> if (outStatus == "failed") SubStatus.Failed else if (outStatus == "escalated") SubStatus.NeedsYou else SubStatus.Done
        }
    }
    val statusColor = when (status) {
        SubStatus.Working -> AllternitStatic.StatusSuccess
        SubStatus.NeedsYou, SubStatus.Paused -> AllternitStatic.StatusWarning
        SubStatus.Failed -> AllternitStatic.StatusError
        else -> c.textTertiary
    }
    val stepLine = if (info?.status != null) {
        val n = if (info.stepCount > 0) "Step ${info.stepCount} · " else ""
        if (status == SubStatus.Stopped) n + (if (info.stopReason == "idle") "Stopped after sitting idle" else "Stopped by you")
        else {
            val fallback = when {
                status == SubStatus.Done -> "Finished"
                status == SubStatus.Failed -> "Could not finish"
                info.stepCount > 0 -> "Working"
                else -> "Starting"
            }
            n + (info.step?.takeIf { it.isNotEmpty() } ?: fallback)
        }
    } else {
        val goal = (info?.goal ?: call.input?.str("goal")).orEmpty().trim()
        if (goal.isNotEmpty()) goal.take(90) else if (status == SubStatus.Working) "Starting" else status.word
    }
    val message = listOf(info?.message, call.computerOutputMessage).firstNotNullOfOrNull { it?.trim()?.takeIf { t -> t.isNotEmpty() } }

    Column(Modifier.padding(start = 6.dp).testTag("computerSubagentLine"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.size(18.dp).clip(CircleShape).background(c.textPrimary), contentAlignment = Alignment.Center) {
                Text((bot.ifEmpty { "C" }).take(1).uppercase(), color = c.bgPrimary, fontSize = 10.sp, fontWeight = FontWeight.SemiBold)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(title, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(stepLine, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Row(Modifier.semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Box(Modifier.size(7.dp).clip(CircleShape).background(statusColor))
                Text(status.word, color = c.textSecondary, fontSize = 11.sp, softWrap = false)
            }
            if (runId != null) {
                Box(
                    Modifier.heightIn(min = 44.dp).widthIn(min = 44.dp)
                        .clickable(role = Role.Button, onClickLabel = "Open $title") {
                            PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                            ComputerSubagents.source?.open(runId)
                        }.testTag("computerSubagentOpen"),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.heightIn(min = 32.dp).clip(CircleShape).background(c.fillNeutral).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                        Text("Open", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    }
                }
            }
        }
        if ((status == SubStatus.Done || status == SubStatus.Failed) && message != null) {
            val who = bot.ifEmpty { "the agent" }
            Row(
                Modifier.heightIn(min = 32.dp).clickable(role = Role.Button, onClickLabel = if (messageOpen) "Hide the message" else "Show the message") { messageOpen = !messageOpen }
                    .semantics { stateDescription = if (messageOpen) "Open" else "Closed" }.testTag("computerSubagentMessage"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text("Message from $who (computer)", color = c.textSecondary, fontSize = 12.sp)
                Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(10.dp).rotate(if (messageOpen) 90f else 0f))
            }
            AnimatedVisibility(messageOpen) {
                Text(
                    message, color = c.textPrimary, fontSize = 13.sp,
                    modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 8.dp),
                )
            }
        }
    }
}
