package com.allternit.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

/**
 * Settings > Notifications > Events from apps (MCP Events C9, M4 pick A; web `NotificationsPanel` EventsFromAppsSection, ai #1641).
 * Per-event Push / Digest / Mute and the digest window, account-wide on `GET/PUT /api/v1/events/notify-prefs`.
 * The pure parts below are covered by EventNotifyPrefsTest.
 */
internal enum class EventMode(val wire: String, val label: String) { Push("push", "Push"), Digest("digest", "Digest"), Mute("mute", "Mute") }

internal data class EventNotifyItem(val key: String, val mode: EventMode)
internal data class EventNotifyPrefs(val items: List<EventNotifyItem>, val digestWindowSeconds: Int)

internal const val DEFAULT_DIGEST_WINDOW_SECONDS = 3600

/** Registry keys that push by default (decision D, same set as web); everything else is a digest line. */
private val PUSH_BY_DEFAULT = setOf(
    "mcp_event_approval", "mcp_watch_attention", "act.wake.finished", "approval.requested",
    "phone.approval.requested", "subscription.login_needed", "thread.needs_user", "agent.message.sent",
)

internal fun defaultMode(key: String): EventMode = if (key in PUSH_BY_DEFAULT) EventMode.Push else EventMode.Digest

internal class EventRowSpec(val key: String, val label: String, val description: String)

/** The four fixed rows, in the same order and words as web. */
internal val EVENT_ROWS = listOf(
    EventRowSpec("mcp_event_approval", "Approval needed", "An event rule prepared a task and waits for your answer."),
    EventRowSpec("mcp_watch_attention", "A watch needs you", "Sign in again, the watch lapsed, or the daily limit was reached."),
    EventRowSpec("app_event", "New events from apps", "Any app event without its own setting below. Digest unless you change it."),
    EventRowSpec("act.wake.finished", "Task finished, no app open", "A woken chat finished while no Allternit window was open."),
)

/** Digest windows in seconds (web WINDOWS). */
internal val DIGEST_WINDOWS = listOf(300 to "5 minutes", 900 to "15 minutes", 3600 to "1 hour", 21600 to "6 hours", 86400 to "24 hours")

/** Label for the window select; an off-list value from the server shows as whole minutes (web does the same). */
internal fun windowLabel(seconds: Int): String = DIGEST_WINDOWS.firstOrNull { it.first == seconds }?.second ?: "${Math.round(seconds / 60.0)} minutes"

internal fun parseNotifyPrefs(e: JsonElement?): EventNotifyPrefs? {
    val o = e as? JsonObject ?: return null
    val items = (o["items"] as? JsonArray).orEmpty().mapNotNull { it as? JsonObject }.mapNotNull { row ->
        val key = (row["key"] as? JsonPrimitive)?.contentOrNull ?: return@mapNotNull null
        val mode = EventMode.entries.firstOrNull { it.wire == (row["mode"] as? JsonPrimitive)?.contentOrNull } ?: return@mapNotNull null
        EventNotifyItem(key, mode)
    }
    return EventNotifyPrefs(items, (o["digestWindowSeconds"] as? JsonPrimitive)?.intOrNull ?: DEFAULT_DIGEST_WINDOW_SECONDS)
}

/** The body of PUT notify-prefs. */
internal fun EventNotifyPrefs.toJson(): JsonObject = buildJsonObject {
    put("items", buildJsonArray { items.forEach { add(buildJsonObject { put("key", it.key); put("mode", it.mode.wire) }) } })
    put("digestWindowSeconds", digestWindowSeconds)
}

internal fun EventNotifyPrefs.modeOf(key: String): EventMode = items.firstOrNull { it.key == key }?.mode ?: defaultMode(key)

/** One row changed: its old entry is replaced, the others stay (web setMode). */
internal fun EventNotifyPrefs.withMode(key: String, mode: EventMode) = copy(items = items.filter { it.key != key } + EventNotifyItem(key, mode))

/** `<connectorId>:<event>` keys that are not one of the fixed rows, shown as their own rows. */
internal fun EventNotifyPrefs.appKeys(): List<String> = items.map { it.key }.filter { it.contains(':') && EVENT_ROWS.none { r -> r.key == it } }

/** `<connectorId>:<event>` as a row: the event title ("Invoice paid"), with the app name ("From Stripe.") as its description. */
internal fun appEventRow(key: String): Pair<String, String> {
    val i = key.indexOf(':')
    val title = key.substring(i + 1).replace(Regex("[._]+"), " ").trim().replaceFirstChar { it.uppercase() }
    return title to "From ${key.substring(0, i).replaceFirstChar { it.uppercase() }}."
}

