package com.allternit.feature.artifacts

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

/**
 * MCP Events (program step 4.12): the shapes the phone reads, same as web `events-overview-api.ts` (ai #1643),
 * `automation-events.ts` (#1647) and the template shapes of `connector-events-api.ts`. Plain Kotlin, no Android, so JVM
 * tests cover them. Lives here because Settings (Events list), Shell (watch sheet) and Automation (task rows) all use it.
 * The contract is C10 (overview, history, reauth), C13 (templates) and C14 (webhooks).
 */

/** The fixed connector id of Allternit's own event source (C13). */
const val ALLTERNIT_EVENT_SOURCE = "allternit"

private fun JsonObject.s(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull
private fun JsonObject.i(k: String) = (this[k] as? JsonPrimitive)?.intOrNull
private fun JsonObject.b(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull?.let { it == "true" }
private fun JsonElement?.list(key: String): List<JsonObject> =
    (((this as? JsonObject)?.get(key) as? JsonArray) ?: (this as? JsonArray)).orEmpty().mapNotNull { it as? JsonObject }

/** "invoice.paid" -> "Invoice paid" (web fallbackEventTitle). A readable title for a raw event name. */
fun mcpEventTitle(name: String): String {
    val words = name.replace(Regex("[._]+"), " ").trim()
    return if (words.isEmpty()) name else words.replaceFirstChar { it.uppercase() }
}

private val APP_NAMES = mapOf(
    "github" to "GitHub", "gitlab" to "GitLab", "linear" to "Linear", "stripe" to "Stripe", "slack" to "Slack", "gmail" to "Gmail",
    "google_calendar" to "Google Calendar", "gcal" to "Google Calendar", "google_drive" to "Google Drive", "hubspot" to "HubSpot",
    "notion" to "Notion", "jira" to "Jira", "figma" to "Figma", "sentry" to "Sentry",
)

/** The app's brand name for a connector id ("github" -> "GitHub"); Allternit's own sources read "Allternit"; anything else gets its first letter up. */
fun mcpAppLabel(id: String): String {
    if (id.isEmpty()) return id
    val key = id.trim().lowercase().replace('-', '_').replace(' ', '_')
    if (key.startsWith("allternit")) return "Allternit"
    return APP_NAMES[key] ?: id.replaceFirstChar { it.uppercase() }
}

/** An allternit source id (or none) is Allternit's own event, anything else is a connected app. */
fun isAllternitEventSource(connectorId: String?): Boolean = connectorId.isNullOrBlank() || connectorId.startsWith("allternit", ignoreCase = true)

data class EventSub(val id: String, val connectorId: String, val name: String, val status: String, val botId: String?, val eventCount: Int, val lastEventAt: String?) {
    val needsSignIn get() = status == "needs_reauth"
}

data class EventWatch(val watchId: String, val server: String, val event: String, val state: String?, val mode: String?, val sessionId: String?, val eventCount: Int, val lastEventAt: String?) {
    /** Running unless the server says otherwise (older servers omit `state`). */
    val running get() = state == null || state == "active"
    val stopped get() = state == "paused" || state == "lapsed" || state == "ended"
}

data class EventRuleRow(val id: String, val connectorId: String?, val subscriptionId: String?, val botId: String, val instructions: String, val paused: Boolean)

data class EventWebhook(val id: String, val name: String, val target: String, val lastDeliveryAt: String?, val status: String)

data class EventRecent(val at: String, val connectorId: String?, val event: String?, val text: String)

/** `GET mcp/events/overview` (C10 + C14). An older server leaves a list out: it reads as empty. */
data class EventsOverview(
    val subscriptions: List<EventSub> = emptyList(),
    val watches: List<EventWatch> = emptyList(),
    val rules: List<EventRuleRow> = emptyList(),
    val recent: List<EventRecent> = emptyList(),
    val webhooks: List<EventWebhook> = emptyList(),
) {
    /** Things listening now: running subscriptions and watches. */
    val watching get() = subscriptions.count { it.status == "active" || it.status == "pending" } + watches.count { it.running }
    val needsSignIn get() = subscriptions.count { it.needsSignIn }

    /** The one line on the Events row: "N watching · M needs sign-in". */
    fun summary(): String = when {
        watching == 0 && needsSignIn == 0 -> "Nothing watching yet"
        needsSignIn == 0 -> "$watching watching"
        else -> "$watching watching · $needsSignIn needs sign-in"
    }
}

fun parseEventsOverview(e: JsonElement?): EventsOverview {
    if (e == null) return EventsOverview()
    return EventsOverview(
        subscriptions = e.list("subscriptions").mapNotNull { o ->
            val id = o.s("id") ?: return@mapNotNull null
            EventSub(id, o.s("connectorId") ?: o.s("connector_id") ?: "", o.s("name") ?: "", o.s("status") ?: "active", o.s("botId") ?: o.s("bot_id"), o.i("eventCount") ?: 0, o.s("lastEventAt"))
        },
        watches = e.list("watches").mapNotNull { o ->
            val id = o.s("watchId") ?: o.s("watch_id") ?: o.s("id") ?: return@mapNotNull null
            EventWatch(id, o.s("server") ?: "", o.s("event") ?: "", o.s("state"), o.s("mode"), o.s("sessionId") ?: o.s("session_id"), o.i("eventCount") ?: 0, o.s("lastEventAt"))
        },
        rules = e.list("rules").mapNotNull { o ->
            val id = o.s("id") ?: return@mapNotNull null
            val cfg = o["config"] as? JsonObject
            EventRuleRow(id, o.s("connectorId"), o.s("subscriptionId"), cfg?.s("botId") ?: "", cfg?.s("instructions") ?: "", cfg?.b("paused") ?: false)
        },
        recent = e.list("recent").mapNotNull { o ->
            val at = o.s("at") ?: return@mapNotNull null
            EventRecent(at, o.s("connectorId"), o.s("event"), o.s("text") ?: "")
        },
        webhooks = e.list("webhooks").mapNotNull { o ->
            val id = o.s("id") ?: return@mapNotNull null
            EventWebhook(id, o.s("name") ?: "Webhook", o.s("target") ?: "", o.s("lastDeliveryAt"), o.s("status") ?: "active")
        },
    )
}

/** `GET mcp/events/webhooks` (4.14): until the overview serves them, the same row shape. */
fun parseEventWebhooks(e: JsonElement?): List<EventWebhook> = parseEventsOverview(JsonObject(mapOf("webhooks" to (((e as? JsonObject)?.get("webhooks")) ?: JsonArray(emptyList()))))).webhooks

/** One line of `GET mcp/watches/:id/history` (C10), newest first. */
data class WatchHistoryLine(val at: String, val kind: String, val text: String?, val eventCount: Int?, val state: String? = null)

fun parseWatchHistory(e: JsonElement?): List<WatchHistoryLine> = e.list("history").mapNotNull { o ->
    val at = o.s("at") ?: return@mapNotNull null
    WatchHistoryLine(at, o.s("kind") ?: "state", o.s("text"), o.i("eventCount"), o.s("state"))
}

/** The line shown: the server's text, else a plain fallback by kind (iOS McpWatchHistoryEntry.line, web WatchSheet). */
fun historyLine(h: WatchHistoryLine): String = h.text?.takeIf { it.isNotBlank() } ?: when (h.kind) {
    "wake" -> "Woke (${h.eventCount ?: 1} ${if ((h.eventCount ?: 1) == 1) "event" else "events"})"
    "error" -> "Something went wrong"
    else -> h.state?.let { "Watch $it" } ?: "Changed"
}

/** The last five lines (M8 A), each as words. */
fun historyWords(h: List<WatchHistoryLine>): List<Pair<String, String>> = h.take(5).map { it.at to historyLine(it) }

/** Every line of a watch's History sheet, newest first whatever order the server sent. */
fun historyAll(h: List<WatchHistoryLine>): List<Pair<String, String>> = h.sortedByDescending { runCatching { java.time.Instant.parse(it.at).toEpochMilli() }.getOrDefault(0L) }.map { it.at to historyLine(it) }

/** `POST mcp/connectors/:id/events/reauth` (C10): `{ok, authUrl?}`. The sign-in page to open, or null when it signed in on its own. */
fun reauthUrl(e: JsonElement?): String? = (e as? JsonObject)?.s("authUrl")?.takeIf { it.isNotBlank() }

// ---- Templates (C13) ----

data class EventTemplate(
    val id: String,
    val official: Boolean,
    val author: String,
    val title: String,
    val description: String,
    /** The app's connector name ("github"), or [ALLTERNIT_EVENT_SOURCE]. */
    val connector: String,
    val event: String,
    /** "wake" = wakes a bot, "watch" = a watch. */
    val mode: String,
    val whenJson: JsonArray,
    val instruction: String,
    val digestWindowSeconds: Int?,
) {
    val wakes get() = mode == "wake"
}

fun parseEventTemplates(e: JsonElement?): List<EventTemplate> = e.list("templates").mapNotNull { o ->
    val id = o.s("id") ?: return@mapNotNull null
    val src = o["source"] as? JsonObject
    val connector = if (src?.s("kind") == "connector") src.s("connector") ?: ALLTERNIT_EVENT_SOURCE else ALLTERNIT_EVENT_SOURCE
    EventTemplate(
        id = id, official = (o.s("origin") ?: "community") == "allternit", author = o.s("author") ?: "",
        title = o.s("title") ?: mcpEventTitle(o.s("event") ?: id), description = o.s("description") ?: "",
        connector = connector, event = o.s("event") ?: "", mode = o.s("mode") ?: "watch",
        whenJson = (o["when"] as? JsonArray) ?: JsonArray(emptyList()), instruction = o.s("instruction") ?: "",
        digestWindowSeconds = o.i("digestWindowSeconds"),
    )
}

/** What the Use button says: a template for an app that is not connected says "Connect <app>" first (C13). */
fun templateAction(t: EventTemplate, connected: Set<String>): String =
    if (t.connector == ALLTERNIT_EVENT_SOURCE || t.connector.lowercase() in connected) "Use template" else "Connect ${mcpAppLabel(t.connector)}"

fun templateNeedsConnect(t: EventTemplate, connected: Set<String>) = templateAction(t, connected) != "Use template"

/** What "Use template" fills in on the watch sheet. Nothing starts until the person taps the button. */
data class WatchPrefill(val connector: String, val event: String, val title: String, val wakeBot: Boolean)

fun prefillFor(t: EventTemplate) = WatchPrefill(t.connector, t.event, t.title, wakeBot = t.wakes)

// ---- Automation Tasks rows (C14) ----

/** The trigger chip on an event row: bolt icon plus these words (a routine keeps its clock). */
enum class EventTrigger(val label: String) { App("App event"), Allternit("Allternit event"), Webhook("Webhook") }

enum class EventTaskKind { Rule, Watch, Webhook }

data class EventTask(
    val key: String,
    val kind: EventTaskKind,
    val trigger: EventTrigger,
    val title: String,
    val sub: String,
    val paused: Boolean,
    val botId: String? = null,
    val sessionId: String? = null,
)

private fun snippet(text: String, max: Int): String {
    val t = text.replace(Regex("\\s+"), " ").trim()
    return if (t.length > max) t.take(max - 1) + "…" else t
}

/** Rules, watches and webhooks of the overview as task rows (web `eventTasksFromOverview`). */
fun eventTasksFromOverview(o: EventsOverview?, botName: (String) -> String?): List<EventTask> {
    if (o == null) return emptyList()
    val out = ArrayList<EventTask>()
    val subs = o.subscriptions.associateBy { it.id }
    for (r in o.rules) {
        val sub = r.subscriptionId?.let { subs[it] }
        val connector = r.connectorId ?: sub?.connectorId
        val bot = botName(r.botId)
        out += EventTask(
            key = "rule-${r.id}", kind = EventTaskKind.Rule,
            trigger = if (isAllternitEventSource(connector)) EventTrigger.Allternit else EventTrigger.App,
            title = if (sub != null) "${if (!connector.isNullOrEmpty()) mcpAppLabel(connector) + " · " else ""}${mcpEventTitle(sub.name)}" else snippet(r.instructions, 48).ifEmpty { "Event rule" },
            sub = "Event rule · wakes ${bot ?: "a bot"}${if (r.instructions.isNotEmpty()) " · " + snippet(r.instructions, 50) else ""}",
            paused = r.paused, botId = r.botId,
        )
    }
    for (w in o.watches) {
        out += EventTask(
            key = "watch-${w.watchId}", kind = EventTaskKind.Watch,
            trigger = if (isAllternitEventSource(w.server)) EventTrigger.Allternit else EventTrigger.App,
            title = "${mcpAppLabel(w.server)} · ${mcpEventTitle(w.event)}",
            sub = "Watch · ${w.eventCount} ${if (w.eventCount == 1) "event" else "events"} so far",
            paused = w.stopped, sessionId = w.sessionId,
        )
    }
    for (h in o.webhooks) {
        out += EventTask(
            key = "webhook-${h.id}", kind = EventTaskKind.Webhook, trigger = EventTrigger.Webhook, title = h.name,
            sub = "Webhook · wakes ${botName(h.target) ?: "a bot"}", paused = h.status != "active", botId = h.target,
        )
    }
    return out
}

/** Search words for the rows (the task list's own query). */
fun filterEventTasks(items: List<EventTask>, query: String): List<EventTask> {
    val q = query.trim().lowercase()
    return if (q.isEmpty()) items else items.filter { "${it.title} ${it.sub} ${it.trigger.label}".lowercase().contains(q) }
}
