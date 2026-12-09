package com.allternit.feature.shell

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.chat.mcpPop
import kotlinx.coroutines.delay
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

/** MCP 2027 UI item 6: one row per watch this chat holds (`GET mcp/watches?session_id=`), above the composer. */
internal data class WatchRow(
    val id: String,
    val server: String,
    val event: String,
    val mode: String,
    val pollMs: Long?,
    val tail: List<String>,
    val lineCount: Int,
    val wakes: Boolean,
    val lastWokeAt: String? = null,
    val lastWakeError: String? = null,
    /** C4 fields. Older servers omit all of them (a running watch). */
    val state: String? = null,
    val stateReason: String? = null,
    val stateAt: String? = null,
    val lastEventAt: String? = null,
    val eventCount: Int? = null,
    val truncated: Boolean = false,
    val resumable: Boolean? = null,
    /** C4/C5: events in the last woken batch, this watch's wakes per day and wakes used today, and the limit that stopped wakes ("watch", "user", "spend"). */
    val lastWakeCount: Int? = null,
    val wakeLimit: Int? = null,
    val wakesToday: Int? = null,
    val budgetReached: String? = null,
) {
    /** A stored row (lapsed or server-paused) that is not running. */
    val isStored get() = state == "lapsed" || state == "paused"
}

private fun JsonObject.s(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull

private fun wokeText(iso: String?, lastWakeCount: Int? = null): String? {
    val ms = iso?.takeIf { it.isNotBlank() }?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() } ?: return null
    val rel = android.text.format.DateUtils.getRelativeTimeSpanString(ms, System.currentTimeMillis(), android.text.format.DateUtils.MINUTE_IN_MILLIS)
    return "Woke this chat $rel${batchSuffix(lastWakeCount)}"
}

/** Dark amber on light, amber on dark (matches iOS); the daily-limit note and its error line. */
@Composable
internal fun limitWarnColor() = if (AllternitTheme.colors == com.allternit.core.design.AllternitColors.Dark) androidx.compose.ui.graphics.Color(0xFFFBBF24) else androidx.compose.ui.graphics.Color(0xFFB45309)

/** State of Raise limit on one row (web useWakeLimit): the user's limits are read once, only when a limit was reached. */
private class WakeLimitState(val w: WatchRow, val kind: String?, val limits: WakeLimits?, val err: String?, val saving: Boolean, val raise: (then: (suspend () -> Unit)?) -> Unit) {
    val atMax get() = raiseAtMax(kind, w.wakeLimit, limits)
}

@Composable
private fun rememberWakeLimit(w: WatchRow, active: Boolean, onDone: () -> Unit): WakeLimitState {
    val scope = rememberCoroutineScope()
    var limits by remember(w.id) { mutableStateOf<WakeLimits?>(null) }
    var err by remember(w.id) { mutableStateOf<String?>(null) }
    var saving by remember(w.id) { mutableStateOf(false) }
    LaunchedEffect(w.id, active) {
        if (active && limits == null) {
            val r = LibraryNet.get("mcp/wake-limits")
            if (r is ApiResult.Ok) limits = parseWakeLimits(r.value as? JsonObject)
        }
    }
    val kind = w.budgetReached ?: "watch"
    return WakeLimitState(w, kind, limits, err, saving) { then ->
        scope.launch {
            err = null; saving = true
            val req = raiseRequest(kind, w.id, w.wakeLimit, limits)
            val r = LibraryNet.send(req.method, req.path, req.body)
            if (r is ApiResult.Ok) {
                if (kind != "watch") parseWakeLimits(r.value as? JsonObject).let { limits = it }
                then?.invoke()
                onDone()
            } else err = "Couldn\u2019t raise the limit. Try again."
            saving = false
        }
    }
}

private fun parseWatches(e: JsonElement): List<WatchRow> {
    val list = ((e as? JsonObject)?.get("watches") as? JsonArray) ?: (e as? JsonArray) ?: return emptyList()
    return list.mapNotNull { it as? JsonObject }.mapNotNull { o ->
        val id = o.s("watchId") ?: o.s("watch_id") ?: o.s("id") ?: return@mapNotNull null
        WatchRow(
            id = id, server = o.s("server") ?: "", event = o.s("event") ?: "",
            mode = o.s("mode") ?: "poll",
            pollMs = (o["pollMs"] as? JsonPrimitive)?.longOrNull,
            tail = ((o["tail"] as? JsonArray).orEmpty()).mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.takeLast(3),
            lineCount = (o["lineCount"] as? JsonPrimitive)?.intOrNull ?: 0,
            wakes = (o["wakes"] as? JsonPrimitive)?.contentOrNull != "false",
            lastWokeAt = o.s("lastWokeAt"),
            lastWakeError = o.s("lastWakeError"),
            state = o.s("state"), stateReason = o.s("stateReason"), stateAt = o.s("stateAt"), lastEventAt = o.s("lastEventAt"),
            eventCount = (o["eventCount"] as? JsonPrimitive)?.intOrNull,
            truncated = (o["truncated"] as? JsonPrimitive)?.contentOrNull == "true",
            resumable = (o["resumable"] as? JsonPrimitive)?.contentOrNull?.let { it == "true" },
            lastWakeCount = (o["lastWakeCount"] as? JsonPrimitive)?.intOrNull,
            wakeLimit = (o["wakeLimit"] as? JsonPrimitive)?.intOrNull,
            wakesToday = (o["wakesToday"] as? JsonPrimitive)?.intOrNull,
            budgetReached = o.s("budgetReached")?.takeIf { it == "watch" || it == "user" || it == "spend" },
        )
    }
}

