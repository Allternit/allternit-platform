package com.allternit.feature.chat

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import kotlinx.coroutines.launch
import kotlinx.serialization.json.*

internal data class SubscriptionState(
    val tool: String,
    val current: String,
    val names: List<String>,
    val paused: Boolean,
    val approaching: Boolean,
    val reset: String?,
    val saving: Boolean,
    val error: Boolean,
    val pick: (String) -> Unit,
)

internal val LocalThreadSubscriptions = compositionLocalOf<SubscriptionState?> { null }

@Composable
internal fun rememberSubscriptions(backend: ChatBackend, id: String?, busy: Boolean): SubscriptionState? {
    if (id == null || !id.startsWith("ses_") || busy) return null
    // The body lives in its own function: a labelled return out of the inline
    // key {} with a local suspend fun produced a class D8 can't dex (train 2053).
    return key(backend, id) { threadSubscriptions(backend, id) }
}

@Composable
private fun threadSubscriptions(backend: ChatBackend, id: String): SubscriptionState? {
    var view by remember { mutableStateOf<JsonObject?>(null) }
    var error by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val url = backend.v1("agent-sessions", id, "subscriptions")
    suspend fun load() {
        val result = ApiCall.execute(backend.authedHttp, backend.mcpJson,
            ApiCall.request("GET", url, null), JsonObject.serializer())
        view = (result as? ApiResult.Ok)?.value
    }
    LaunchedEffect(url) { load() }
    val data = view ?: return null
    val revision = data["revision"]?.jsonPrimitive?.contentOrNull ?: return null
    val tool = data["tool"]?.jsonPrimitive?.contentOrNull ?: return null
    val current = data["current"]?.jsonPrimitive?.contentOrNull ?: "Account"
    val paused = data["paused"]?.jsonPrimitive?.booleanOrNull == true
    val approaching = data["approaching"]?.jsonPrimitive?.booleanOrNull == true
    val reset = data["resetAt"]?.jsonPrimitive?.longOrNull?.let {
        java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(it))
    }
    val names = data["accounts"]?.jsonArray?.map { it.jsonPrimitive.content }?.filter { it != current }.orEmpty()
    if (names.isEmpty()) return null
    return SubscriptionState(tool, current, names, paused, approaching, reset, saving, error) { name ->
        if (!saving && name in names) {
            saving = true
            error = false
            scope.launch {
                try {
                    val body = buildJsonObject {
                        put("name", name)
                        put("revision", revision)
                        put("shareRecentText", true)
                    }
                    val result = ApiCall.execute(backend.authedHttp, backend.mcpJson,
                        ApiCall.request("POST", url, body.toString()), JsonObject.serializer())
                    error = result !is ApiResult.Ok
                    if (!error) load()
                } finally { saving = false }
            }
        }
    }
}

@Composable
fun SubscriptionChip() = SubscriptionChip(LocalThreadSubscriptions.current)

@Composable
internal fun SubscriptionChip(state: SubscriptionState?, notice: Boolean = false) {
    state ?: return
    var open by remember { mutableStateOf(false) }
    androidx.compose.foundation.layout.Box {
        TextButton(enabled = !state.saving, onClick = { open = true },
            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 6.dp)) {
            Text(when {
                state.saving -> "Switching…"
                notice -> "Switch account ▾"
                else -> state.current.take(10) + (if (state.current.length > 10) "…" else "") + " ▾"
            }, style = MaterialTheme.typography.labelSmall, maxLines = 1)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            Text(state.tool + " · This thread", modifier = Modifier.padding(12.dp), style = MaterialTheme.typography.labelSmall)
            Text("✓ " + state.current, modifier = Modifier.padding(horizontal = 12.dp))
            state.names.forEach { name ->
                DropdownMenuItem(text = { Text(name) }, onClick = { open = false; state.pick(name) })
            }
            Text("Shares recent messages and project access.", modifier = Modifier.padding(12.dp), style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
internal fun SubscriptionNotice(state: SubscriptionState?) {
    state ?: return
    if (state.error) Text("Could not switch. Check the login and try again.", color = MaterialTheme.colorScheme.error)
    if (!state.paused && !state.approaching) return
    Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceVariant) {
        Row(Modifier.padding(horizontal = 12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(if (state.paused) "Usage limit reached" else "Nearing usage limit", style = MaterialTheme.typography.labelMedium)
                state.reset?.let { Text("Resets at " + it, style = MaterialTheme.typography.bodySmall) }
            }
            if (state.paused && state.names.size == 1) {
                Button(enabled = !state.saving, onClick = { state.pick(state.names.first()) }) {
                    Text("Continue with " + state.names.first(), maxLines = 1)
                }
            } else SubscriptionChip(state, notice = true)
        }
    }
}
