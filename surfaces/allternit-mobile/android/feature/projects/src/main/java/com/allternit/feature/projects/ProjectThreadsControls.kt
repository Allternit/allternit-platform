package com.allternit.feature.projects

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.semantics.*
import com.allternit.core.api.launchDeleteBound as launch
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.allternit.feature.artifacts.*

/** Question-first rows use the existing shell's full-screen session navigation. Preferences are project-local. */
@Composable
internal fun ProjectThreadsControls(projectId: String, sessions: List<ProjectSession>, threads: List<ProjectThread>, files: List<ProjectFile>, nav: ProjectsNav) {
    val context = LocalContext.current
    val prefs = remember(projectId) { context.getSharedPreferences("project_threads_$projectId", 0) }
    var group by remember(projectId) { mutableStateOf(prefs.getString("group", "Status") ?: "Status") }
    var sort by remember(projectId) { mutableStateOf(prefs.getString("sort", "Last update") ?: "Last update") }
    var resolved by remember(projectId) { mutableStateOf(prefs.getBoolean("resolved", false)) }
    var artifacts by remember(projectId) { mutableStateOf(prefs.getBoolean("artifacts", true)) }
    var menu by remember { mutableStateOf(false) }
    var produced by remember(projectId) { mutableStateOf<List<kotlinx.serialization.json.JsonObject>>(emptyList()) }
    var artifactsError by remember { mutableStateOf<String?>(null) }
    var artifactsLoading by remember { mutableStateOf(false) }
    var artifactsReload by remember { mutableIntStateOf(0) }
    var artifactBody by remember { mutableStateOf<String?>(null) }
    var artifactTitle by remember { mutableStateOf("") }
    var artifactOpening by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(projectId, artifacts, artifactsReload) {
        if (!artifacts) return@LaunchedEffect
        artifactsLoading = true; artifactsError = null
        val r = ProjectRuntime.get("content-artifacts?project=${LibraryNet.escape(projectId)}&limit=50")
        if (r is com.allternit.core.api.ApiResult.Ok && r.value.obj?.get("artifacts") is kotlinx.serialization.json.JsonArray) {
            produced = r.value.listUnder("artifacts").filter { it.str("projectId") == projectId }
        } else artifactsError = if (r is com.allternit.core.api.ApiResult.Ok) "Update the runtime to show project artifacts." else r.friendly("load project artifacts")
        artifactsLoading = false
    }
    val seenKey = "artifacts.seen"
    var seen by remember(projectId) { mutableStateOf(prefs.getStringSet(seenKey, emptySet()).orEmpty().toSet()) }
    Box {
        TextButton(onClick = { menu = true }) { Text("Group: $group · Sort: $sort · Show") }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            listOf("Status", "Date", "Worker", "None").forEach { v -> DropdownMenuItem(text = { Text("Group · $v") }, onClick = { group = v; prefs.edit().putString("group", v).apply(); menu = false }) }
            listOf("Last update", "Date created", "Name").forEach { v -> DropdownMenuItem(text = { Text("Sort · $v") }, onClick = { sort = v; prefs.edit().putString("sort", v).apply(); menu = false }) }
            DropdownMenuItem(text = { Text("${if (artifacts) "✓ " else ""}Artifacts strip") }, onClick = { artifacts = !artifacts; prefs.edit().putBoolean("artifacts", artifacts).apply() })
            DropdownMenuItem(text = { Text("${if (resolved) "✓ " else ""}Resolved") }, onClick = { resolved = !resolved; prefs.edit().putBoolean("resolved", resolved).apply() })
        }
    }
    if (artifacts) {
        Text("Artifacts")
        if (artifactsLoading || artifactOpening) LibrarySpinner("Loading project artifacts")
        artifactsError?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }); TextButton(onClick = { artifactsReload++ }) { Text("Retry artifacts") } }
        if (!artifactsLoading && produced.isEmpty() && artifactsError == null) Text("No project artifacts yet.")
        produced.forEach { artifact ->
            val id = artifact.str("id") ?: return@forEach
            val mark = "$id:${artifact.str("version") ?: "1"}"
            TextButton(enabled = !artifactOpening, onClick = {
                artifactOpening = true
                scope.launch {
                    try {
                        val result = ProjectRuntime.get("content-artifacts/${LibraryNet.escape(id)}")
                        if (result is com.allternit.core.api.ApiResult.Ok) {
                            val record = result.value.obj.child("artifact")
                            if (record.str("projectId") == projectId && record.str("body") != null) {
                                artifactBody = record.str("body"); artifactTitle = record.str("title") ?: "Artifact"
                                seen = seen + mark; prefs.edit().putStringSet(seenKey, seen).apply()
                            } else artifactsError = "This artifact isn't readable in this project."
                        } else artifactsError = result.friendly("open project artifact")
                    } finally { artifactOpening = false }
                }
            }) { Text("${artifact.str("title") ?: "Artifact"}${if (mark !in seen) " · New" else ""}") }
        }
        if (files.isNotEmpty()) Text("Attached files · ${files.size}")
    }
    artifactBody?.let { body ->
        androidx.compose.ui.window.Dialog(onDismissRequest = { artifactBody = null }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(Modifier.fillMaxSize()) {
                Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
                    LibraryHeader(artifactTitle, subtitle = "Read-only project artifact", onBack = { artifactBody = null })
                    androidx.compose.foundation.text.selection.SelectionContainer { Text(body, modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp)) }
                }
            }
        }
    }
    val rows = threads.map { NativeProjectThreadRow(it.title, it.question ?: it.statusLine, if (it.waitingOnYou) "Waiting on you" else it.group, it.workerKind, it.at, it.createdAt, it.sessionId, "chat", it.needsApproval, !it.waitingOnYou && it.group in setOf("resolved", "done", "completed")) } +
        sessions.filter { session -> threads.none { it.sessionId == session.id } }.map { NativeProjectThreadRow(it.name.ifBlank { "Untitled" }, null, "Sessions", null, it.updatedAt, it.createdAt, it.id, it.originSurface, false, false) }
    val visible = rows.filter { resolved || !it.resolved }
    val ordered = when (sort) { "Name" -> visible.sortedBy { it.title.lowercase() }; "Date created" -> visible.sortedByDescending { it.created }; else -> visible.sortedByDescending { it.updated } }
    ordered.groupBy {
        when (group) {
            "Status" -> it.status
            "Worker" -> it.worker ?: "Unassigned"
            "Date" -> if (it.updated > 0) java.text.SimpleDateFormat("MMM d", java.util.Locale.getDefault()).format(java.util.Date(it.updated)) else "Date unavailable"
            else -> "Threads"
        }
    }.forEach { (heading, members) ->
        Text(heading)
        members.forEach { thread ->
            TextButton(enabled = thread.sessionId != null, onClick = { thread.sessionId?.let { nav.openSession(it, thread.mode) } }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                Column(Modifier.weight(1f)) {
                    Text((if (thread.approval) "Approval needed · " else "") + (thread.question?.takeIf { it.isNotBlank() } ?: thread.title))
                    if (!thread.question.isNullOrBlank()) Text(thread.title)
                    if (thread.updated > 0) Text(relativeTime(thread.updated))
                    if (sort == "Date created" && thread.created == 0L) Text("Creation date unavailable on this runtime")
                    if (thread.sessionId == null) Text("Session unavailable on this runtime")
                }
            }
        }
    }
}

private data class NativeProjectThreadRow(val title: String, val question: String?, val status: String, val worker: String?, val updated: Long, val created: Long, val sessionId: String?, val mode: String, val approval: Boolean, val resolved: Boolean)