/** Plain words for `stateReason` (same wording as web and iOS). */
internal fun lapsedReason(reason: String?): String = when (reason) {
    "lease_expired" -> "The watch timed out while this chat was closed"
    "restart" -> "The watch stopped when the app restarted"
    "compute_required" -> "No computer was running this watch"
    "stopped" -> "The watch was stopped"
    "budget" -> "Daily wake limit reached"
    else -> "The watch stopped"
}

/** Plain words for a refused Resume, read from the status and wire code. [ended] = Resume is gone for good (409 not_resumable). */
internal fun resumeProblem(r: ApiResult<*>): Pair<String, Boolean> {
    if (r is ApiResult.HttpError) {
        if (r.code == "compute_required" || com.allternit.core.api.NoComputerRule.isGate(r)) {
            return "Watches run on your own computer: Desktop, an Allternit cloud computer or a self-hosted server." to false
        }
        if (r.code == "not_resumable") return "This watch has ended. Stop it and start a new one." to true
        if (r.code == "no_bot" || r.status == 422) return "This chat has no bot to wake, so the watch can't start again." to false
        if (r.status == 409) return "This watch has ended. Stop it and start a new one." to true
    }
    return "Couldn't resume this watch. Try again." to false
}

private fun agoText(iso: String?): String? {
    val ms = iso?.takeIf { it.isNotBlank() }?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() } ?: return null
    return android.text.format.DateUtils.getRelativeTimeSpanString(ms, System.currentTimeMillis(), android.text.format.DateUtils.MINUTE_IN_MILLIS).toString()
}

/** "invoice.paid" -> "Invoice paid" (web fallbackEventTitle, iOS McpWatchStrip.eventTitle). */
internal fun eventTitle(name: String): String {
    val words = name.replace(Regex("[._]+"), " ").trim()
    return if (words.isEmpty()) name else words.replaceFirstChar { it.uppercase() }
}

private data class PausedWatch(val key: String, val server: String, val event: String, val eventCount: Int)

private val pausedStore = androidx.compose.runtime.mutableStateMapOf<String, List<PausedWatch>>()

@Composable
internal fun WatchingRows(sessionId: String?, modifier: Modifier = Modifier) {
    if (sessionId == null) return
    val paused = pausedStore[sessionId].orEmpty()
    var watches by remember(sessionId) { mutableStateOf<List<WatchRow>>(emptyList()) }
    var refresh by remember(sessionId) { mutableIntStateOf(0) }
    val anyLive = watches.any { it.mode == "live" }
    // Live rows refresh every 2 s; the rest every 15 s (the server holds a 2 h lease, so the list is re-read, not trusted).
    LaunchedEffect(sessionId, refresh, anyLive) {
        while (true) {
            val r = LibraryNet.get("mcp/watches?session_id=${LibraryNet.escape(sessionId)}")
            if (r is ApiResult.Ok) watches = parseWatches(r.value)
            delay(if (anyLive) 2_000 else 15_000)
        }
    }
    // Stored rows the server lists but does not run (C4). Ended rows are not shown (as on web).
    val running = watches.filter { !it.isStored && it.state != "ended" }
    val stored = watches.filter { it.isStored }
    var ended by remember(sessionId) { mutableStateOf<Set<String>>(emptySet()) }
    var error by remember(sessionId) { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    if (running.isEmpty() && stored.isEmpty() && paused.isEmpty()) return
    Column(modifier.fillMaxWidth().padding(bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        running.forEach { w ->
            WatchingRow(sessionId, w, onChanged = { refresh++ }, onPaused = { pausedStore[sessionId] = paused + PausedWatch(w.id, w.server, w.event, w.lineCount) })
        }
        stored.forEach { w ->
            StoredWatchRow(
                w, canResume = w.resumable != false && w.id !in ended,
                onResume = {
                    scope.launch {
                        error = null
                        val r = LibraryNet.send("POST", "mcp/watches/${LibraryNet.escape(w.id)}/resume")
                        if (r is ApiResult.Ok) refresh++ else {
                            val (text, gone) = resumeProblem(r)
                            error = text
                            if (gone) ended = ended + w.id
                        }
                    }
                },
                onStop = { scope.launch { LibraryNet.send("DELETE", "mcp/watches/${LibraryNet.escape(w.id)}"); refresh++ } },
                onChanged = { refresh++ },
            )
        }
        paused.forEach { p -> PausedRow(sessionId, p, paused, onChanged = { refresh++ }) }
        error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp) }
    }
}

