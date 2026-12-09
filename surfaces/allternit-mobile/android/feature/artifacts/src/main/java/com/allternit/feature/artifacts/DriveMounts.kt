package com.allternit.feature.artifacts

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.HoldButton
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.*

/** Native virtual location; never treated as an Android/Files engine path. */
data class DriveLocation(val id: String, val name: String, val readOnly: Boolean, val status: String) {
    companion object {
        fun from(o: JsonObject): DriveLocation? = o.str("id")?.takeIf { o.bool("read_only") == true || o.str("access") == "read" }?.let { DriveLocation(it, o.str("name") ?: o.str("label") ?: "Drive", true, o.str("status") ?: "unknown") }
    }
}

@Composable
fun DriveMountEntry(targetKind: String = "library", targetId: String = "library", runtimeId: String? = null, initialMountId: String? = null, label: String = "Drive · read-only folders") {
    var open by remember(targetKind, targetId) { mutableStateOf(false) }
    TextButton(onClick = { open = true }) { Text(label) }
    if (open) androidx.compose.ui.window.Dialog(onDismissRequest = { open = false }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
        androidx.compose.material3.Surface(Modifier.fillMaxSize()) { DriveMountScreen(targetKind, targetId, onBack = { open = false }, runtimeId = runtimeId, initialMountId = initialMountId) }
    }
}

/** Source content is inspected one chosen file at a time. Mount references are not pasted into a model prompt. */
@Composable
fun DriveMountScreen(targetKind: String = "library", targetId: String = "library", onBack: () -> Unit, onAttach: ((String, ByteArray) -> Unit)? = null, runtimeId: String? = null, initialMountId: String? = null) {
    key(WorkspaceRuntime.accountKey, runtimeId, WorkspaceRuntime.selection, targetKind, targetId) { DriveMountContent(targetKind, targetId, onBack, onAttach, runtimeId, initialMountId) }
}

