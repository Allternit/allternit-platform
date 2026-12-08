package com.allternit.feature.artifacts

import android.os.SystemClock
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
import com.allternit.core.api.DeletionReceipts
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.HoldButton
import kotlinx.coroutines.delay
import com.allternit.core.api.launchDeleteBound as launch

@Composable
fun DeleteUndoHost(modifier: Modifier = Modifier) {
    val items by DeletionReceipts.pending.collectAsState()
    val deleting by DeletionReceipts.deleting.collectAsState()
    var now by remember { mutableStateOf(SystemClock.elapsedRealtime()) }
    LaunchedEffect(items) {
        while (items.isNotEmpty()) {
            now = SystemClock.elapsedRealtime()
            items.filter { !it.restoring && it.error == null && it.deadline <= now }.forEach { DeletionReceipts.dismiss(it.token) }
            delay(250)
        }
    }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (deleting > 0) androidx.compose.material3.Surface { Text("Deleting…", modifier = Modifier.padding(12.dp).semantics { liveRegion = LiveRegionMode.Polite }) }
        items.filter { it.restoring || it.error != null || it.deadline > now }.forEach { item ->
            androidx.compose.material3.Surface(tonalElevation = 6.dp) {
                Column(Modifier.padding(12.dp).semantics { liveRegion = LiveRegionMode.Polite }) {
                    Text(if (item.restoring) "Restoring ${item.receipt.name}…" else "Deleted ${item.receipt.name}")
                    item.error?.let { Text(it, color = AllternitTheme.colors.textPrimary) }
                    Row {
                        TextButton(enabled = !item.restoring, onClick = { DeletionReceipts.restore(item.token) }) {
                            Text(if (item.error != null) "Retry restore" else "Undo · ${((item.deadline - now).coerceAtLeast(0) + 999) / 1000}s")
                        }
                        TextButton(enabled = !item.restoring, onClick = { DeletionReceipts.dismiss(item.token) }) { Text("Dismiss") }
                    }
                }
            }
        }
    }
}

@Composable
fun RecentlyDeletedScreen(onBack: () -> Unit) {
    key(WorkspaceRuntime.accountKey, WorkspaceRuntime.selection) { RecentlyDeletedContent(onBack) }
}

@Composable
private fun RecentlyDeletedContent(onBack: () -> Unit) {
    var items by remember { mutableStateOf<List<kotlinx.serialization.json.JsonObject>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var warnings by remember { mutableStateOf<List<String>>(emptyList()) }
    var complete by remember { mutableStateOf(false) }
    var cursor by remember { mutableStateOf<String?>(null) }
    var next by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val revision by DeletionReceipts.revision.collectAsState()
    LaunchedEffect(reload, cursor, revision) {
        loading = true; error = null; complete = false
        when (val r = WorkspaceRuntime.send("GET", "trash" + (cursor?.let { "?cursor=${LibraryNet.escape(it)}" } ?: ""))) {
            is ApiResult.Ok -> {
                val o = r.value.obj
                val page = o?.get("items") as? kotlinx.serialization.json.JsonArray
                if (page == null) error = "This runtime cannot list Recently deleted. Update it and retry."
                else {
                    items = if (cursor == null) page.mapNotNull { it.obj } else (items + page.mapNotNull { it.obj }).distinctBy { it.str("kind") to it.str("id") }
                    next = o.str("next_cursor")
                    val coverage = o.child("coverage")
                    complete = coverage.bool("local") == true && coverage.bool("cloud_spaces") == true
                    warnings = (o?.get("warnings") as? kotlinx.serialization.json.JsonArray).orEmpty().mapNotNull { (it as? kotlinx.serialization.json.JsonPrimitive)?.content }
                    if (!complete && warnings.isEmpty()) warnings = listOf("Some trash sources are unavailable. Empty is disabled; available items can still be restored.")
                }
            }
            else -> error = r.friendly("load Recently deleted")
        }
        loading = false
    }
    fun mutate(method: String, path: String) {
        if (busy) return
        busy = true; error = null
        scope.launch {
            try {
                val r = WorkspaceRuntime.send(method, path)
                if (r is ApiResult.Ok) { cursor = null; reload++; DeletionReceipts.changed() } else { error = r.friendly("change Recently deleted"); complete = false }
            } finally { busy = false }
        }
    }
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        LibraryHeader("Recently deleted", subtitle = "Server trash · retained for up to 30 days", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (loading) LibrarySpinner("Loading Recently deleted")
            error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }); TextButton(onClick = { cursor = null; reload++ }, enabled = !busy) { Text("Retry") } }
            warnings.forEach { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
            if (!loading && error == null && items.isEmpty()) Text(if (complete) "Nothing recently deleted." else "No items from the available sources.")
            items.forEach { item ->
                val id = item.str("id"); val kind = item.str("kind")
                if (id != null && kind != null) {
                    val path = "trash/${LibraryNet.escape(kind)}/${LibraryNet.escape(id)}"
                    Text(item.str("name") ?: kind)
                    Text("$kind · Purges ${item.str("purge_at") ?: "after 30 days"}")
                    TextButton(enabled = !busy, onClick = { mutate("POST", "$path/restore") }) { Text("Restore") }
                    HoldButton("Hold to delete now · can't undo", "trashPurge_$kind$id", danger = true, enabled = !busy) { mutate("DELETE", path) }
                }
            }
            next?.let { n -> TextButton(onClick = { cursor = n }, enabled = !busy && !loading) { Text("Load more") } }
            HoldButton(if (busy) "Updating…" else "Hold to empty · can't undo", "trashEmpty", danger = true, enabled = complete && warnings.isEmpty() && !busy && !loading && error == null && items.isNotEmpty()) { mutate("DELETE", "trash") }
        }
    }
}