@Composable
private fun WatchingRow(sessionId: String, w: WatchRow, onChanged: () -> Unit, onPaused: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var all by remember(w.id) { mutableStateOf<List<String>?>(null) }
    var tick by remember(w.id) { mutableIntStateOf(0) }
    var busy by remember(w.id) { mutableStateOf(false) }
    val budget = w.budgetReached != null
    val wl = rememberWakeLimit(w, budget, onChanged)
    val icon = when (w.mode) { "live" -> DesignR.drawable.ph_broadcast; "webhook" -> DesignR.drawable.ph_bell; else -> DesignR.drawable.ph_clock }
    val label = when (w.mode) {
        "live" -> "Live"
        "webhook" -> "Wakes this chat when it fires"
        else -> "Checks every ${((w.pollMs ?: 30_000L) / 1000).coerceAtLeast(1)} s while open"
    }
    // One short pulse each time a new line lands.
    LaunchedEffect(w.lineCount) { if (w.lineCount > 0) tick++ }
    fun act(method: String, path: String, after: () -> Unit = {}) {
        scope.launch {
            busy = true
            LibraryNet.send(method, path)
            busy = false
            after(); onChanged()
        }
    }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPrimary).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(20.dp).mcpPop(tick))
            Column(Modifier.weight(1f)) {
                Text(eventTitle(w.event).ifBlank { w.server }, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(label, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (w.truncated) MissedLine()
                if (w.mode == "webhook") {
                    wokeText(w.lastWokeAt, w.lastWakeCount)?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                    w.lastWakeError?.takeIf { it.isNotBlank() }?.let { Text(it, color = AllternitStatic.StatusWarning, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                }
                if (budget) Text(limitNote(w.budgetReached, w.wakeLimit, w.wakesToday), color = limitWarnColor(), fontSize = 12.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                wl.err?.let { Text(it, color = limitWarnColor(), fontSize = 12.sp) }
            }
            if (budget) WatchAction("Raise limit", DesignR.drawable.ph_arrow_up, !busy && !wl.saving && !wl.atMax) { wl.raise(null) }
            if (w.mode == "live") WatchAction("Pause", DesignR.drawable.ph_pause_fill, !busy) { act("DELETE", "mcp/watches/${LibraryNet.escape(w.id)}", onPaused) }
            WatchAction("Stop", DesignR.drawable.ph_stop_fill, !busy) { act("DELETE", "mcp/watches/${LibraryNet.escape(w.id)}") }
        }
        val lines = all ?: w.tail
        if (lines.isNotEmpty()) Text(
            lines.joinToString("\n"), color = c.textPrimary, fontSize = 12.sp, fontFamily = FontFamily.Monospace, lineHeight = 16.sp,
            modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.fillNeutral).padding(8.dp),
        )
        if (w.lineCount > w.tail.size || all != null) Text(
            if (all == null) "Open all ${w.lineCount} lines" else "Show less",
            color = c.textSecondary, fontSize = 12.sp,
            modifier = Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) {
                if (all != null) all = null else scope.launch {
                    val r = LibraryNet.get("mcp/watches/${LibraryNet.escape(w.id)}/lines?after=0")
                    if (r is ApiResult.Ok) {
                        all = ((r.value as? JsonObject)?.get("lines") as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.s("text") }
                    }
                }
            }.padding(vertical = 12.dp),
        )
    }
}