@Composable
private fun DriveMountContent(targetKind: String, targetId: String, onBack: () -> Unit, onAttach: ((String, ByteArray) -> Unit)?, runtimeId: String?, initialMountId: String?) {
    suspend fun driveCall(method: String, path: String, body: JsonElement? = null) = WorkspaceRuntime.onRuntime(runtimeId, method, path, body)
    var sources by remember { mutableStateOf<List<JsonObject>>(emptyList()) }
    var mounts by remember { mutableStateOf<List<JsonObject>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    var pickerConfigured by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<JsonObject?>(null) }
    var files by remember { mutableStateOf<List<JsonObject>>(emptyList()) }
    var query by remember { mutableStateOf("") }
    var text by remember { mutableStateOf<String?>(null) }
    var attachable by remember { mutableStateOf(false) }
    var fileName by remember { mutableStateOf("Drive file") }
    var offset by remember { mutableIntStateOf(0) }
    var total by remember { mutableIntStateOf(0) }
    val scope = rememberCoroutineScope()
    val path = "drive/mounts"
    LaunchedEffect(targetKind, targetId, runtimeId, WorkspaceRuntime.selection, reload) {
        loading = true; error = null
        val source = driveCall("GET", "drive/sources")
        val mounted = driveCall("GET", "$path?target_kind=${LibraryNet.escape(targetKind)}" + (if (targetKind == "computer" && targetId == "selected") "" else "&target_id=${LibraryNet.escape(targetId)}"))
        val config = driveCall("GET", "drive/google/config")
        pickerConfigured = (config as? ApiResult.Ok)?.value.obj.bool("configured") == true
        val sourceList = (source as? ApiResult.Ok)?.value as? JsonArray
        if (sourceList != null) sources = sourceList.mapNotNull { it.obj }
        else { sources = emptyList(); error = if (source is ApiResult.Ok) "Unsupported Drive source response. Update the runtime." else source.friendly("load Drive sources") }
        if (mounted is ApiResult.Ok && mounted.value.obj?.get("mounts") is JsonArray) mounts = mounted.value.listUnder("mounts")
        else { mounts = emptyList(); error = if (mounted is ApiResult.Ok) "Unsupported Drive mount response. Update the runtime." else mounted.friendly("load Drive mounts") }
        loading = false
    }
    fun run(action: suspend () -> Unit) {
        if (busy) return
        busy = true; error = null
        scope.launch { try { action() } finally { busy = false } }
    }
    fun browse(mount: JsonObject, search: Boolean = false, pageOffset: Int = 0) = run {
        val id = mount.str("id") ?: return@run
        val result = if (search) driveCall("POST", "$path/${LibraryNet.escape(id)}/search", buildJsonObject { put("query", query.take(500)); put("limit", 50) })
        else driveCall("GET", "$path/${LibraryNet.escape(id)}/files?limit=100&offset=$pageOffset")
        if (result is ApiResult.Ok) {
            selected = mount; text = null; offset = pageOffset
            files = result.value.listUnder("files")
            total = result.value.obj.num("total")?.toInt() ?: files.size
        } else error = result.friendly("browse Drive")
    }
    LaunchedEffect(mounts, initialMountId) {
        if (initialMountId != null && selected == null) mounts.firstOrNull { it.str("id") == initialMountId }?.let { browse(it) }
    }
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        LibraryHeader("Drive", subtitle = "Selected computer · read only", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (targetKind == "session") Text("Mount for this chat only. The runtime must verify the current stored session; an older runtime may refuse this target. Other chats receive no grant.")
            Text("Files stay on their owner computer. Search/read may send chosen content into a session and its model provider. No whole-folder text is pasted into chat.")
            Text(if (!pickerConfigured) "Google Picker isn't configured. Use Drive for desktop on your paired Mac/Windows computer, or export files and use the existing Upload/Files attachment action." else "This runtime reports Picker configuration. Native sign-in/import is unavailable in this app; use a local mounted folder or upload exported files.")
            Text("Google Docs/Sheets/Slides pointer files are metadata. Export to Markdown, plain text, CSV, PDF or DOCX and save that readable file into the folder or upload it.")
            if (loading || busy) LibrarySpinner(if (busy) "Updating Drive" else "Loading Drive")
            error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }); TextButton(enabled = !busy, onClick = { reload++ }) { Text("Retry") } }
            notice?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
            if (!loading && sources.isEmpty() && error == null) Text("No readable Drive sources on the selected computer. Open Drive for desktop there, make files available offline, then Retry. Linux: upload readable exports.")
            sources.forEach { source ->
                Text("${source.str("label") ?: "Drive"} · ${source.str("status") ?: "unknown"}")
                source.str("error")?.let { Text(it) }
                // The path is supplied by the owner runtime. No Android or server path is guessed.
                TextButton(enabled = !busy && !loading && source.str("kind") == "gdrive_local" && source.str("id") != null && source.str("path") != null && (targetKind != "computer" || source.str("computer_id") != null), onClick = { run {
                    val r = driveCall("POST", path, buildJsonObject {
                        put("source_id", source.str("id")); put("path", source.str("path")); put("access", "read")
                        putJsonArray("targets") { add(buildJsonObject { put("kind", targetKind); put("id", if (targetKind == "computer" && targetId == "selected") source.str("computer_id") else targetId) }) }
                    })
                    if (r is ApiResult.Ok) { notice = "Mounted read-only for $targetKind."; reload++ } else error = r.friendly("mount Drive")
                } }) { Text("Mount for $targetKind") }
            }
            mounts.forEach { mount ->
                val descriptor = DriveLocation.from(mount) ?: return@forEach
                Text("${descriptor.name} · ${descriptor.status} · Read only")
                TextButton(enabled = !busy && !loading, onClick = { browse(mount) }) { Text("Browse files") }
                HoldButton("Hold to unmount", "driveUnmount${descriptor.id}", danger = true, enabled = !busy) { run {
                    val r = driveCall("DELETE", "$path/${LibraryNet.escape(descriptor.id)}")
                    if (r is ApiResult.Ok) { selected = null; files = emptyList(); text = null; reload++ } else error = r.friendly("unmount Drive")
                } }
            }
            if (!loading && mounts.isEmpty() && error == null) Text("No mounts for this $targetKind.")
            selected?.let { mount ->
                Text("${mount.str("label") ?: "Drive"} files")
                LibraryField("Search this mount", query, "File name or text", "driveSearch") { query = it }
                TextButton(enabled = !busy && query.isNotBlank(), onClick = { browse(mount, search = true) }) { Text("Search") }
                files.forEach { file ->
                    TextButton(enabled = !busy && file.str("file_id") != null, onClick = { run {
                        text = null; attachable = false
                        val r = driveCall("GET", "$path/${LibraryNet.escape(mount.str("id")!!)}/files/${LibraryNet.escape(file.str("file_id")!!)}/text")
                        if (r is ApiResult.Ok) {
                            fileName = r.value.obj.str("name") ?: "Drive file"
                            attachable = com.allternit.feature.chat.DriveCitationVerifier.isDocumentText(fileName, r.value.obj.str("mime").orEmpty(), r.value.obj.str("text").orEmpty())
                            text = "${r.value.obj.str("name") ?: "File"}\n${r.value.obj.str("text") ?: "Readable content unavailable."}${if (r.value.obj.bool("truncated") == true) "\nPreview truncated." else ""}"
                        } else error = r.friendly("read Drive file")
                    } }) { Text(file.str("name") ?: "File") }
                }
                if (files.isEmpty() && !busy) Text("No readable files found. Indexing may still be in progress.")
                if (offset + files.size < total) TextButton(enabled = !busy, onClick = { browse(mount, pageOffset = offset + 100) }) { Text("Next files") }
                if (offset > 0) TextButton(enabled = !busy, onClick = { browse(mount, pageOffset = (offset - 100).coerceAtLeast(0)) }) { Text("Previous files") }
                text?.let { preview ->
                    Text(preview)
                    if (onAttach != null) TextButton(enabled = attachable && !busy, onClick = { onAttach("$fileName.txt", ("Drive readable preview · ${mount.str("label") ?: "mounted folder"}\n" + preview).toByteArray(Charsets.UTF_8)) }) { Text("Attach this readable preview") }
                }
            }
        }
    }
}
