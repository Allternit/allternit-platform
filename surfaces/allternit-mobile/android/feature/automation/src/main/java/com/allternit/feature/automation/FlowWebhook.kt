package com.allternit.feature.automation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.bots.CreatedWebhook
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * The address that starts a saved task: its webhook is made with `automation_id` in place of a bot (contract 2.2). The
 * server then writes the trigger into the task, which is a new version, so the task is read again before the next save.
 */
@Composable
internal fun WebhookPart(store: AutomationStore, state: EditorState) {
    val source = state.def.start.str("source")
    if (state.def.start.str("kind") != "event" || (source != "webhook" && source != "github")) return
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    val taskId = state.def.id
    val triggerId = state.def.start.str("triggerId")
    var hook by remember(taskId) { mutableStateOf<CreatedWebhook?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(triggerId) {
        if (triggerId == null || hook != null) return@LaunchedEffect
        (LibraryNet.get("webhook-triggers") as? ApiResult.Ok)?.value.obj.list("triggers").firstOrNull { it.str("id") == triggerId }
            ?.let { hook = CreatedWebhook(triggerId, it.str("public_url"), null, it.str("name").orEmpty(), "") }
    }
    /** Also the way to try again: a webhook that is there only gets the address it misses. */
    fun make() {
        busy = true
        error = null
        scope.launch {
            var made = hook
            if (made == null) {
                val body = buildJsonObject {
                    put("name", state.def.name); put("source", if (source == "github") "github" else "custom"); put("automation_id", taskId)
                    put("execution_mode", "REQUIRE_APPROVAL"); put("verify", if (source == "github") "github" else "allternit")
                }
                when (val r = LibraryNet.send("POST", "webhook-triggers", body)) {
                    is ApiResult.Ok -> r.value.obj.let { o ->
                        val t = o.child("trigger")
                        t.str("id")?.let { made = CreatedWebhook(it, t.str("public_url"), o.str("secret"), state.def.name, "") }
                    }
                    is ApiResult.HttpError -> error = r.message ?: "The address couldn't be made. Try again."
                    else -> error = "Your computer didn't answer. Close this and open it again to see if the address was made."
                }
                hook = made
                if (made != null) state.reload()
            }
            val m = made
            if (m != null && m.address == null) {
                when (val r = BotsApi.createWebhookAddress(store.api.backend.relay, m, "")) {
                    is BotsResult.Ok -> hook = m.copy(address = r.value)
                    is BotsResult.Failed -> error = r.message
                }
            }
            busy = false
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FieldLabel("Address that starts it")
        val h = hook
        when {
            store.flows.place != FlowPlace.Computer -> Text("Connect your computer to get the address.", color = c.textSecondary, fontSize = 13.sp)
            taskId.isEmpty() || state.changed -> Text("Save first, then get the address here.", color = c.textSecondary, fontSize = 13.sp)
            else -> {
                if (source == "github" && h == null) Text("GitHub needs an address to call. If this computer already gets this repository's events, you don't need another.", color = c.textSecondary, fontSize = 13.sp)
                h?.address?.let { CopyLine("Address", it) { clipboard.setText(AnnotatedString(it)) } }
                h?.secret?.let {
                    CopyLine("Secret, shown only now", it) { clipboard.setText(AnnotatedString(it)) }
                    Text(
                        if (source == "github") "In the repository on GitHub, open Settings, Webhooks, Add webhook. Paste both and pick application/json." else "The sender signs what it sends with this secret.",
                        color = c.textSecondary, fontSize = 13.sp,
                    )
                }
                error?.let { NoticeLine(it) }
                if (h?.address == null) Row { FootButton(if (busy) "Getting it…" else "Get the address", "automationWebhookMake", filled = false, enabled = !busy) { make() } }
            }
        }
    }
}

@Composable
private fun CopyLine(label: String, value: String, onCopy: () -> Unit) {
    val c = AllternitTheme.colors
    Column {
        Text(label, color = c.textSecondary, fontSize = 12.sp)
        SelectionContainer { Text(value, color = c.textPrimary, fontSize = 14.sp) }
        ActionLink("Copy", "automationCopy_$label", onClick = onCopy)
    }
}