@Composable
private fun MissedLine() {
    Text("Some events were missed", color = AllternitStatic.StatusWarning, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

/** A lapsed or server-paused watch: "Stopped: <event>", why, when, and Resume + Stop (M1 pick A). Same row as iOS storedRow. */
@Composable
internal fun StoredWatchRow(w: WatchRow, canResume: Boolean, onResume: () -> Unit, onStop: () -> Unit, onChanged: () -> Unit = {}) {
    val c = AllternitTheme.colors
    val budget = w.stateReason == "budget" || w.budgetReached != null
    val wl = rememberWakeLimit(w, budget, onChanged)
    val isPaused = w.state == "paused"
    val count = w.eventCount ?: w.lineCount
    val reason = if (budget) limitNote(w.budgetReached, w.wakeLimit, w.wakesToday)
        else (if (isPaused) "Paused" else lapsedReason(w.stateReason)) + (agoText(w.stateAt ?: w.lastEventAt)?.let { " · $it" } ?: "")
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPrimary).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // Grey stopped dot, same as iOS (8 dp, textSecondary at 50%); static.
        Box(Modifier.size(8.dp).clip(CircleShape).background(c.textSecondary.copy(alpha = 0.5f)))
        Icon(painterResource(DesignR.drawable.ph_eye), null, tint = c.textSecondary, modifier = Modifier.size(20.dp))
        Column(Modifier.weight(1f)) {
            Text("${if (isPaused) "Paused" else "Stopped"}: ${eventTitle(w.event).ifBlank { w.server }}", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text("${w.server} · $count event${if (count == 1) "" else "s"}", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(reason, color = if (budget) limitWarnColor() else c.textSecondary, fontSize = 12.sp, maxLines = if (budget) 3 else 2, overflow = TextOverflow.Ellipsis)
            wl.err?.let { Text(it, color = limitWarnColor(), fontSize = 12.sp) }
            if (w.truncated) MissedLine()
        }
        if (budget && canResume) WatchAction("Raise limit", DesignR.drawable.ph_arrow_up, !wl.saving && !wl.atMax) { wl.raise { onResume() } }
        if (canResume) WatchAction("Resume", DesignR.drawable.ph_play_fill, true, onResume)
        WatchAction("Stop", DesignR.drawable.ph_stop_fill, true, onStop)
    }
}

/** Fixture for the train's preview/screenshot pass: lapsed + truncated, active + truncated, plain lapsed. The @Preview
 *  annotation is not wired because no module has compose ui-tooling yet; add it with the first tooling dependency. */
@Composable
internal fun WatchingRowsFixture() {
    val c = AllternitTheme.colors
    Column(Modifier.background(c.bgPrimary).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        StoredWatchRow(WatchRow("w1", "Stripe", "invoice.paid", "poll", null, emptyList(), 3, true, state = "lapsed", stateReason = "lease_expired", stateAt = "2026-12-04T12:00:00Z", eventCount = 3, truncated = true, resumable = true), true, {}, {})
        WatchingRow("preview", WatchRow("w2", "GitHub", "pull_request.opened", "poll", null, emptyList(), 1, true, state = "active", truncated = true), {}, {})
        StoredWatchRow(WatchRow("w3", "Sentry", "issue.created", "poll", null, emptyList(), 0, true, state = "lapsed", stateReason = "restart", eventCount = 0, resumable = true), true, {}, {})
    }
}

/** Pause = DELETE on the server and keep the request here; Resume = POST again (a new watch id), as on web and iOS. */
@Composable
private fun PausedRow(sessionId: String, p: PausedWatch, all: List<PausedWatch>, onChanged: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var busy by remember(p.key) { mutableStateOf(false) }
    var failed by remember(p.key) { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPrimary).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_pause_fill), null, tint = c.textSecondary, modifier = Modifier.size(20.dp))
        Column(Modifier.weight(1f)) {
            Text("Watching ${eventTitle(p.event)}", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(if (failed) "Couldn't resume this watch. Try again." else "${p.server} · Paused · ${p.eventCount} event${if (p.eventCount == 1) "" else "s"}", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        WatchAction("Resume", DesignR.drawable.ph_play_fill, !busy) {
            scope.launch {
                busy = true; failed = false
                val r = LibraryNet.send("POST", "mcp/watches", buildJsonObject { put("server", p.server); put("event", p.event); put("session_id", sessionId); put("delivery", "poll") })
                if (r is ApiResult.Ok) { pausedStore[sessionId] = all.filter { it.key != p.key }; onChanged() } else failed = true
                busy = false
            }
        }
        WatchAction("Stop", DesignR.drawable.ph_stop_fill, !busy) { pausedStore[sessionId] = all.filter { it.key != p.key } }
    }
}

@Composable
private fun WatchAction(title: String, icon: Int, enabled: Boolean, onClick: () -> Unit) {
    if (title == "Stop" || title == "Pause") { com.allternit.core.design.HoldButton("Hold to ${title.lowercase()} watch", "watch$title", Modifier.widthIn(max = 160.dp), danger = true, enabled = enabled, onHeld = onClick); return }
    val c = AllternitTheme.colors
    Row(
        Modifier.heightIn(min = 48.dp).widthIn(min = 48.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
        Text(title, color = c.textSecondary, fontSize = 12.sp)
    }
}
