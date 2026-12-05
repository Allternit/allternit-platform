@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.EventSub
import com.allternit.feature.artifacts.EventTemplate
import com.allternit.feature.artifacts.EventWatch
import com.allternit.feature.artifacts.EventsOverview
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.historyAll
import com.allternit.feature.artifacts.isAllternitEventSource
import com.allternit.feature.artifacts.parseWatchHistory
import com.allternit.feature.artifacts.mcpAppLabel
import com.allternit.feature.artifacts.mcpEventTitle
import com.allternit.feature.artifacts.parseEventTemplates
import com.allternit.feature.artifacts.parseEventsOverview
import com.allternit.feature.artifacts.reauthUrl
import com.allternit.feature.artifacts.templateAction
import com.allternit.feature.artifacts.templateNeedsConnect
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** The Events list's source words, same as web `sourceLabel`. */
internal fun eventSourceLabel(connectorId: String?) = if (isAllternitEventSource(connectorId)) "Allternit event" else "App event"

private fun statusWords(s: String) = when (s) { "active" -> "Active"; "pending" -> "Pending"; "error" -> "Error"; "needs_reauth" -> "Needs sign-in"; "ended" -> "Stopping"; else -> "Active" }
private fun watchStateWords(s: String?) = when (s) { "paused" -> "Paused"; "lapsed" -> "Lapsed"; "ended" -> "Ended"; else -> "Watching" }

/**
 * Settings, MCP servers, Events (MCP Events M6 revised, step 4.12). One screen, no tab: what wakes a bot ("Wakes a bot"), what is
 * watched ("Watches"), then the templates (A://TERNIT OFFICIAL, then Community). Same data and words as web CatalogEvents (ai #1646).
 * "Use template" opens the watch sheet prefilled; nothing starts until the person taps Start watching. A template for an app that is
 * not connected says "Connect <App>" and that button jumps to Apps & Extensions (the connectors list; Android has no per-app connector screen).
 */
