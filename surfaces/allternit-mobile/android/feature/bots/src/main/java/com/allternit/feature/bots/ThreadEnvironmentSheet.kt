package com.allternit.feature.bots

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.projects.ThreadEnvironment

/** True when the environment has skills, memory or connectors to show (iOS ThreadEnvironmentSheet.hasTools). */
internal fun threadEnvironmentHasTools(env: ThreadEnvironment): Boolean =
    !env.skills.isNullOrEmpty() || env.memory != null || !env.connectors.isNullOrEmpty()

/** "Runs on" detail (G8): skills, memory and connectors; a row with no data hides (iOS ThreadEnvironmentSheet). */
@Composable
internal fun ThreadEnvironmentSheet(environment: ThreadEnvironment, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    @Composable fun Section(title: String, content: @Composable () -> Unit) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(title, color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            content()
        }
    }
    @Composable fun Line(left: String, right: String? = null) {
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(left, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            if (right != null) Text(right, color = c.textSecondary, fontSize = 14.sp)
        }
    }
    LibrarySheet("Environment", "threadEnvironmentSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
            environment.runsOn?.let { on -> Section("Runs on") { Line(on.label, on.online?.let { if (it) "Online" else "Offline" }) } }
            environment.skills?.takeIf { it.isNotEmpty() }?.let { skills -> Section("Skills") { skills.forEach { Line(it.name) } } }
            environment.memory?.let { m -> Section("Memory") { Line(m.scope.replaceFirstChar { it.uppercase() }, m.count?.toString()) } }
            environment.connectors?.takeIf { it.isNotEmpty() }?.let { list ->
                Section("Connectors") { list.forEach { Line(it.name, if (it.connected) "Connected" else "Not connected") } }
            }
        }
    }
}

/** Number of tools in the environment: skills + memory + connectors + sandbox (web toolCount). */
private fun threadEnvironmentToolCount(env: ThreadEnvironment): Int =
    (env.skills?.size ?: 0) + (if (env.memory != null) 1 else 0) + (env.connectors?.size ?: 0) + (if (env.sandboxMode != null) 1 else 0)

/**
 * Bot thread Details (Shell IA D3): the controls the thread header used to carry. Same order as web
 * ThreadEnvironmentDetails + ThreadControls: Runs on, Tools with its list, then Resolve thread.
 * Purpose has no Android thread field, so it has no row here. Rows with no data hide; Resolve hides unless resolvable.
 */
@Composable
internal fun BotThreadDetailsSheet(
    environment: ThreadEnvironment?,
    resolvable: Boolean,
    acting: Boolean,
    onResolve: () -> Unit,
    onDismiss: () -> Unit,
    /** Shown only when the server sent one. */
    orderedBy: com.allternit.feature.projects.OrderedBy? = null,
) {
    val c = AllternitTheme.colors
    @Composable fun Row2(title: String, count: Int? = null, lines: List<Pair<String, String>> = emptyList(), detail: String? = null) {
        Column(Modifier.fillMaxWidth().heightIn(min = 44.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                if (count != null) Text(count.toString(), color = c.textTertiary, fontSize = 13.sp)
            }
            if (detail != null) Text(detail, color = c.textSecondary, fontSize = 13.sp)
            lines.forEach { (k, v) ->
                Text("$k  $v", color = c.textSecondary, fontSize = 13.sp)
            }
        }
    }
    LibrarySheet("Details", "botThreadDetailsSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
            orderedBy?.let { Row2("Ordered by", detail = it.text) }
            environment?.runsOn?.let { on ->
                Row2("Runs on", detail = on.label + (on.online?.let { if (it) " · Online" else " · Offline" } ?: ""))
            }
            environment?.takeIf { threadEnvironmentToolCount(it) > 0 }?.let { env ->
                val lines = buildList {
                    env.skills?.takeIf { it.isNotEmpty() }?.let { add("Skills" to it.joinToString(", ") { s -> s.name }) }
                    env.memory?.let { m -> add("Memory" to (m.scope + (m.count?.let { n -> " · $n notes" } ?: ""))) }
                    env.connectors?.takeIf { it.isNotEmpty() }?.let { add("Connectors" to it.joinToString(", ") { k -> k.name + if (k.connected) "" else " (not connected)" }) }
                    env.sandboxMode?.let { add("Sandbox" to it) }
                }
                Row2("Tools", count = threadEnvironmentToolCount(env), lines = lines)
            }
            if (resolvable) {
                Text(
                    "Resolve thread", color = if (acting) c.textTertiary else c.textPrimary, fontSize = 14.sp, textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp).fillMaxWidth().heightIn(min = 44.dp)
                        .clip(RoundedCornerShape(50)).background(c.fillNeutral).testTag("botThreadDetailsResolve")
                        .clickable(enabled = !acting, role = Role.Button) { onResolve() }
                        .padding(vertical = 12.dp),
                )
            }
        }
    }
}
