package com.allternit.feature.projects

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiResult
import com.allternit.feature.artifacts.*
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.*

/** No metadata PATCH fallback: membership must be atomic and owner-authorized. */
internal object ProjectMembershipClient {
    private fun route(projectId: String) = "projects/${LibraryNet.escape(projectId)}/sessions"
    suspend fun list(projectId: String): Result<List<ProjectSession>> {
        val response = ProjectRuntime.get(route(projectId))
        if (response !is ApiResult.Ok) return failure(response)
        return Result.success(response.value.listUnder("sessions").mapNotNull { row ->
            val id = row.str("sessionId") ?: row.str("id") ?: return@mapNotNull null
            val meta = row.child("metadata")
            ProjectSession(id, row.str("name") ?: "Session", parseTime(row.str("updatedAt") ?: row.str("updated_at")),
                projectId, meta.str("workspaceId"), row.str("originSurface") ?: meta.str("originSurface") ?: "chat", row.str("threadId"), parseTime(row.str("createdAt") ?: row.str("created_at")))
        })
    }
    suspend fun attach(projectId: String, session: ProjectSession): Result<Unit> {
        val result = ProjectRuntime.send("POST", "${route(projectId)}/${LibraryNet.escape(session.id)}/attach", buildJsonObject {
            put("expectedProjectId", session.projectId?.let { JsonPrimitive(it) } ?: JsonNull)
        })
        if (result !is ApiResult.Ok) return failure(result)
        val payload = result.value.obj
        if (payload.str("projectId") != projectId || payload.str("sessionId") != session.id || payload.str("threadId").isNullOrBlank()) {
            return Result.failure(IllegalStateException("The membership response was incomplete. Refresh sessions before trying again."))
        }
        return Result.success(Unit)
    }
    suspend fun detach(projectId: String, session: ProjectSession): Result<Unit> {
        val result = ProjectRuntime.send("DELETE", "${route(projectId)}/${LibraryNet.escape(session.id)}")
        return if (result is ApiResult.Ok) Result.success(Unit) else failure(result)
    }
    private fun <T> failure(response: ApiResult<*>): Result<T> = Result.failure(IllegalStateException(
        when ((response as? ApiResult.HttpError)?.status) {
            409 -> "The session is running or its project changed. Refresh and retry after the turn ends."
            401, 403 -> "Sign in with the account that owns this project and session."
            404 -> "Update your computer to manage project sessions."
            else -> "Could not change or load membership. Check your connection and retry."
        }
    ))
}

@Composable
internal fun ProjectMembershipPanel(projectId: String, nav: ProjectsNav) {
    val scope = rememberCoroutineScope()
    var members by remember(projectId) { mutableStateOf<List<ProjectSession>>(emptyList()) }
    var candidates by remember(projectId) { mutableStateOf<List<ProjectSession>?>(null) }
    var selected by remember { mutableStateOf<ProjectSession?>(null) }
    var removing by remember { mutableStateOf<ProjectSession?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    suspend fun refresh() {
        ProjectMembershipClient.list(projectId).onSuccess { members = it; error = null }.onFailure { error = it.message }
    }
    LaunchedEffect(projectId) { busy = true; refresh(); busy = false }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Project sessions")
        if (busy) CircularProgressIndicator()
        error?.let { Text(it) }
        members.forEach { session ->
            Row(Modifier.fillMaxWidth()) {
                TextButton(onClick = { nav.openSession(session.id, session.originSurface) }, modifier = Modifier.weight(1f)) { Text(session.name.ifBlank { "Session" }) }
                TextButton(onClick = { removing = session }, enabled = !busy) { Text("Detach") }
            }
        }
        TextButton(enabled = !busy, onClick = {
            scope.launch {
                busy = true
                val result = ProjectRuntime.get("agent-sessions")
                if (result is ApiResult.Ok) {
                    candidates = result.value.listUnder("sessions").mapNotNull { row ->
                        val id = row.str("id") ?: return@mapNotNull null
                        if (members.any { it.id == id }) return@mapNotNull null
                        val meta = row.child("metadata")
                        if (meta.str("projectRole") == "coordinator" || meta.bool("ephemeral") == true) return@mapNotNull null
                        ProjectSession(id, row.str("name") ?: "Session", 0,
                            row.str("projectId") ?: row.str("project_id") ?: meta.str("projectId") ?: meta.str("project_id"),
                            meta.str("workspaceId"), meta.str("originSurface") ?: row.str("originSurface") ?: "chat")
                    }
                } else error = "Could not load existing sessions. Check the connection and retry."
                busy = false
            }
        }) { Text("Attach existing session") }
        TextButton(enabled = !busy, onClick = { scope.launch { busy = true; refresh(); busy = false } }) { Text("Refresh sessions") }
        candidates?.let { rows ->
            Text("Attachment changes context on subsequent turns. History, model and computer folder stay intact.")
            if (rows.isEmpty()) Text("No other sessions available")
            rows.forEach { row ->
                TextButton(enabled = !busy, onClick = { selected = row }) { Text("${row.name} · ${if (row.projectId == null) "Unattached" else "In another project"}") }
            }
            TextButton(onClick = { candidates = null }) { Text("Close session picker") }
        }
    }
    selected?.let { session ->
        AlertDialog(onDismissRequest = { if (!busy) selected = null },
            title = { Text(if (session.projectId == null) "Attach session?" else "Move session to this project?") },
            text = { Text("This changes project membership only. A running turn must finish first.") },
            confirmButton = { TextButton(enabled = !busy, onClick = { scope.launch {
                busy = true
                ProjectMembershipClient.attach(projectId, session).onSuccess { candidates = null; refresh() }.onFailure { error = it.message }
                selected = null; busy = false
            } }) { Text("Attach") } },
            dismissButton = { TextButton(enabled = !busy, onClick = { selected = null }) { Text("Cancel") } })
    }
    removing?.let { session ->
        AlertDialog(onDismissRequest = { if (!busy) removing = null }, title = { Text("Detach session?") },
            text = { Text("History, files and the session remain available.") },
            confirmButton = { com.allternit.core.design.HoldDeleteButton( enabled = !busy, onClick = { scope.launch {
                busy = true
                ProjectMembershipClient.detach(projectId, session).onSuccess { refresh() }.onFailure { error = it.message }
                removing = null; busy = false
            } }) { Text("Detach membership") } },
            dismissButton = { TextButton(enabled = !busy, onClick = { removing = null }) { Text("Cancel") } })
    }
}