@Composable
internal fun McpEventsPage(onBack: () -> Unit, onConnect: () -> Unit = {}) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val uriHandler = LocalUriHandler.current
    var overview by remember { mutableStateOf<EventsOverview?>(null) }
    var templates by remember { mutableStateOf<List<EventTemplate>?>(null) }
    var failed by remember { mutableStateOf(false) }
    var templatesFailed by remember { mutableStateOf(false) }
    var historyFor by remember { mutableStateOf<EventWatch?>(null) }
    var connected by remember { mutableStateOf<Set<String>>(emptySet()) }
    var bots by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var using by remember { mutableStateOf<EventTemplate?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(reload) {
        val o = LibraryNet.get("mcp/events/overview")
        failed = o !is ApiResult.Ok
        overview = (o as? ApiResult.Ok)?.let { parseEventsOverview(it.value) }
        val tr = LibraryNet.get("mcp/events/templates")
        templatesFailed = tr !is ApiResult.Ok
        templates = parseEventTemplates((tr as? ApiResult.Ok)?.value)
        (LibraryNet.get("agents") as? ApiResult.Ok)?.let { r ->
            val rows = (((r.value as? JsonObject)?.get("agents") as? JsonArray) ?: (r.value as? JsonArray)).orEmpty().mapNotNull { it as? JsonObject }
            bots = rows.mapNotNull { o2 -> val id = (o2["id"] as? JsonPrimitive)?.contentOrNull; val n = (o2["name"] as? JsonPrimitive)?.contentOrNull; if (id != null && n != null) id to n else null }.toMap()
        }
        (LibraryNet.get("mcp/connectors") as? ApiResult.Ok)?.let { r ->
            val rows = (((r.value as? JsonObject)?.get("connectors") as? JsonArray) ?: (r.value as? JsonArray)).orEmpty().mapNotNull { it as? JsonObject }
            connected = rows.flatMap { o2 -> listOfNotNull((o2["id"] as? JsonPrimitive)?.contentOrNull, (o2["name"] as? JsonPrimitive)?.contentOrNull) }.map { it.lowercase() }.toSet()
        }
    }
    fun run(key: String, work: suspend () -> String?) { scope.launch { note = null; busy = key; note = runCatching { work() }.getOrElse { "That did not work. Try again." }; busy = null; reload++ } }
    fun stopSub(s: EventSub) = run(s.id) { val r = LibraryNet.send("DELETE", "mcp/connectors/${LibraryNet.escape(s.connectorId)}/events/subscriptions/${LibraryNet.escape(s.id)}"); if (r is ApiResult.Ok) null else "Couldn\u2019t stop it. Try again." }
    fun stopWatch(w: EventWatch) = run(w.watchId) { val r = LibraryNet.send("DELETE", "mcp/watches/${LibraryNet.escape(w.watchId)}"); if (r is ApiResult.Ok) null else "Couldn\u2019t stop it. Try again." }
    fun reauth(s: EventSub) = run(s.id) {
        val r = LibraryNet.send("POST", "mcp/connectors/${LibraryNet.escape(s.connectorId)}/events/reauth")
        if (r !is ApiResult.Ok) "Couldn\u2019t sign in to ${mcpAppLabel(s.connectorId)}. Try again."
        else reauthUrl(r.value)?.let { runCatching { uriHandler.openUri(it) }; "Finish signing in in the page that opened, then it resumes by itself." } ?: "Signed in again. It resumes in a moment."
    }

    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("mcpEventsPage")) {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(top = 72.dp, bottom = 40.dp, start = 16.dp, end = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            item("intro") { Text("When something happens in an app or in Allternit, wake one of your bots or watch it.", color = c.textSecondary, fontSize = 14.sp) }
            note?.let { n -> item("note") { Text(n, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp)) } }
            val o = overview
            when {
                o == null && !failed -> item("loading") { Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.textSecondary); Text("Loading events\u2026", color = c.textSecondary, fontSize = 13.sp) } }
                failed -> item("failed") { Column { Text("Couldn\u2019t load your events.", color = c.textSecondary, fontSize = 13.sp); Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { failed = false; reload++ }, verticalAlignment = Alignment.CenterVertically) { Text("Try again", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) } } }
                o != null -> {
                    if (o.subscriptions.isEmpty() && o.watches.isEmpty()) item("empty") { Text("No events yet. Pick a template below to wake a bot when something happens, or watch it from a chat.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp)) }
                    else {
                        item("g1") { GroupTitle("Wakes a bot") }
                        if (o.subscriptions.isEmpty()) item("g1e") { Text("Nothing wakes a bot yet.", color = c.textSecondary, fontSize = 13.sp) }
                        o.subscriptions.forEach { s -> item("sub-${s.id}") { SubRow(s, s.botId?.let { bots[it] } ?: "a bot", busy == s.id, { reauth(s) }, { stopSub(s) }) } }
                        item("g2") { GroupTitle("Watches") }
                        if (o.watches.isEmpty()) item("g2e") { Text("Nothing is being watched.", color = c.textSecondary, fontSize = 13.sp) }
                        o.watches.forEach { w -> item("watch-${w.watchId}") { WatchRowCard(w, busy == w.watchId, { historyFor = w }) { stopWatch(w) } } }
                    }
                }
            }
            item("tpl") { GroupTitle("Templates", big = true) }
            val tpl = templates
            if (tpl == null) item("tplL") { Text("Loading templates\u2026", color = c.textSecondary, fontSize = 13.sp) }
            else if (templatesFailed) item("tplF") {
                Column {
                    Text("Couldn\u2019t load the templates.", color = c.textSecondary, fontSize = 13.sp)
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = "Try loading the templates again") { templatesFailed = false; templates = null; reload++ }, verticalAlignment = Alignment.CenterVertically) { Text("Try again", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
                }
            }
            else {
                item("official") { GroupTitle("A://TERNIT OFFICIAL") }
                tpl.filter { it.official }.forEach { t -> item("t-${t.id}") { TemplateRow(t, connected) { if (templateNeedsConnect(t, connected)) onConnect() else using = t } } }
                item("community") { GroupTitle("Community") }
                val community = tpl.filter { !it.official }
                if (community.isEmpty()) item("communityE") {
                    Column {
                        Text("No community templates yet.", color = c.textSecondary, fontSize = 13.sp)
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = "Open the event template guide") { runCatching { uriHandler.openUri("https://docs.allternit.com/guides/event-templates") } }, verticalAlignment = Alignment.CenterVertically) { Text("Add an event template", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
                    }
                }
                community.forEach { t -> item("t-${t.id}") { TemplateRow(t, connected) { if (templateNeedsConnect(t, connected)) onConnect() else using = t } } }
            }
        }
        Box(Modifier.statusBarsPadding()) { LibraryHeader(title = "Events", onBack = onBack, glass = true) }
    }
    historyFor?.let { w -> WatchHistorySheet(w) { historyFor = null } }
    using?.let { t -> WatchEventSheet(sessionId = null, onDismiss = { using = null; reload++ }, template = t) }
}

@Composable
private fun GroupTitle(text: String, big: Boolean = false) {
    val c = AllternitTheme.colors
    Text(text, color = if (big) c.textPrimary else c.textSecondary, fontSize = if (big) 16.sp else 12.sp, fontWeight = if (big) FontWeight.SemiBold else FontWeight.Medium, modifier = Modifier.padding(top = if (big) 18.dp else 10.dp))
}

