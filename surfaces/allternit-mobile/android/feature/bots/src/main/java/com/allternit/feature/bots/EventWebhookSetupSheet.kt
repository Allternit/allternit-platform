package com.allternit.feature.bots

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import kotlinx.coroutines.launch

/**
 * Setup for an event routine's webhook (web WebhookSetup, Webhooks.tsx:292): creates the ROUTINE trigger for this bot + event,
 * then shows the address and the secret (shown once) with copy buttons and the sender's steps.
 */
@Composable
internal fun EventWebhookSetupSheet(bot: BotRecord, event: String, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    val github = event.startsWith("pull_request")
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var made by remember { mutableStateOf<CreatedWebhook?>(null) }
    var addrBusy by remember { mutableStateOf(false) }
    var addrError by remember { mutableStateOf<String?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current
    val relay = remember { com.allternit.feature.chat.RuntimeRelay(com.allternit.feature.artifacts.LibraryNet.okHttp, com.allternit.feature.artifacts.LibraryNet.config, context) }
    fun makeAddress(hook: CreatedWebhook) {
        addrBusy = true; addrError = null
        scope.launch {
            when (val r = BotsApi.createWebhookAddress(relay, hook, bot.id)) {
                is BotsResult.Ok -> made = hook.copy(address = r.value)
                is BotsResult.Failed -> addrError = r.message
            }
            addrBusy = false
        }
    }
    var copied by remember { mutableStateOf<String?>(null) }
    val steps = if (github) listOf(
        "Open the repo’s Settings → Webhooks → Add webhook",
        "Paste the address",
        "Paste the secret, content type application/json",
        "Pick ‘Pull requests’ events and save",
    ) else listOf(
        "POST JSON to the address, with the event name in an “event” field",
        "Sign the exact body with the secret (X-Allternit-Signature, hex HMAC-SHA256)",
        "Send one event to check it",
    )
    LibrarySheet(title = "Set up webhook", testTag = "eventWebhookSetupSheet", onDismiss = onDismiss, leading = LibrarySheetAction(if (made == null) "Cancel" else "Done", onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(eventRoutineLabel(event), color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            val m = made
            if (m == null) {
                Text("This makes a ${if (github) "GitHub " else ""}webhook for ${bot.displayName}. When it fires, the routine runs.", color = c.textSecondary, fontSize = 14.sp)
                error?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("eventWebhookError")) }
                Text(if (busy) "Setting up…" else "Create webhook", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable(enabled = !busy) {
                        busy = true; error = null
                        scope.launch {
                            when (val r = BotsApi.createRoutineWebhook("${if (github) "GitHub" else "Webhook"} → ${bot.displayName}", if (github) "github" else "custom", event, bot.id)) {
                                is BotsResult.Ok -> { made = r.value; if (r.value.address == null) makeAddress(r.value) }
                                is BotsResult.Failed -> error = r.message
                            }
                            busy = false
                        }
                    }.padding(horizontal = 16.dp, vertical = 12.dp).testTag("eventWebhookCreate"))
            } else {
                CopyRow("Address", m.address, if (addrBusy) "Making a public address…" else "No public address yet.", "addr", copied) { copied = "addr"; it?.let { v -> clipboard.setText(AnnotatedString(v)) } }
                if (m.address == null && !addrBusy) {
                    addrError?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("eventWebhookAddressError")) }
                    Text("Retry", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable { makeAddress(m) }.padding(horizontal = 16.dp, vertical = 12.dp).testTag("eventWebhookAddressRetry"))
                }
                CopyRow("Secret (shown once)", m.secret, "The sender makes the secret for this webhook.", "secret", copied) { copied = "secret"; it?.let { v -> clipboard.setText(AnnotatedString(v)) } }
                steps.forEachIndexed { i, t ->
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("${i + 1}.", color = c.textTertiary, fontSize = 14.sp)
                        Text(t, color = c.textPrimary, fontSize = 14.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun CopyRow(label: String, value: String?, missing: String, key: String, copied: String?, onCopy: (String?) -> Unit) {
    val c = AllternitTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        if (value == null) Text(missing, color = c.textSecondary, fontSize = 13.sp)
        else Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(value, color = c.textPrimary, fontSize = 12.sp, fontFamily = FontFamily.Monospace, maxLines = 2, modifier = Modifier.weight(1f))
            Text(if (copied == key) "Copied" else "Copy", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clickable { onCopy(value) }.padding(start = 12.dp).testTag("eventWebhookCopy$key"))
        }
    }
}
