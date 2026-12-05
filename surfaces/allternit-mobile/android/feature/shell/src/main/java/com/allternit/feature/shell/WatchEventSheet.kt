@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.allternit.feature.shell

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.material3.CircularProgressIndicator
import com.allternit.feature.artifacts.ALLTERNIT_EVENT_SOURCE
import com.allternit.feature.artifacts.EventTemplate
import com.allternit.feature.artifacts.historyWords
import com.allternit.feature.artifacts.mcpEventTitle
import com.allternit.feature.artifacts.parseWatchHistory
import com.allternit.feature.artifacts.prefillFor
import com.allternit.feature.artifacts.reauthUrl
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryNet
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

internal data class Pick(val id: String, val label: String)

private fun items(e: JsonElement, key: String, label: (JsonObject) -> String?, id: (JsonObject) -> String?): List<Pick> =
    (((e as? JsonObject)?.get(key) as? JsonArray) ?: (e as? JsonArray)).orEmpty().mapNotNull { it as? JsonObject }
        .mapNotNull { o -> id(o)?.let { Pick(it, label(o) ?: it) } }

private fun JsonObject.s(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull

/** One of the two M8 choices. [enabled] is false for "While this chat is open" when no chat is open. */
internal data class WatchChoice(val delivery: String, val label: String, val reason: String, val enabled: Boolean)

/** M8 A: two choices with their reasons; with no chat, the first greys out and says why (web WatchSheet). */
internal fun watchChoices(hasChat: Boolean): List<WatchChoice> = listOf(
    WatchChoice("poll", "While this chat is open", if (hasChat) "Stops when you close the chat." else "No chat is open. Open a chat to watch only while it is open.", hasChat),
    WatchChoice("webhook", "Even when the chat is closed", "The app calls Allternit (a webhook), so the watch keeps going with no chat open. Needs an app that offers webhooks.", true),
)

/** The delivery the sheet starts with: while the chat is open when there is a chat, else the webhook. */
internal fun defaultDelivery(hasChat: Boolean) = if (hasChat) "poll" else "webhook"

/** The POST body of `mcp/watches`: a webhook watch carries the bot it wakes (none = "Just notify me"); a template adds its filter, digest and instruction. */
internal fun watchBody(server: String, event: String, sessionId: String?, delivery: String, botId: String?, template: EventTemplate?): JsonObject = buildJsonObject {
    put("server", server); put("event", event); put("session_id", sessionId ?: ""); put("delivery", delivery)
    if (delivery == "webhook" && !botId.isNullOrEmpty()) put("bot_id", botId)
    if (template != null) {
        put("when", template.whenJson)
        template.digestWindowSeconds?.let { put("digestWindowSeconds", it) }
        if (template.instruction.isNotEmpty()) put("instruction", template.instruction)
    }
}

/** "Wake <bot>" / "Just notify me" labels of the "When it fires" select. */
internal fun fireOptions(bots: List<Pick>): List<Pair<String?, String>> = listOf<Pair<String?, String>>(null to "Just notify me") + bots.map { it.id to "Wake ${it.label}" }

private enum class Stage { Apps, Events, Configure }

@Composable
private fun Spinner(c: com.allternit.core.design.AllternitColorScheme) = CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.textSecondary)

/**
 * "Watch an app event" (iOS McpWatchAppEventSheet; MCP Events M8 = A). Pick an app, then one of its events, then two choices
 * with reasons: while this chat is open, or even when it is closed ("Just notify me" or "Wake <bot>"). With no chat the first
 * choice greys out. A lapsed sign-in shows Sign in again. After it starts, the last five history lines show.
 * [template] opens it prefilled (Use template from the Events list); nothing starts until the person taps Start watching.
 */
