@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package com.allternit.feature.chat.runtimes

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.LocalMcpAppHost
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * Team board writes the owner makes with a tap (contract 4e), shared by the handoff strip, the Tasks screen and the
 * board card. Each returns null on success or a short plain message. Pause, Resume and Mark done are the owner's tap only:
 * the request carries the person's session, never a bot's.
 */
object TaskBoardActions {
    private fun esc(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    private suspend fun post(backend: ChatBackend, path: String, body: String?): String? =
        when (val r = backend.runtimeJson("POST", path, body)) {
            is RuntimeCall.Ok -> null
            RuntimeCall.NoComputer -> "Connect a computer to do that."
            is RuntimeCall.Http -> "That didn’t work. Try again."
            is RuntimeCall.Failed -> r.message
        }

    /** Pause chain / Resume: `POST /api/factory/tasks/chains/:chain/pause|resume`. */
    suspend fun setChainPaused(backend: ChatBackend, chainId: String, paused: Boolean): String? =
        post(backend, "api/factory/tasks/chains/${esc(chainId)}/${if (paused) "pause" else "resume"}", null)

    /** Review: Approve moves In review to Done (`move { column: "done" }`), Request changes sends it back to In progress with a note. */
    suspend fun move(backend: ChatBackend, nodeId: String, column: String, note: String? = null): String? =
        post(backend, "api/factory/tasks/nodes/${esc(nodeId)}/move", buildJsonObject {
            put("column", column)
            note?.let { put("note", it) }
        }.toString())
}

/**
 * One row per handoff under a vendor bot's runtime card: "Sent to Muse · Delivered", with "Open <peer> card" and, when the link
 * belongs to a chain, Pause chain / Resume chain. Rows come from the session's events (long poll, stopped when the card
 * leaves the screen). Only names and receipt states are drawn, as plain text: vendor text never reaches this strip.
 */
@Composable
internal fun RuntimeHandoffStrip(runtimeSessionId: String, backend: ChatBackend) {
    val c = AllternitTheme.colors
    val client = remember(backend) { RuntimeSessionsClient(backend) }
    val scope = rememberCoroutineScope()
    val host = LocalMcpAppHost.current
    val rows = remember(runtimeSessionId) { mutableStateListOf<RuntimeHandoff>() }
    val paused = remember(runtimeSessionId) { mutableStateListOf<String>() }
    var busyChain by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(runtimeSessionId) {
        var after = 0L
        var failures = 0
        while (isActive && failures < 3) {
            when (val r = client.events(runtimeSessionId, after, 25)) {
                is ApiResult.Ok -> {
                    failures = 0
                    after = maxOf(after, r.value.seq)
                    val fresh = r.value.items.mapNotNull { it.handoff }
                    if (fresh.isNotEmpty()) {
                        val merged = RuntimeHandoff.latest(rows.toList() + fresh)
                        rows.clear()
                        rows.addAll(merged)
                    }
                }
                else -> {
                    failures++
                    delay(2_000)
                }
            }
        }
    }

    if (rows.isEmpty() && error == null) return
    Column(Modifier.fillMaxWidth().padding(top = 6.dp).semantics { contentDescription = "Handoffs" }.testTag("runtimeHandoffStrip"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        rows.forEach { row ->
            val chain = row.traceId
            val isPaused = chain != null && chain in paused
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 8.dp).testTag("runtimeHandoff_${row.linkId}"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
                    Text(if (row.direction == "in") "←" else "→", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    Text(row.line, color = c.textPrimary, fontSize = 13.sp)
                }
                // Buttons side by side; they wrap to the next line only when one does not fit.
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    row.peerSessionId?.let { peer ->
                        StripButton("Open ${row.peerName} card", enabled = true) {
                            scope.launch {
                                error = null
                                val chat = (client.get(peer) as? ApiResult.Ok)?.value?.host?.sessionId?.takeIf { it.isNotBlank() }
                                val open = host?.onOpenSession
                                if (chat == null || open == null) error = "Couldn’t open that card." else open(chat)
                            }
                        }
                    }
                    if (chain != null) {
                        StripButton(if (isPaused) "Resume chain" else "Pause chain", enabled = busyChain != chain) {
                            scope.launch {
                                busyChain = chain
                                error = null
                                val failed = TaskBoardActions.setChainPaused(backend, chain, paused = !isPaused)
                                if (failed == null) { if (isPaused) paused.remove(chain) else paused.add(chain) }
                                else error = if (isPaused) "Couldn’t resume the chain. Try again." else "Couldn’t pause the chain. Try again."
                                busyChain = null
                            }
                        }
                    }
                }
            }
        }
        error?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 12.dp)) }
    }
}

@Composable
private fun StripButton(title: String, enabled: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.heightIn(min = 44.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, color = if (enabled) c.textPrimary else c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
}