@Composable
internal fun EventsFromAppsSection() {
    val scope = rememberCoroutineScope()
    var prefs by remember { mutableStateOf<EventNotifyPrefs?>(null) }
    var failed by remember { mutableStateOf(false) }
    var attempt by remember { mutableStateOf(0) }
    var saveError by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(attempt) {
        failed = false
        when (val r = Net.get("events/notify-prefs")) {
            is ApiResult.Ok -> parseNotifyPrefs(r.value)?.let { prefs = it } ?: run { failed = true }
            else -> failed = true
        }
    }
    // The change shows at once and rolls back with a message when the save fails (web save()).
    fun save(next: EventNotifyPrefs) {
        val before = prefs
        prefs = next
        saveError = null
        scope.launch {
            val r = Net.send("PUT", "events/notify-prefs", next.toJson())
            if (r is ApiResult.Ok) parseNotifyPrefs(r.value)?.let { prefs = it } else {
                prefs = before
                saveError = "Couldn’t save that change. It’s back to what it was."
            }
        }
    }
    SLabel("Events from apps")
    SNote("Push tells you right away. Digest sends one summary per window. Mute stays silent. Things that need you push unless you change it.")
    val p = prefs
    when {
        failed -> {
            SNote("Couldn’t load these settings. Check that this computer is connected, then try again.")
            Row(Modifier.padding(horizontal = 6.dp)) { SButton("Try again", "events_retry") { attempt++ } }
        }
        p == null -> SNote("Loading…", Modifier.testTag("eventsLoading"))
        else -> SCard {
            EVENT_ROWS.forEachIndexed { i, r ->
                if (i > 0) SDivider()
                ModeRow(r.label, r.description, "event_${r.key}", p.modeOf(r.key), r.label) { save(p.withMode(r.key, it)) }
            }
            p.appKeys().forEach { k ->
                SDivider()
                val (label, description) = appEventRow(k)
                ModeRow(label, description, "event_$k", p.modeOf(k), "$label from ${k.substringBefore(':')}") { save(p.withMode(k, it)) }
            }
            if (p.appKeys().isEmpty()) {
                SDivider()
                SNote("Events from a connected app show up here once you change how one reaches you. Until then they go to the digest.")
            }
            SDivider()
            DigestWindowRow(p.digestWindowSeconds) { save(p.copy(digestWindowSeconds = it)) }
        }
    }
    SError(saveError)
}

/** Title and description, then Push | Digest | Mute as three 48 dp targets. */
@Composable
private fun ModeRow(title: String, description: String, tag: String, selected: EventMode, a11y: String, onSelect: (EventMode) -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(title, color = c.textPrimary, fontSize = 16.sp)
        Text(description, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
        Row(Modifier.padding(top = 8.dp).fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(2.dp).testTag(tag).semantics { contentDescription = a11y }) {
            EventMode.entries.forEach { m ->
                val on = m == selected
                Box(
                    Modifier.weight(1f).clip(RoundedCornerShape(8.dp))
                        .then(if (on) Modifier.background(c.bgPanel).border(0.5.dp, c.borderStrong, RoundedCornerShape(8.dp)) else Modifier)
                        .clickable(role = Role.RadioButton) { if (!on) { Haptics.perform(view, Haptics.Kind.Tap); onSelect(m) } }
                        .semantics { stateDescription = if (on) "Selected" else "Not selected" }
                        .testTag("${tag}_${m.wire}")
                        .heightIn(min = 48.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(m.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 14.sp, fontWeight = if (on) FontWeight.Medium else FontWeight.Normal)
                }
            }
        }
    }
}

@Composable
private fun DigestWindowRow(seconds: Int, onChange: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val options = if (DIGEST_WINDOWS.any { it.first == seconds }) DIGEST_WINDOWS else listOf(seconds to windowLabel(seconds)) + DIGEST_WINDOWS
    Box {
        SRow(
            "Digest window", "event_digest_window", detail = "How long Allternit gathers digest events before it sends one summary.",
            value = windowLabel(seconds), onClick = { open = true },
        )
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { (v, l) ->
                DropdownMenuItem(
                    text = { Text(l) },
                    onClick = { open = false; if (v != seconds) onChange(v) },
                    modifier = Modifier.heightIn(min = 48.dp).testTag("event_digest_window_$v"),
                )
            }
        }
    }
}
