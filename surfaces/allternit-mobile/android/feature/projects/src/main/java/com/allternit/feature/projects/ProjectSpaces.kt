package com.allternit.feature.projects

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.HoldButton
import com.allternit.feature.artifacts.*
import kotlinx.serialization.json.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Account shelves are cloud-owned; placement alone crosses the selected-runtime proxy. */
internal class ProjectSpacesState(
    val accountKey: String?,
    initialSelection: String = "private",
    private val request: suspend (String, String, JsonElement?, Boolean) -> ApiResult<JsonElement> = { method, path, body, runtime ->
        if (runtime) WorkspaceRuntime.send(method, path, body) else LibraryNet.cloud(method, path, body)
    },
    private val currentAccount: () -> String? = { WorkspaceRuntime.accountKey },
    private val persist: (String) -> Unit = {},
) {
    private val boundary = SpaceLoadBoundary(accountKey)
    var revision by mutableLongStateOf(0L); private set
    private val gate = Mutex()
    var spaces by mutableStateOf<List<JsonObject>>(emptyList()); private set
    var items by mutableStateOf<Map<String, List<JsonObject>>>(emptyMap()); private set
    private var chosen by mutableStateOf(initialSelection)
    var selected: String
        get() = chosen
        set(value) { chosen = value; persist(value) }
    var folder by mutableStateOf<String?>(null)
    var busy by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    var ready by mutableStateOf(false); private set
    val placedIds get() = items.filterKeys { it != "private" }.values.flatten().filter { it.str("type") == "project" }.mapNotNull { it.str("id") }.toSet()
    val selectedIds get() = items[selected].orEmpty().filter { it.str("type") == "project" }.mapNotNull { it.str("id") }.toSet()
    fun contains(p: LibraryProject) = if (!ready) selected == "private" else if (selected == "private") p.canonicalProjectId !in placedIds else p.canonicalProjectId in selectedIds

    fun invalidate(message: String? = null) {
        boundary.invalidate(); revision++
        spaces = emptyList(); items = emptyMap(); ready = false; error = message
    }
    fun summary(id: String?): JsonObject? = if (id == null || busy || !ready || error != null || accountKey == null || accountKey != currentAccount()) null
        else items[selected].orEmpty().firstOrNull { it.str("id") == id }
    suspend fun load() = gate.withLock { loadUnlocked() }
    private suspend fun loadUnlocked() {
        invalidate()
        val ticket = boundary.ticket()
        if (!boundary.accepts(ticket, currentAccount())) return
        busy = true; error = null; ready = false
        try {
            val response = request("GET", "spaces", null, false)
            if (!boundary.accepts(ticket, currentAccount())) return
            if (response !is ApiResult.Ok) { error = response.friendly("load Spaces"); return }
            val array = response.value.obj?.get("spaces") as? JsonArray
            if (array == null) { error = "Update the cloud service to use Spaces."; return }
            val fetched = array.mapNotNull { it.obj }
            val map = mutableMapOf<String, List<JsonObject>>()
            for (space in fetched) {
                val id = space.str("id") ?: continue
                val r = request("GET", "spaces/${LibraryNet.escape(id)}/items", null, false)
                if (!boundary.accepts(ticket, currentAccount())) return
                if (r !is ApiResult.Ok || r.value.obj?.get("items") !is JsonArray) {
                    error = if (r is ApiResult.Ok) "Couldn't read this shelf. Retry." else r.friendly("load a space shelf")
                    // Do not classify a failed team shelf as private. Keep the existing local flat list visible.
                    return
                }
                map[id] = r.value.listUnder("items")
            }
            spaces = fetched; items = map; ready = true
            if (spaces.none { it.str("id") == selected }) { selected = "private"; folder = null }
        } finally { busy = false }
    }
    suspend fun change(method: String, path: String, body: JsonElement? = null, runtime: Boolean = false): Boolean {
        if (busy || accountKey == null || accountKey != currentAccount()) return false
        return gate.withLock {
            if (accountKey != currentAccount()) return@withLock false
            invalidate()
            val ticket = boundary.ticket()
            busy = true; error = null
            try {
                val r = request(method, path, body, runtime)
                if (!boundary.accepts(ticket, currentAccount())) return@withLock false
                if (r is ApiResult.Ok) {
                    val savedId = r.value.obj?.str("id")
                    if (method == "POST" && path == "spaces" && savedId != null) selected = savedId
                    loadUnlocked()
                    // The mutation succeeded even when refreshing its shelf fails.
                    // Close the editor; Retry refresh must never POST another Space.
                    accountKey == currentAccount()
                } else { invalidate(r.friendly("update this space")); false }
            } finally { busy = false }
        }
    }
}

