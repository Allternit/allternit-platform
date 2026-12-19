package com.allternit.feature.artifacts

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.*
import java.time.Instant
import java.util.UUID

private suspend fun catalogRequest(path: String, body: JsonObject? = null): JsonObject {
    val target = LibraryNet.config.cloudBaseUrl.newBuilder().encodedPath("/api/v1/apps/$path").query(null).build()
    val request = ApiCall.request(if (body == null) "GET" else "POST", target, body?.toString())
    val call = if (body == null) request else request.newBuilder().header("Idempotency-Key", UUID.randomUUID().toString()).build()
    return when (val response = ApiCall.executeJson(LibraryNet.okHttp, call)) {
        is ApiResult.Ok -> requireNotNull(response.value.obj)
        else -> error("Catalog unavailable")
    }
}

private suspend fun install(entry: JsonObject): String {
    val release = requireNotNull(entry.child("release"))
    val consent = requireNotNull(entry.child("consent"))
    val body = buildJsonObject {
        put("consent", buildJsonObject {
            put("tier", release.getValue("tier"))
            put("release", release.getValue("version"))
            put("capabilities", consent.getValue("capabilities"))
            put("text_version", consent.getValue("text_version"))
            put("accepted_at", Instant.now().toString())
        })
    }
    val slug = LibraryNet.escape(requireNotNull(entry.str("slug")))
    return requireNotNull(catalogRequest("catalog/$slug/install", body).str("job_id"))
}

@Composable
internal fun CatalogShelf(open: (AppShelfRow) -> Unit, refreshShelf: () -> Unit) {
    val scope = rememberCoroutineScope()
    val colors = AllternitTheme.colors
    var attempt by remember { mutableIntStateOf(0) }
    var entries by remember { mutableStateOf<List<JsonObject>?>(null) }
    var review by remember { mutableStateOf<JsonObject?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val jobs = remember { mutableStateMapOf<String, String>() }
    fun runAction(action: suspend () -> Unit) {
        if (busy) return
        busy = true
        scope.launch {
            try { action() }
            catch (e: CancellationException) { throw e }
            catch (_: Exception) { failure = "Couldn’t finish. Retry to check the latest status." }
            finally { busy = false }
        }
    }
    LaunchedEffect(attempt) {
        failure = null
        try {
            val rows = catalogRequest("catalog").list("items")
            entries = rows
            jobs.clear()
            for (entry in rows) {
                val slug = entry.str("slug") ?: continue
                entry.child("installed").child("install_job").str("id")?.let { jobs[slug] = it }
            }
        } catch (e: CancellationException) { throw e }
        catch (_: Exception) { failure = "Allternit apps aren’t available right now." }
    }
    Column(Modifier.fillMaxWidth()) {
        Text("Allternit apps", color = colors.textSecondary)
        failure?.let {
            Text(it, color = colors.textSecondary)
            TextButton(onClick = { attempt++ }) { Text("Retry") }
        }
        if (entries == null && failure == null) CircularProgressIndicator(Modifier.size(22.dp))
        if (entries?.isEmpty() == true) Text("No apps available yet.", color = colors.textSecondary)
        for (entry in entries.orEmpty()) {
            val slug = entry.str("slug") ?: continue
            val copy = entry.child("installed").str("artifact_id")
            val job = jobs[slug]
            key(slug) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(entry.str("name") ?: slug, color = colors.textPrimary)
                        Text(entry.str("blurb").orEmpty(), color = colors.textSecondary)
                    }
                    if (job != null) {
                        CircularProgressIndicator(Modifier.size(22.dp))
                        val path = "install-jobs/" + LibraryNet.escape(job)
                        LaunchedEffect(job) {
                            try {
                                while (jobs[slug] == job) {
                                    when (catalogRequest(path).str("state")) {
                                        "queued", "copying" -> delay(1000)
                                        "ready", "canceled" -> {
                                            jobs.remove(slug)
                                            refreshShelf()
                                            attempt++
                                            break
                                        }
                                        else -> error("Installation failed")
                                    }
                                }
                            } catch (e: CancellationException) { throw e }
                            catch (_: Exception) {
                                jobs.remove(slug)
                                failure = "Couldn’t complete the install. Retry to refresh."
                            }
                        }
                        TextButton(enabled = !busy, onClick = { runAction {
                            catalogRequest("$path/cancel", buildJsonObject {})
                            jobs.remove(slug)
                            attempt++
                        } }) { Text("Cancel") }
                    } else if (copy != null) {
                        TextButton(enabled = !busy, onClick = { runAction {
                            open(loadAppShelf().getOrThrow().first { it.ref == copy && it.slug.isNotEmpty() })
                        } }) { Text("Open") }
                    } else {
                        TextButton(enabled = !busy && entry.child("release") != null, onClick = { runAction {
                            val item = catalogRequest("catalog/" + LibraryNet.escape(slug))
                            require(item.child("consent")?.get("lines") is JsonArray && item.child("release") != null)
                            review = item
                        } }) { Text("Add") }
                    }
                }
            }
        }
    }
    review?.let { item ->
        AlertDialog(onDismissRequest = { review = null }, title = { Text(item.str("name").orEmpty()) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(item.str("blurb").orEmpty())
                    Text("Version " + item.child("release").str("version") + " · " + item.child("release").str("tier"))
                    item.child("consent").list("lines").forEach { Text(it.str("text").orEmpty()) }
                }
            },
            dismissButton = { TextButton(onClick = { review = null }) { Text("Not now") } },
            confirmButton = { TextButton(enabled = !busy, onClick = {
                review = null
                runAction { jobs[requireNotNull(item.str("slug"))] = install(item) }
            }) { Text("Allow and add") } })
    }
}