@Composable
private fun RowCard(title: String, meta: String, line: String, warn: Boolean, tag: String, actions: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(12.dp).testTag(tag), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(painterResource(DesignR.drawable.ph_lightning_fill), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        }
        Text(meta, color = c.textSecondary, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(line, color = if (warn) limitWarnColor() else c.textSecondary, fontSize = 12.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
        FlowRow(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) { actions() }
    }
}

@Composable
private fun Pill(label: String, desc: String, primary: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(if (primary) c.textPrimary else c.bgPrimary).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 16.dp)
            .semantics { contentDescription = desc },
        contentAlignment = Alignment.Center,
    ) { Text(label, color = if (primary) c.bgPrimary else c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
}

@Composable
private fun SubRow(s: EventSub, botName: String, busy: Boolean, onReauth: () -> Unit, onStop: () -> Unit) {
    val title = mcpEventTitle(s.name)
    val app = if (isAllternitEventSource(s.connectorId)) "Allternit" else mcpAppLabel(s.connectorId)
    val problem = if (s.needsSignIn) "Sign in to $app again to resume." else if (s.status == "error") "Couldn\u2019t read $app\u2019s events." else null
    val line = "Wakes $botName \u00b7 " + (s.lastEventAt?.let { "Last event ${agoWords(it)} (${s.eventCount})" } ?: "No events yet")
    RowCard(title, "$app \u00b7 ${eventSourceLabel(s.connectorId)} \u00b7 ${statusWords(s.status)}", problem ?: line, problem != null, "mcpEventSub_${s.id}") {
        if (s.needsSignIn) Pill(if (busy) "Signing in\u2026" else "Sign in again", "Sign in again for $title", primary = true, enabled = !busy, onClick = onReauth)
        Pill(if (busy) "Stopping\u2026" else "Stop", "Stop $title waking $botName", enabled = !busy, onClick = onStop)
    }
}

@Composable
private fun WatchRowCard(w: EventWatch, busy: Boolean, onHistory: () -> Unit, onStop: () -> Unit) {
    val title = mcpEventTitle(w.event)
    val app = if (isAllternitEventSource(w.server)) "Allternit" else mcpAppLabel(w.server)
    val line = "${if (w.mode == "webhook") "Keeps watching when closed" else "While the chat is open"} \u00b7 ${w.lastEventAt?.let { "Last event ${agoWords(it)} (${w.eventCount})" } ?: "No events yet"}"
    RowCard(title, "$app \u00b7 ${eventSourceLabel(w.server)} \u00b7 ${watchStateWords(w.state)}", line, w.stopped, "mcpEventWatch_${w.watchId}") {
        Pill("History", "History for $title", onClick = onHistory)
        Pill(if (busy) "Stopping\u2026" else "Stop", "Stop watching $title", enabled = !busy, onClick = onStop)
    }
}

@Composable
private fun TemplateRow(t: EventTemplate, connected: Set<String>, onUse: () -> Unit) {
    val action = templateAction(t, connected)
    val app = if (t.connector == "allternit") "Allternit event" else mcpAppLabel(t.connector)
    RowCard(t.title, if (t.official) "A://TERNIT OFFICIAL \u00b7 $app" else "By ${t.author} \u00b7 $app", t.description, false, "mcpEventTemplate_${t.id}") {
        Pill(action, "$action ${t.title}", primary = true, onClick = onUse)
    }
}

/** A watch's history (iOS McpWatchHistorySheet, web "History" panel): `GET mcp/watches/:id/history`, newest first. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun WatchHistorySheet(w: EventWatch, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    var lines by remember { mutableStateOf<List<Pair<String, String>>?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(w.watchId) {
        val r = LibraryNet.get("mcp/watches/${LibraryNet.escape(w.watchId)}/history")
        if (r is ApiResult.Ok) lines = historyAll(parseWatchHistory(r.value)) else failed = true
    }
    androidx.compose.material3.ModalBottomSheet(onDismissRequest = onDismiss, sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp).padding(bottom = 28.dp).testTag("mcpWatchHistory"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("History \u00b7 ${mcpEventTitle(w.event)}", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(bottom = 6.dp))
            val l = lines
            when {
                failed -> Text("Couldn\u2019t load the history.", color = com.allternit.core.design.AllternitStatic.StatusError, fontSize = 14.sp)
                l == null -> CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.textSecondary)
                l.isEmpty() -> Text("Nothing has happened yet.", color = c.textSecondary, fontSize = 14.sp)
                else -> LazyColumn(Modifier.heightIn(max = 480.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { items(l.size) { i -> Text("${agoWords(l[i].first)} \u00b7 ${l[i].second}", color = c.textPrimary, fontSize = 13.sp) } }
            }
            Box(Modifier.padding(top = 8.dp).heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClick = onDismiss).padding(horizontal = 18.dp), contentAlignment = Alignment.Center) { Text("Done", color = c.textPrimary, fontSize = 14.sp) }
        }
    }
}