@Composable
internal fun ProjectSpaceShelves(state: ProjectSpacesState, projects: List<LibraryProject>, onReload: () -> Unit, launch: (suspend () -> Unit) -> Unit) {
    var identityEditor by remember(state) { mutableStateOf(false) }
    var createIdentity by remember(state) { mutableStateOf(false) }
    var manage by remember(state, WorkspaceRuntime.accountKey) { mutableStateOf(false) }
    var summaryId by remember(state, state.selected, WorkspaceRuntime.accountKey) { mutableStateOf<String?>(null) }
    LaunchedEffect(state.revision, state.error, state.selected, WorkspaceRuntime.accountKey) { summaryId = null }
    val summary = state.summary(summaryId)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Spaces · Beta")
        Row {
            TextButton(enabled = state.ready && !state.busy, onClick = { createIdentity = true; identityEditor = true }) { Text("Create workspace") }
            if (state.spaces.firstOrNull { it.str("id") == state.selected }.str("role") == "owner") TextButton(enabled = state.ready && !state.busy, onClick = { createIdentity = false; identityEditor = true }) { Text("Edit workspace") }
        }
        if (!state.ready && state.error != null) Text(if (state.selected == "private") "Spaces unavailable · showing your local Projects." else "This workspace is unavailable. Retry or choose Private from the workspace menu.")
        if (state.busy) LibrarySpinner("Loading Spaces")
        state.error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }); TextButton(enabled = !state.busy, onClick = onReload) { Text("Retry Spaces") } }
        // Wrap on narrow phones instead of adding a rail tab.
        state.spaces.chunked(2).forEach { row -> Row { row.forEach { space ->
            TextButton(enabled = !state.busy, onClick = { state.selected = space.str("id") ?: "private"; state.folder = null }, modifier = Modifier.weight(1f)) { Text("${if (state.selected == space.str("id")) "✓ " else ""}${space.str("name") ?: "Private"}") }
        } } }
        TextButton(onClick = { manage = true }) { Text("Manage spaces · Beta") }
        if (state.ready) {
            val items = state.items[state.selected].orEmpty()
            TextButton(onClick = { state.folder = null }) { Text("All items") }
            items.filter { it.str("type") == "folder" }.forEach { item -> TextButton(onClick = { state.folder = item.str("id") }) { Text("Folder · ${item.str("title") ?: item.str("name") ?: "Folder"}") } }
            items.filter { item -> item.str("type") != "folder" && (state.folder == null || item.str("folder_id") == state.folder) && projects.none { it.canonicalProjectId == item.str("id") } }.forEach { item ->
                TextButton(onClick = { summaryId = item.str("id") }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text("${item.str("title") ?: "Item"} · shared summary") }
            }
            if (items.isEmpty() && state.selected != "private") Text("No shared items yet. Move a project here from its menu.")
        }
    }
    if (identityEditor) WorkspaceIdentityEditor(state, if (createIdentity) null else state.spaces.firstOrNull { it.str("id") == state.selected }, onClose = { identityEditor = false }, onSaved = { identityEditor = false })
    if (manage) SpaceManager(state, onBack = { manage = false }, onIdentity = { target -> manage = false; createIdentity = target == null; identityEditor = true }, launch = launch)
    summary?.let { item -> AlertDialog(onDismissRequest = { summaryId = null }, title = { Text(item.str("title") ?: "Shared item") }, text = {
        Column { Text(item.str("description") ?: "Read-only summary"); item.str("instructions")?.let { Text(it) }; Text("Team membership shares this summary. Owner-only threads and files are not accessible here.") }
    }, confirmButton = { TextButton(onClick = { summaryId = null }) { Text("Done") } }) }
}