@Composable
internal fun WatchEventSheet(sessionId: String?, onDismiss: () -> Unit, template: EventTemplate? = null) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val uriHandler = androidx.compose.ui.platform.LocalUriHandler.current
    val hasChat = sessionId != null
    var connectors by remember { mutableStateOf<List<Pick>>(emptyList()) }
    var bots by remember { mutableStateOf<List<Pick>>(emptyList()) }
    var picked by remember { mutableStateOf<Pick?>(null) }
    var event by remember { mutableStateOf<Pick?>(null) }
    var events by remember { mutableStateOf<List<Pick>>(emptyList()) }
    var stage by remember { mutableStateOf(Stage.Apps) }
    var loading by remember { mutableStateOf(true) }
    var needsSignIn by remember { mutableStateOf(false) }
    var delivery by remember { mutableStateOf(defaultDelivery(hasChat)) }
    var botId by remember { mutableStateOf<String?>(null) }
    var starting by remember { mutableStateOf(false) }
    var signingIn by remember { mutableStateOf(false) }
    var started by remember { mutableStateOf(false) }
    var history by remember { mutableStateOf<List<Pair<String, String>>?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    fun checkSignIn(connector: String, eventsJson: JsonElement?) {
        val err = ((eventsJson as? JsonObject)?.get("error") as? JsonObject)?.get("needsReauth")?.let { (it as? JsonPrimitive)?.contentOrNull == "true" } ?: false
        needsSignIn = err
    }
    LaunchedEffect(Unit) {
        (LibraryNet.get("mcp/connectors") as? ApiResult.Ok)?.let { r -> connectors = items(r.value, "connectors", { it.s("name") }, { it.s("id") }) }
        (LibraryNet.get("agents") as? ApiResult.Ok)?.let { r -> bots = items(r.value, "agents", { it.s("name") }, { it.s("id") }) }
        val t = template
        if (t != null) {
            // Use template: the app and event are filled in; a "wake" template starts on the first bot, a "watch" on notify.
            val id = if (t.connector == ALLTERNIT_EVENT_SOURCE) ALLTERNIT_EVENT_SOURCE else connectors.firstOrNull { it.id.equals(t.connector, true) || it.label.equals(t.connector, true) }?.id
            if (id != null) {
                picked = Pick(id, if (id == ALLTERNIT_EVENT_SOURCE) "Allternit" else connectors.first { it.id == id }.label)
                event = Pick(t.event, t.title); stage = Stage.Configure
                if (prefillFor(t).wakeBot) { delivery = "webhook"; botId = bots.firstOrNull()?.id }
                if (id != ALLTERNIT_EVENT_SOURCE) checkSignIn(id, (LibraryNet.get("mcp/connectors/${LibraryNet.escape(id)}/events") as? ApiResult.Ok)?.value)
            }
        }
        loading = false
    }
    fun signInAgain() {
        val p = picked ?: return
        scope.launch {
            signingIn = true; message = null
            val r = LibraryNet.send("POST", "mcp/connectors/${LibraryNet.escape(p.id)}/events/reauth")
            if (r is ApiResult.Ok) {
                val url = reauthUrl(r.value)
                if (url != null) { runCatching { uriHandler.openUri(url) }; message = "Finish signing in in the page that opened, then come back." }
                else { needsSignIn = false; message = "Signed in to ${p.label} again." }
            } else message = "Couldn\u2019t sign in to ${p.label}. Try again."
            signingIn = false
        }
    }
    fun start() {
        val p = picked ?: return; val e = event ?: return
        scope.launch {
            starting = true; message = null
            val r = LibraryNet.send("POST", "mcp/watches", watchBody(p.id, e.id, sessionId, delivery, botId, template))
            if (r is ApiResult.Ok) {
                started = true
                val wid = (r.value as? JsonObject)?.let { it.s("watch_id") ?: it.s("watchId") }
                history = null
                if (wid != null) history = historyWords(parseWatchHistory((LibraryNet.get("mcp/watches/${LibraryNet.escape(wid)}/history") as? ApiResult.Ok)?.value))
                else history = emptyList()
            } else message = "Couldn\u2019t start this watch. Try again."
            starting = false
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("Watch an app event", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(bottom = 8.dp))
            if (loading && stage == Stage.Apps) Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { Spinner(c); Text("Loading events\u2026", color = c.textSecondary, fontSize = 14.sp) }
            when (stage) {
                Stage.Apps -> if (!loading) {
                    if (connectors.isEmpty()) Text("No connected apps.", color = c.textSecondary, fontSize = 14.sp)
                    connectors.forEach { k ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) {
                            picked = k; loading = true; message = null; stage = Stage.Events
                            scope.launch {
                                val r = (LibraryNet.get("mcp/connectors/${LibraryNet.escape(k.id)}/events") as? ApiResult.Ok)?.value
                                if (r != null) { events = items(r, "events", { it.s("title") ?: mcpEventTitle(it.s("name") ?: "") }, { it.s("name") }); checkSignIn(k.id, r) }
                                loading = false
                            }
                        }, verticalAlignment = Alignment.CenterVertically) {
                            Text(k.label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                            Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textSecondary, modifier = Modifier.size(12.dp))
                        }
                    }
                }
                Stage.Events -> {
                    Text(picked?.label.orEmpty(), color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    if (needsSignIn) SignInNote(picked?.label.orEmpty(), signingIn) { signInAgain() }
                    if (loading) Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { Spinner(c); Text("Loading events\u2026", color = c.textSecondary, fontSize = 14.sp) }
                    else if (events.isEmpty()) Text("This app offers no events.", color = c.textSecondary, fontSize = 14.sp)
                    events.forEach { e ->
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, enabled = !needsSignIn) { event = e; stage = Stage.Configure }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Icon(painterResource(DesignR.drawable.ph_broadcast), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
                            Text(mcpEventTitle(e.label).takeIf { e.label == e.id } ?: e.label, color = if (needsSignIn) c.textTertiary else c.textPrimary, fontSize = 15.sp)
                        }
                    }
                }
                Stage.Configure -> {
                    Text("${picked?.label.orEmpty()} \u00b7 ${event?.label?.let { if (it == event?.id) mcpEventTitle(it) else it }.orEmpty()}", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    if (needsSignIn) SignInNote(picked?.label.orEmpty(), signingIn) { signInAgain() }
                    Text("Keep watching", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
                    watchChoices(hasChat).forEach { ch ->
                        val on = delivery == ch.delivery
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.RadioButton, enabled = ch.enabled && !started) { delivery = ch.delivery }.padding(vertical = 4.dp), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Box(Modifier.padding(top = 3.dp).size(18.dp).clip(CircleShape).border(1.5.dp, if (ch.enabled) c.textPrimary else c.textTertiary, CircleShape), contentAlignment = Alignment.Center) { if (on) Box(Modifier.size(10.dp).clip(CircleShape).background(if (ch.enabled) c.textPrimary else c.textTertiary)) }
                            Column {
                                Text(ch.label, color = if (ch.enabled) c.textPrimary else c.textTertiary, fontSize = 14.sp)
                                Text(ch.reason, color = c.textSecondary, fontSize = 12.sp)
                            }
                        }
                    }
                    if (delivery == "webhook") {
                        Text("When it fires", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
                        fireOptions(bots).forEach { (id, label) ->
                            val on = botId == id
                            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.RadioButton, enabled = !started) { botId = id }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                Box(Modifier.size(18.dp).clip(CircleShape).border(1.5.dp, c.textPrimary, CircleShape), contentAlignment = Alignment.Center) { if (on) Box(Modifier.size(10.dp).clip(CircleShape).background(c.textPrimary)) }
                                Text(label, color = c.textPrimary, fontSize = 14.sp)
                            }
                        }
                    }
                    if (started) {
                        Text("Watching ${event?.label?.let { if (it == event?.id) mcpEventTitle(it) else it }.orEmpty()} ${if (delivery == "poll") "while this chat is open" else "even when the chat is closed"}. Recent activity:", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
                        val h = history
                        if (h == null) Text("Loading\u2026", color = c.textSecondary, fontSize = 12.sp)
                        else if (h.isEmpty()) Text("Nothing yet.", color = c.textSecondary, fontSize = 12.sp)
                        else h.forEach { (at, text) -> Text("${agoWords(at)} \u00b7 $text", color = c.textSecondary, fontSize = 12.sp) }
                    }
                    Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClick = onDismiss).padding(horizontal = 18.dp), contentAlignment = Alignment.Center) { Text(if (started) "Done" else "Cancel", color = c.textPrimary, fontSize = 14.sp) }
                        if (!started && !needsSignIn) Box(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.textPrimary.copy(alpha = if (starting) 0.4f else 1f)).clickable(enabled = !starting, role = Role.Button) { start() }.padding(horizontal = 18.dp), contentAlignment = Alignment.Center) {
                            Text(if (starting) "Starting\u2026" else "Start watching", color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                }
            }
            message?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(top = 4.dp)) }
        }
    }
}

/** "The app\u2019s sign-in has lapsed, so a watch can\u2019t start." (iOS words) with Sign in again (opens the sign-in page when the server gives one). */
@Composable
private fun SignInNote(app: String, busy: Boolean, onSignIn: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(vertical = 4.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("The app\u2019s sign-in has lapsed, so a watch can\u2019t start.", color = limitWarnColor(), fontSize = 13.sp)
        Box(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.textPrimary.copy(alpha = if (busy) 0.4f else 1f)).clickable(enabled = !busy, role = Role.Button, onClick = onSignIn).padding(horizontal = 18.dp), contentAlignment = Alignment.Center) {
            Text(if (busy) "Signing in\u2026" else "Sign in again", color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
        }
    }
}

internal fun agoWords(iso: String): String {
    val ms = runCatching { java.time.Instant.parse(iso).toEpochMilli() }.getOrNull() ?: return iso
    return android.text.format.DateUtils.getRelativeTimeSpanString(ms, System.currentTimeMillis(), android.text.format.DateUtils.MINUTE_IN_MILLIS).toString()
}
