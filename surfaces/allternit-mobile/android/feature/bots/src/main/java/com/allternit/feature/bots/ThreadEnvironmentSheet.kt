package com.allternit.feature.bots

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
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