@Composable
private fun SpaceManager(state: ProjectSpacesState, onBack: () -> Unit, onIdentity: (JsonObject?) -> Unit, launch: (suspend () -> Unit) -> Unit) {
    var email by remember { mutableStateOf("") }
    var memberRole by remember { mutableStateOf("member") }
    var folderName by remember { mutableStateOf("") }
    val space = state.spaces.firstOrNull { it.str("id") == state.selected }
    val owner = space.str("role") == "owner"
    val id = LibraryNet.escape(state.selected)
    androidx.compose.ui.window.Dialog(onDismissRequest = onBack, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
                LibraryHeader("Spaces · Beta", onBack = onBack)
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text("Existing accounts only. This does not send email invitations.")
                    state.error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
                    if (state.busy) LibrarySpinner("Updating Spaces")
                    TextButton(enabled = state.ready && !state.busy, onClick = { onIdentity(null) }) { Text("New Space") }
                    if (state.selected != "private") {
                        Text(space.str("name") ?: "Team space")
                        if (owner) {
                            TextButton(enabled = state.ready && !state.busy, onClick = { onIdentity(space) }) { Text("Edit this Space") }
                            LibraryField("Existing account email", email, "Email", "spaceMemberEmail") { email = it }
                            PillRow(listOf("member", "owner"), memberRole, { it.replaceFirstChar { c -> c.uppercase() } }, { "spaceRole$it" }) { memberRole = it }
                            TextButton(enabled = !state.busy && email.isNotBlank(), onClick = { launch { state.change("POST", "spaces/$id/members", buildJsonObject { put("email", email.trim()); put("role", memberRole) }) } }) { Text("Add or update existing member") }
                        }
                        space.list("members").forEach { member ->
                            Text("${member.str("name") ?: member.str("email") ?: "Member"} · ${member.str("role") ?: "member"}")
                            if (owner && member.str("role") != "owner" && member.str("user_id") != null) HoldButton("Hold to remove member · can't undo", "spaceMemberRemove", enabled = !state.busy, danger = true) { launch { state.change("DELETE", "spaces/$id/members/${LibraryNet.escape(member.str("user_id")!!)}") } }
                        }
                        if (owner) HoldButton("Hold to delete space", "spaceDelete", enabled = !state.busy, danger = true) { launch { state.change("DELETE", "spaces/$id") } }
                    }
                    LibraryField("New folder", folderName, "Folder name", "spaceFolderName") { folderName = it }
                    TextButton(enabled = !state.busy && folderName.isNotBlank(), onClick = { launch { state.change("POST", "spaces/$id/folders", buildJsonObject { put("name", folderName.trim()) }) } }) { Text("Create folder") }
                    state.items[state.selected].orEmpty().filter { it.str("type") == "artifact" }.forEach { artifact ->
                        val aid = artifact.str("id") ?: return@forEach
                        Text(artifact.str("title") ?: "Artifact")
                        TextButton(enabled = !state.busy, onClick = { launch { state.change("PUT", "artifacts/${LibraryNet.escape(aid)}/space", buildJsonObject { put("space_id", state.selected); put("folder_id", JsonNull) }) } }) { Text("Keep loose in this shelf") }
                        state.items[state.selected].orEmpty().filter { it.str("type") == "folder" }.forEach { folder ->
                            TextButton(enabled = !state.busy, onClick = { launch { state.change("PUT", "artifacts/${LibraryNet.escape(aid)}/space", buildJsonObject { put("space_id", state.selected); put("folder_id", folder.str("id")) }) } }) { Text("Move to ${folder.str("title") ?: folder.str("name") ?: "folder"}") }
                        }
                    }
                    state.items[state.selected].orEmpty().filter { it.str("type") == "folder" }.forEach { folder ->
                        val fid = folder.str("id") ?: return@forEach
                        var title by remember(fid) { mutableStateOf(folder.str("title") ?: folder.str("name") ?: "Folder") }
                        LibraryField("Folder", title, "Name", "spaceFolder$fid") { title = it }
                        TextButton(enabled = !state.busy && title.isNotBlank(), onClick = { launch { state.change("PATCH", "spaces/$id/folders/${LibraryNet.escape(fid)}", buildJsonObject { put("name", title.trim()) }) } }) { Text("Rename folder") }
                        HoldButton("Hold to ungroup folder", "spaceFolderRemove$fid", enabled = !state.busy, danger = true) { launch { state.change("DELETE", "spaces/$id/folders/${LibraryNet.escape(fid)}") } }
                    }
                }
                DeleteUndoHost(Modifier.padding(12.dp))
            }
        }
    }
}

@Composable
internal fun SpacePlacementControls(state: ProjectSpacesState, project: LibraryProject, launch: (suspend () -> Unit) -> Unit) {
    Text("Move to space · Beta")
    state.spaces.forEach { space ->
        val id = space.str("id") ?: return@forEach
        val placement = ProjectPlacementTarget.forProject(project)
        TextButton(enabled = !state.busy, onClick = { launch { state.change("PUT", "projects/${LibraryNet.escape(placement.projectId)}/space", buildJsonObject { put("space_id", id) }, runtime = placement.runtime) } }) { Text(space.str("name") ?: "Private") }
    }
    state.error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
}
