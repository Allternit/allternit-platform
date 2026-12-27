package com.allternit.feature.shell

import android.content.Context
import android.content.SharedPreferences
import androidx.annotation.DrawableRes
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiClients
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiResult
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.api.gen.AllternitApi
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.design.FriendlyErrorMessage
import com.allternit.core.design.ModeAccents
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.PlanThreadClient
import com.allternit.feature.chat.asSession
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import java.time.OffsetDateTime

/**
 * The phone shell's scopes (iOS `ShellMode`, Core/AppMode.swift). [raw] is the wire/test id:
 * the persisted mode value. Cowork is not a mode (a composer toggle in Home).
 *
 * Shell IA 2026-12-04 (handoffs/shell-ia-2026-12-04/DECISIONS.md "Modes"): the orb and the hub pick only
 * Home · Code · ACI ([pickable], = ShellIA.ShellMode). [Bots] stays as the scope of the Bots rail (opened from the
 * A://BOTS row, [ShellModeState.botsRail]); it is never a mode the user picks.
 */
internal enum class ShellMode(val raw: String, val label: String, val glyph: com.allternit.core.design.ModeGlyphKind, val accent: Color) {
    Home("home", "Home", com.allternit.core.design.ModeGlyphKind.Home, ModeAccents.Chat.accent),
    Bots("bots", "Bots", com.allternit.core.design.ModeGlyphKind.Bots, ModeAccents.Cowork.accent),
    Code("code", "Code", com.allternit.core.design.ModeGlyphKind.Code, ModeAccents.Code.accent),
    Aci("aci", "ACI", com.allternit.core.design.ModeGlyphKind.Aci, ModeAccents.Browser.accent);

    /** PhoneDrawer WORDMARK_SUFFIX beside the pixel A://TERNIT (iOS ShellWordmark); Code draws GIZZI CODE. */
    val wordmarkSuffix: String
        get() = when (this) {
            Home, Code -> ""
            Bots -> "BOTS"
            Aci -> "ACI"
        }

    /** The drawer's New pill (HistorySidebarView NewOption title). */
    val newLabel: String
        get() = when (this) {
            Home -> "New chat"
            Bots -> "New thread"
            Code, Aci -> "New session"
        }

    val emptyTitle: String
        get() = when (this) {
            Home -> "No chats yet"
            Bots -> "No threads yet"
            Code -> "No code threads yet"
            Aci -> "No runs yet"
        }

    val emptyMessage: String
        get() = when (this) {
            Home -> "Your chats show up here."
            Bots -> "Your bot threads show up here."
            Code -> "Your code threads show up here."
            Aci -> "Your agent runs show up here."
        }

    /** False for [Bots]: the Bots rail is not a mode. */
    val isPickable: Boolean get() = this != Bots

    companion object {
        /** The modes the orb and the hub offer, in order: Home · Code · ACI (contract `SHELL_MODES`). */
        val pickable: List<ShellMode> = ShellIA.ShellMode.entries.map { m -> entries.first { it.raw == m.id } }

        fun fromRaw(raw: String?): ShellMode = entries.firstOrNull { it.raw == raw } ?: Home
    }
}

/**
 * The shell's mode state (iOS AppModeStore): `{ pickedMode: home|code|aci, botsRail }` (Shell IA PLAN.md decision 1).
 * [mode] is the scope everything else reads: [ShellMode.Bots] while the Bots rail is open, else the picked mode.
 * Every change is handed to [persist] (ShellModePrefs in the app).
 */
internal class ShellModeState(initial: ShellState, private val persist: (ShellState) -> Unit = {}) {
    /** The mode the orb picked (Home · Code · ACI, never Bots). The Bots rail opens over it; closing comes back to it. */
    var pickedMode by mutableStateOf(initial.picked.takeIf { it.isPickable } ?: ShellMode.Home)
        private set

    /** The Bots rail is open: the drawer shows BotsDrawerRail, the page the Bots root, and the orb lights no mode. */
    var botsRail by mutableStateOf(initial.botsRail || !initial.picked.isPickable)
        private set

    /** The scope the drawer, wordmark, recents and New pill follow. */
    val mode: ShellMode get() = if (botsRail) ShellMode.Bots else pickedMode

    /** Orb / hub / a section that belongs to a mode: pick [next] and leave the Bots rail. A legacy Bots pick opens the rail. */
    fun pick(next: ShellMode) {
        if (!next.isPickable) { openBotsRail(); return }
        if (pickedMode == next && !botsRail) return
        pickedMode = next
        botsRail = false
        persist(ShellState(pickedMode, botsRail))
    }

    /**
     * The A://BOTS row and in-app bot entries: open the Bots rail over the picked mode, so closing it comes back
     * there (O6). [over] replaces the picked mode first: links and saved state pass Home (decision 2).
     */
    fun openBotsRail(over: ShellMode? = null) {
        if (over != null && over.isPickable) pickedMode = over
        botsRail = true
        persist(ShellState(pickedMode, botsRail))
    }

    /** Close the Bots rail and go back to the picked mode. Returns that mode, or null when the rail was not open. */
    fun closeBotsRail(): ShellMode? {
        if (!botsRail) return null
        botsRail = false
        persist(ShellState(pickedMode, botsRail))
        return pickedMode
    }
}

/** A saved shell state: the picked mode (never Bots) and whether the Bots rail is open. */
internal data class ShellState(val picked: ShellMode, val botsRail: Boolean = false)

/**
 * Remembers the shell state, like iOS AppModeStore (UserDefaults): the picked mode under `shell-mode`, the Bots rail
 * under ShellIA.Keys.BOTS_OPEN. A saved `bots` (Bots was a mode before Shell IA 12-04) migrates to Home with the
 * Bots rail and is written back once.
 */
internal object ShellModePrefs {
    private const val FILE = "allternit_shell"
    const val KEY = "shell-mode"
    const val BOTS_RAIL_KEY = ShellIA.Keys.BOTS_OPEN

    /** A saved value read through the migration. [writeBack]: the stored value was the old Bots mode. */
    data class Migrated(val state: ShellState, val writeBack: Boolean)

    /** Pure migration of a stored `shell-mode` value: `bots`/`bot` (any case) → Home + Bots rail; unknown → Home. */
    fun migrate(raw: String?): Migrated = when {
        raw == null -> Migrated(ShellState(ShellMode.Home), writeBack = false)
        raw.lowercase() == "bots" || raw.lowercase() == "bot" -> Migrated(ShellState(ShellMode.Home, botsRail = true), writeBack = true)
        else -> Migrated(ShellState(ShellMode.pickable.firstOrNull { it.raw == raw } ?: ShellMode.Home), writeBack = false)
    }

    fun load(context: Context): ShellState = load(context.getSharedPreferences(FILE, Context.MODE_PRIVATE))

    fun load(prefs: SharedPreferences): ShellState {
        val m = migrate(prefs.getString(KEY, null))
        if (m.writeBack) {
            // Write the migrated value back once; the next launch reads it plainly.
            prefs.edit().putString(KEY, m.state.picked.raw).putBoolean(BOTS_RAIL_KEY, true).apply()
        }
        return m.state.copy(botsRail = m.state.botsRail || prefs.getBoolean(BOTS_RAIL_KEY, false))
    }

    fun save(context: Context, state: ShellState) = save(context.getSharedPreferences(FILE, Context.MODE_PRIVATE), state)

    fun save(prefs: SharedPreferences, state: ShellState) {
        val picked = state.picked.takeIf { it.isPickable } ?: ShellMode.Home
        prefs.edit().putString(KEY, picked.raw).putBoolean(BOTS_RAIL_KEY, state.botsRail || !state.picked.isPickable).apply()
    }
}

/**
 * A drawer rail row (HistorySidebarView `railRows`). [id] keeps the web's rail-tab ids, so the
 * test id is `drawerRow<id>` (maestro/ids.md).
 */
internal data class RailRow(val id: String, val label: String, @DrawableRes val icon: Int)

internal fun railRows(mode: ShellMode): List<RailRow> {
    val projects = RailRow("projects", "Projects", com.allternit.core.design.R.drawable.ph_folder)
    val artifacts = RailRow("artifacts-library", "Artifacts", com.allternit.core.design.R.drawable.ph_file_text)
    return when (mode) {
        ShellMode.Home -> listOf(
            projects, artifacts,
            RailRow("automation-tasks", "Automation Tasks", com.allternit.core.design.R.drawable.ph_clock),
            RailRow("customize", "Catalog", DesignR.drawable.ph_sliders_horizontal),
        )
        ShellMode.Code -> listOf(
            projects, artifacts,
            RailRow("code-automations", "Automation Tasks", com.allternit.core.design.R.drawable.ph_clock),
        )
        ShellMode.Aci -> listOf(
            // Web phone parity (7f6f3cba8): ACI pages are Computers, Extensions, Teach. MCP Apps live in Catalog.
            RailRow("computers", "Computers", DesignR.drawable.ph_desktop),
            RailRow("browser-extensions", "ACI Extensions", DesignR.drawable.ph_puzzle_piece),
            RailRow("site-apis", "Teach", DesignR.drawable.ph_record_fill),
        )
        // The Bots rail scope: the drawer shows BotsDrawerRail; these rows back launch links (`bots`).
        ShellMode.Bots -> listOf(RailRow("bots", "Your bots", DesignR.drawable.ph_cpu), projects)
    }
}

/**
 * Recents choices for the drawer (Desktop rail-model recentsCount / recentsMore / recentsSeeAll, iOS RailRecentsPrefs),
 * per device. Edit rail (the drawer's "Add to rail" row) changes them.
 */
internal object RailRecentsPrefs {
    private const val FILE = "allternit_shell"
    val options = listOf(3, 5, 10)
    const val DEFAULT_COUNT = 10
    /** How many rows one "Show more" opens. */
    const val MORE_STEP = 10

    private fun prefs(context: Context) = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun count(context: Context): Int = prefs(context).getInt("rail-recents-count", DEFAULT_COUNT).takeIf { it in options } ?: DEFAULT_COUNT
    fun more(context: Context): Boolean = prefs(context).getBoolean("rail-recents-more", true)
    fun seeAll(context: Context): Boolean = prefs(context).getBoolean("rail-recents-see-all", true)

    fun setCount(context: Context, value: Int) = prefs(context).edit().putInt("rail-recents-count", value).apply()
    fun setMore(context: Context, value: Boolean) = prefs(context).edit().putBoolean("rail-recents-more", value).apply()
    fun setSeeAll(context: Context, value: Boolean) = prefs(context).edit().putBoolean("rail-recents-see-all", value).apply()
}

/** Drawer rail rows the person hid from More › Show in rail (iOS RailTabsStore), per mode. */
internal object RailTabPrefs {
    private const val FILE = "allternit_shell"

    private fun key(mode: ShellMode) = "rail-hidden-${mode.raw}"

    fun hidden(context: Context, mode: ShellMode): Set<String> =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getStringSet(key(mode), emptySet()).orEmpty().toSet()

    fun toggle(context: Context, mode: ShellMode, id: String): Set<String> {
        val next = hidden(context, mode).let { if (id in it) it - id else it + id }
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putStringSet(key(mode), next).apply()
        return next
    }
}

/** Recents status filter (iOS RecentsStatusFilter, PhoneDrawer STATUS_OPTIONS). */
internal enum class RecentsStatusFilter(val label: String) { All("All"), Active("Active"), Completed("Completed"), Archived("Archived") }

/** Recents last-activity filter (iOS RecentsDateFilter, PhoneDrawer DATE_OPTIONS). */
internal enum class RecentsDateFilter(val label: String, val days: Long?) {
    All("Any time", null), Today("Today", 1), Week("Last 7 days", 7), Month("Last 30 days", 30)
}

// MARK: - Session metadata (iOS AgentSession.swift decoding of `metadata`)

private fun AgentSession.meta(key: String): JsonElement? = (metadata as? JsonObject)?.get(key)

private fun AgentSession.metaString(key: String): String? = (meta(key) as? JsonPrimitive)?.contentOrNull

private fun AgentSession.metaBool(key: String): Boolean = (meta(key) as? JsonPrimitive)?.booleanOrNull ?: false

internal val AgentSession.originSurface: String get() = metaString("originSurface").orEmpty()
internal val AgentSession.agentId: String? get() = metaString("agent_id")?.takeIf { it.isNotEmpty() }
/** The cowork project the session belongs to (`metadata.project_id`, iOS AgentSession.projectId). */
internal val AgentSession.projectId: String? get() = metaString("project_id")?.takeIf { it.isNotEmpty() }
/** The agent or bot the session runs as (`metadata.agentName`, iOS AgentSession.agentName): the Code usage Models tab groups by it. */
internal val AgentSession.agentName: String? get() = metaString("agentName")?.takeIf { it.isNotEmpty() }
internal val AgentSession.archived: Boolean get() = metaBool("archived")
internal val AgentSession.ephemeral: Boolean get() = metaBool("ephemeral")
/** Code thread status flags the server owns (iOS AgentSession.needsInput / readyForReview), read best-effort from the metadata bag. */
internal val AgentSession.needsInput: Boolean get() = metaBool("needsInput") || metaBool("needs_input")
internal val AgentSession.readyForReview: Boolean get() = metaBool("readyForReview") || metaBool("ready_for_review")
internal val AgentSession.sideChatOf: String? get() = metaString("sideChatOf")
internal val AgentSession.settleRule: String get() = metaString("settleRule") ?: "manual"
fun AgentSession.codeHistory(ids: List<String>): Map<String, List<String>> =
    (metadata as? JsonObject).orEmpty().filterKeys { it.startsWith("codeSwitch_") }.values
        .filterIsInstance<JsonObject>().sortedBy { it["at"].toString().toLongOrNull() ?: 0L }
        .mapNotNull { item ->
            fun value(key: String) = (item[key] as? JsonPrimitive)?.contentOrNull
            val anchor = value("after")?.takeIf { it in ids }
                ?: value("position")?.toIntOrNull()?.let { ids.getOrNull(it - 1) }
                ?: return@mapNotNull null
            anchor to (value("kind").orEmpty() + " changed from " + value("from") + " to " + value("to"))
        }.groupBy({ it.first }, { it.second })
internal val AgentSession.snoozed: Boolean get() = metaBool("snoozed")
internal val AgentSession.completed: Boolean get() = metaBool("completed")
internal val AgentSession.isTerminal: Boolean
    get() = ((meta("sourceRef") as? JsonObject)?.get("harness") as? JsonPrimitive)?.contentOrNull == "gizzi-tui"
/**
 * A readable title (allternit-ai session-display-title.ts). Sessions made without a name are stored as
 * "New session - 2026-11-18T04:47:31.282Z"; never show that: use the description when it holds a
 * first prompt, else "New session · Nov 17" from the stamp or created_at.
 */
internal val AgentSession.title: String
    get() {
        val shown = displayName(name)?.takeIf { it.isNotEmpty() }
        if (shown != null && !GENERATED_NAME.containsMatchIn(shown)) return shown
        val prompt = description.orEmpty().replace(Regex("\\s+"), " ").trim()
        if (prompt.isNotEmpty()) return if (prompt.length > 60) prompt.take(60) + "…" else prompt
        val stamp = shown?.let { STAMP.find(it)?.value }
        val millis = parseMillis(stamp) ?: parseMillis(createdAt)
        return if (millis == null) "New session" else "New session · " + SHORT_DATE.format(java.time.Instant.ofEpochMilli(millis).atZone(java.time.ZoneId.systemDefault()))
    }

private val GENERATED_NAME = Regex("^New session - \\d{4}-\\d{2}-\\d{2}T")
private val STAMP = Regex("\\d{4}-\\d{2}-\\d{2}T[\\d:.]+Z?")
private val SHORT_DATE = java.time.format.DateTimeFormatter.ofPattern("MMM d", java.util.Locale.getDefault())

/** iOS AutomationScheduleLogic.displayName: drop a routine run's `[bot:<name>] ` owner tag. */
internal fun displayName(raw: String?): String? {
    val n = raw?.trim() ?: return null
    if (!n.contains("[bot:")) return n
    // Anywhere in the string: Inbox failure text quotes the routine title
    // ("\"[bot:Client Reporter] Draft the weekly report\" failed").
    return BOT_TAG.replace(n, "").trim()
}

private val BOT_TAG = Regex("""\[bot:[^\]]*]\s*""")

/** ShellSessionsStore.belongs: which mode's list a session sits in. */
internal fun AgentSession.belongs(mode: ShellMode): Boolean {
    val surface = originSurface
    return when (mode) {
        ShellMode.Bots -> agentId != null
        // Code and terminal sessions belong to Code mode's Recents only (web filterRailRecents, Eoj 12-03).
        ShellMode.Home -> agentId == null && !isTerminal && (surface == "chat" || surface == "cowork" || surface.isEmpty())
        ShellMode.Code -> agentId == null && (surface == "code" || isTerminal)
        ShellMode.Aci -> agentId == null && surface == "browser"
    }
}

/** updated_at, else created_at, as epoch millis (RFC 3339 from chrono `to_rfc3339`). 0 when absent. */
internal val AgentSession.timestampMillis: Long
    get() = parseMillis(updatedAt) ?: parseMillis(createdAt) ?: 0L

private fun parseMillis(value: String?): Long? =
    value?.let { runCatching { OffsetDateTime.parse(it).toInstant().toEpochMilli() }.getOrNull() }

/** The rail's relative time (session-summary formatRelativeTime): "12s", "5m", "3h", "2d". */
internal fun relativeTime(millis: Long, now: Long = System.currentTimeMillis()): String {
    if (millis <= 0L) return ""
    val seconds = ((now - millis) / 1000).coerceAtLeast(0)
    return when {
        seconds < 60 -> "${seconds}s"
        seconds < 3600 -> "${seconds / 60}m"
        seconds < 86_400 -> "${seconds / 3600}h"
        else -> "${seconds / 86_400}d"
    }
}

// MARK: - Data

/** One API client for the native shell (one OkHttp client per process). */
internal object ShellApi {
    val okHttp: okhttp3.OkHttpClient by lazy { ApiClients.okHttp(bearer = AllternitAuth.tokenProvider) }
    val api: AllternitApi by lazy { AllternitApi(okHttp, ApiConfig()) }
    val planThreads: PlanThreadClient by lazy { PlanThreadClient(okHttp) { ApiConfig().cloudBaseUrl } }
}

/**
 * The user's sessions for the drawer and the home (iOS ShellSessionsStore, list only).
 * Compose state, so screens recompose on change. Errors keep the last good list.
 */
internal class ShellSessionsStore(
    private val api: AllternitApi = ShellApi.api,
    /** No-computer chats stored in cloud-api, listed beside computer chats (iOS ShellSessionsStore.fetchPlanThreads). */
    private val planThreads: PlanThreadClient = ShellApi.planThreads,
) {
    var sessions by mutableStateOf<List<AgentSession>>(emptyList())
        private set
    var isLoading by mutableStateOf(false)
        private set
    var hasLoaded by mutableStateOf(false)
        private set
    var loadError by mutableStateOf<String?>(null)
        private set
    /** The last load was refused by the compute gate: this account has no computer yet. */
    var noComputer by mutableStateOf(false)
        private set
    /** Sessions running on a cloud computer: id → its label (`GET teleports/placements`). Absent = local. */
    var cloudPlaces by mutableStateOf<Map<String, String>>(emptyMap())
        private set

    // MARK: Working / unread (iOS ShellSessionsStore seen, activeId, streaming)

    /** Where "last seen" lives (iOS UserDefaults `allternit-phone-session-seen`); set by the shell. */
    var seenPrefs: android.content.SharedPreferences? = null
        set(value) {
            field = value
            seen.clear()
            value?.getString(SEEN_KEY, null)?.let { raw ->
                runCatching {
                    (kotlinx.serialization.json.Json.parseToJsonElement(raw) as? JsonObject)?.forEach { (k, v) ->
                        (v as? JsonPrimitive)?.contentOrNull?.toLongOrNull()?.let { seen[k] = it }
                    }
                }
            }
        }
    private val seen = androidx.compose.runtime.mutableStateMapOf<String, Long>()
    private var activeId by mutableStateOf<String?>(null)
    private var streamingIds by mutableStateOf<Set<String>>(emptySet())

    fun isStreaming(id: String): Boolean = id in streamingIds

    /** New activity since the session was last seen, not while it streams or is on screen. */
    fun isUnread(session: AgentSession): Boolean {
        if (session.id == activeId || session.id in streamingIds) return false
        val last = seen[session.id] ?: return false
        return session.timestampMillis > last
    }

    /** The chat reports its session and whether a reply is streaming; null = it left the screen. */
    fun setActive(id: String?, streaming: Boolean) {
        val previous = activeId
        if (previous != null && previous != id) {
            markSeen(previous)
            if (id != null) streamingIds = streamingIds - previous
        }
        activeId = id
        if (id == null) return
        streamingIds = if (streaming) streamingIds + id else streamingIds - id
        markSeen(id)
    }

    /** A reply that keeps running (or ends) while its chat is off screen. */
    fun setStreaming(id: String?, streaming: Boolean) {
        if (id == null) return
        streamingIds = if (streaming) streamingIds + id else streamingIds - id
    }

    fun markSeen(id: String) {
        val at = sessions.firstOrNull { it.id == id }?.timestampMillis ?: 0L
        seen[id] = maxOf(at, seen[id] ?: 0L)
        saveSeen()
    }

    private fun saveSeen() {
        val prefs = seenPrefs ?: return
        val body = kotlinx.serialization.json.buildJsonObject { seen.forEach { (k, v) -> put(k, JsonPrimitive(v)) } }
        prefs.edit().putString(SEEN_KEY, body.toString()).apply()
    }

    suspend fun load() {
        if (isLoading) return
        isLoading = true
        try {
            // Computer chats and stored no-computer chats load together; a failed store list only hides those rows.
            val stored = planThreads.list()?.map { it.asSession() }.orEmpty()
            when (val r = api.listAgentSessions()) {
                is ApiResult.Ok -> {
                    sessions = (r.value.sessions.filter { !it.ephemeral } + stored)
                        .sortedByDescending { it.timestampMillis }
                    loadError = null
                    noComputer = false
                    hasLoaded = true
                    // First sighting is the baseline: only later activity counts as unread.
                    sessions.forEach { s -> if (seen[s.id] == null || s.id == activeId) seen[s.id] = s.timestampMillis }
                    saveSeen()
                    loadPlaces()
                }
                is ApiResult.HttpError -> if (isNoComputer(r)) {
                    // No computer is not an error (iOS ShellSessionsStore.isNoComputer): the list is
                    // just empty, and the composer's computer chip says why.
                    sessions = stored.sortedByDescending { it.timestampMillis }
                    cloudPlaces = emptyMap()
                    noComputer = true
                    loadError = null
                    hasLoaded = true
                } else {
                    loadError = statusSentence(r.status)
                        ?: FriendlyErrorMessage.from(r.message ?: "", "load conversations")
                }
                is ApiResult.Network ->
                    loadError = "Could not connect to the server. Check your connection and try again."
                is ApiResult.Decode ->
                    loadError = "Something went wrong. Check your connection and try again."
            }
        } finally {
            isLoading = false
        }
    }

    // MARK: Overview actions (iOS ShellSessionsStore rename / archive, OverviewBulkActions)

    private fun sessionUrl(id: String) =
        ApiConfig().apiBaseUrl.newBuilder().addPathSegment("agent-sessions").addPathSegment(id).build()

    private suspend fun patch(id: String, body: String): String? = describe(
        ApiCall.executeUnit(ShellApi.okHttp, ApiJson.default, ApiCall.request("PATCH", sessionUrl(id), body)),
    )

    private fun describe(r: ApiResult<*>): String? = when (r) {
        is ApiResult.Ok -> null
        is ApiResult.HttpError -> statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "update the chat")
        is ApiResult.Network -> "Could not connect to the server. Check your connection and try again."
        is ApiResult.Decode -> null
    }

    /** `PATCH agent-sessions/:id { name }`. Optimistic; restored on failure. Returns the error. */
    suspend fun rename(id: String, name: String): String? {
        val before = sessions
        sessions = sessions.map { if (it.id == id) it.copy(name = name) else it }
        val body = kotlinx.serialization.json.buildJsonObject { put("name", JsonPrimitive(name)) }.toString()
        return patch(id, body)?.also { sessions = before }
    }

    /**
     * Close a card (X, swipe up, ⋯ → Archive): `metadata.archived` plus `active: false`, as iOS
     * archive(). Optimistic: the card leaves at once and comes back if the write fails.
     */
    suspend fun setArchived(id: String, archived: Boolean): String? {
        val before = sessions
        if (archived) sessions = sessions.filterNot { it.id == id }
        val body = """{"active":${!archived},"metadata":{"archived":$archived}}"""
        val error = patch(id, body)
        if (error != null) sessions = before else load()
        return error
    }

    /** `DELETE agent-sessions/:id` for good. Optimistic; the list comes back if it fails. */
    suspend fun delete(id: String): String? {
        val before = sessions
        sessions = sessions.filterNot { it.id == id }
        if (PlanThreadClient.isThreadId(id)) {
            // DELETE api/v1/plan-threads/:id (iOS OverviewBulkActions).
            if (planThreads.delete(id)) return null
            sessions = before
            return "Something went wrong on our side. Try again."
        }
        val error = describe(ApiCall.executeUnit(ShellApi.okHttp, ApiJson.default, ApiCall.request("DELETE", sessionUrl(id), null)))
        if (error != null) sessions = before
        return error
    }

    /** `GET teleports/placements` → `{ placements: { id: { targetId, label } } }`. An older backend has none: all local. */
    suspend fun loadPlaces() {
        val url = ApiConfig().apiBaseUrl.newBuilder().addPathSegments("teleports/placements").build()
        val r = ApiCall.execute(ShellApi.okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonObject.serializer())
        if (r is ApiResult.Ok) {
            cloudPlaces = (r.value["placements"] as? JsonObject).orEmpty().mapNotNull { (id, v) ->
                ((v as? JsonObject)?.get("label") as? JsonPrimitive)?.contentOrNull?.let { id to it }
            }.toMap()
        }
    }

    /** Move a Code session between the Mac and the cloud computer (`POST native-sessions/teleport`). */
    suspend fun teleport(id: String, toCloud: Boolean): String? {
        val url = ApiConfig().apiBaseUrl.newBuilder().addPathSegments("native-sessions/teleport").build()
        val body = """{"sessionId":${JsonPrimitive(id)},"to":"${if (toCloud) "cloud" else "local"}"}"""
        val error = describe(ApiCall.executeUnit(ShellApi.okHttp, ApiJson.default, ApiCall.request("POST", url, body)))
        if (error == null) loadPlaces()
        return error
    }

    /** Archived sessions of [mode] (the overview's Archived view). */
    fun archivedOf(mode: ShellMode): List<AgentSession> = sessions.filter { it.archived && it.belongs(mode) }

    /** Open (not archived) sessions of [mode], newest first. */
    fun of(mode: ShellMode): List<AgentSession> = sessions.filter { !it.archived && it.belongs(mode) }
}

/**
 * The compute gate's account-state refusals (iOS APIError.isComputeGateRefusal): cloud-api's 428
 * ("No data-plane node", pair a device), and 409/410 `compute_required` / `free_computers_retired`.
 */
private const val SEEN_KEY = "allternit-phone-session-seen"

internal fun isNoComputer(r: ApiResult.HttpError): Boolean = com.allternit.core.api.NoComputerRule.isGate(r)

/** The sentence for a status with no usable message (iOS statusSentence, web statusSentence). */
internal fun statusSentence(status: Int): String? = when (status) {
    401 -> "Sign in again to continue."
    403 -> "You don't have access to that."
    404 -> "That isn't there anymore."
    408, 504 -> "That took too long. Try again."
    429 -> "Too many requests. Wait a moment and try again."
    in 500..599 -> "Something went wrong on our side. Try again."
    else -> null
}

/** iOS CalmCopy: the no-computer chip and empty states. */
internal object NoComputerCopy {
    const val TITLE = "No computer connected"
    const val DETAIL = "Connect a computer or start Allternit Cloud to use this."
}

/** Pinned recents, local to this phone (iOS RailPinsStore, key `allternit:rail:pinned`, ids only). */
internal object RailPinPrefs {
    private const val FILE = "allternit_shell"
    private const val KEY = "allternit:rail:pinned"

    fun pinned(context: Context): Set<String> =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getStringSet(KEY, emptySet()).orEmpty().toSet()

    fun set(context: Context, ids: Set<String>) {
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putStringSet(KEY, ids).apply()
    }
}

/** One entry in a rail section: an ACI view (`kind` "view", id = ShellIA.aciViewIds) or a chat ("session"). */
internal data class RailSectionItem(val kind: String, val id: String) {
    val isView: Boolean get() = kind == KIND_VIEW

    companion object {
        const val KIND_VIEW = "view"
        const val KIND_SESSION = "session"
    }
}

/** A user-made rail section (Shell IA 12-04). Same JSON shape as web/iOS: `{id, name, items:[{kind,id}], open}`. */
internal data class RailSection(val id: String, val name: String, val items: List<RailSectionItem> = emptyList(), val open: Boolean = true)

/**
 * Rail sections and the Recents count, device-local in SharedPreferences (keys `allternit:rail:sections` and
 * `allternit:rail:recents-count`, [ShellIA.Keys]). Reading is safe: bad JSON, wrong types or an unknown count
 * fall back to no sections / 10. Ships with no sections. The operations are pure so they can be tested.
 */
internal object RailSectionsPrefs {
    const val FILE = "allternit_shell"
    const val DEFAULT_NAME = "New section"

    fun load(prefs: SharedPreferences): List<RailSection> = parse(prefs.getString(ShellIA.Keys.SECTIONS, null))

    fun save(prefs: SharedPreferences, sections: List<RailSection>) {
        prefs.edit().putString(ShellIA.Keys.SECTIONS, encode(sections)).apply()
    }

    fun recentsCount(prefs: SharedPreferences): Int {
        val raw = prefs.all[ShellIA.Keys.RECENTS_COUNT]?.toString()?.trim()?.removeSuffix(".0")?.toIntOrNull()
        return raw?.takeIf { it in ShellIA.recentsOptions } ?: ShellIA.RECENTS_DEFAULT
    }

    fun setRecentsCount(prefs: SharedPreferences, count: Int) {
        if (count !in ShellIA.recentsOptions) return
        prefs.edit().putString(ShellIA.Keys.RECENTS_COUNT, count.toString()).apply()
    }

    fun parse(raw: String?): List<RailSection> {
        if (raw.isNullOrBlank()) return emptyList()
        val root = MiniJson.parse(raw) as? List<*> ?: return emptyList()
        val seen = HashSet<String>()
        return root.mapNotNull { node ->
            val o = node as? Map<*, *> ?: return@mapNotNull null
            val id = o["id"] as? String ?: return@mapNotNull null
            val name = o["name"] as? String ?: return@mapNotNull null
            if (!seen.add(id)) return@mapNotNull null
            val items = (o["items"] as? List<*>).orEmpty().mapNotNull { i ->
                val m = i as? Map<*, *> ?: return@mapNotNull null
                val kind = m["kind"] as? String
                val itemId = m["id"] as? String
                if ((kind != RailSectionItem.KIND_VIEW && kind != RailSectionItem.KIND_SESSION) || itemId == null) null
                else RailSectionItem(kind, itemId)
            }.distinct()
            RailSection(id, name, items, open = o["open"] != false)
        }
    }

    fun encode(sections: List<RailSection>): String = sections.joinToString(",", "[", "]") { s ->
        val items = s.items.joinToString(",", "[", "]") { """{"kind":${MiniJson.quote(it.kind)},"id":${MiniJson.quote(it.id)}}""" }
        """{"id":${MiniJson.quote(s.id)},"name":${MiniJson.quote(s.name)},"items":$items,"open":${s.open}}"""
    }

    fun add(list: List<RailSection>, name: String, id: String = "sec-${System.currentTimeMillis().toString(36)}"): List<RailSection> =
        list + RailSection(id, name.trim().ifEmpty { DEFAULT_NAME })

    fun remove(list: List<RailSection>, id: String) = list.filter { it.id != id }

    /** A blank name keeps the old one. */
    fun rename(list: List<RailSection>, id: String, name: String): List<RailSection> {
        val next = name.trim()
        if (next.isEmpty()) return list
        return list.map { if (it.id == id) it.copy(name = next) else it }
    }

    fun toggle(list: List<RailSection>, id: String) = list.map { if (it.id == id) it.copy(open = !it.open) else it }

    fun move(list: List<RailSection>, from: Int, to: Int): List<RailSection> = moved(list, from, to)

    fun moveItem(list: List<RailSection>, id: String, from: Int, to: Int): List<RailSection> =
        list.map { if (it.id == id) it.copy(items = moved(it.items, from, to)) else it }

    /** Adds the item once; adding it again changes nothing. */
    fun addItem(list: List<RailSection>, id: String, item: RailSectionItem): List<RailSection> =
        list.map { if (it.id == id && item !in it.items) it.copy(items = it.items + item) else it }

    fun removeItem(list: List<RailSection>, id: String, item: RailSectionItem): List<RailSection> =
        list.map { if (it.id == id) it.copy(items = it.items - item) else it }

    private fun <T> moved(list: List<T>, from: Int, to: Int): List<T> {
        if (from == to || from !in list.indices || to !in list.indices) return list
        return list.toMutableList().also { it.add(to, it.removeAt(from)) }
    }
}

/** The one live copy of the drawer's sections, shared by the drawer and Customize > Sidebar. */
internal object RailSectionsStore {
    private var holder: androidx.compose.runtime.MutableState<List<RailSection>>? = null

    private fun prefs(context: android.content.Context) =
        context.applicationContext.getSharedPreferences(RailSectionsPrefs.FILE, android.content.Context.MODE_PRIVATE)

    private fun state(context: android.content.Context) =
        holder ?: androidx.compose.runtime.mutableStateOf(RailSectionsPrefs.load(prefs(context))).also { holder = it }

    /** Observable in composition. */
    fun current(context: android.content.Context): List<RailSection> = state(context).value

    fun save(context: android.content.Context, next: List<RailSection>) {
        state(context).value = next
        RailSectionsPrefs.save(prefs(context), next)
    }
}

/**
 * ACI views added straight to the rail (Shell IA 12-04 W3b; web `rail-model.ts` views[]), device-local in
 * SharedPreferences under `allternit:rail:views` ([ShellIA.Keys.RAIL_VIEWS]): a JSON array of view ids, e.g.
 * `["projects","files"]`, the same as web. They sit under Pinned and above the sections. Ships with none. Reading
 * is safe: bad JSON, non-strings, unknown ids and repeats are dropped. The operations are pure so they can be tested.
 */
internal object RailViewsPrefs {
    fun load(prefs: SharedPreferences): List<String> = parse(prefs.getString(ShellIA.Keys.RAIL_VIEWS, null))

    fun save(prefs: SharedPreferences, views: List<String>) {
        prefs.edit().putString(ShellIA.Keys.RAIL_VIEWS, encode(views)).apply()
    }

    fun parse(raw: String?): List<String> {
        if (raw.isNullOrBlank()) return emptyList()
        val root = MiniJson.parse(raw) as? List<*> ?: return emptyList()
        return root.filterIsInstance<String>().filter { it in ShellIA.aciViewIds }.distinct()
    }

    fun encode(views: List<String>): String = views.joinToString(",", "[", "]") { MiniJson.quote(it) }

    /** Adds the view at the end, or takes it out when it is already on the rail. Unknown ids change nothing. */
    fun toggle(views: List<String>, id: String): List<String> = when {
        id in views -> views - id
        id in ShellIA.aciViewIds -> views + id
        else -> views
    }

    fun remove(views: List<String>, id: String): List<String> = views - id

    fun move(views: List<String>, from: Int, to: Int): List<String> {
        if (from == to || from !in views.indices || to !in views.indices) return views
        return views.toMutableList().also { it.add(to, it.removeAt(from)) }
    }
}

/** A small JSON reader/writer (the unit tests run on the JVM, where org.json is a stub). Returns null on any error. */
internal object MiniJson {
    fun quote(s: String): String = buildString {
        append('"')
        for (ch in s) when {
            ch == '"' -> append("\\\"")
            ch == '\\' -> append("\\\\")
            ch == '\n' -> append("\\n")
            ch == '\r' -> append("\\r")
            ch == '\t' -> append("\\t")
            ch < ' ' -> append("\\u%04x".format(ch.code))
            else -> append(ch)
        }
        append('"')
    }

    fun parse(text: String): Any? = try {
        val r = Reader(text)
        val v = r.value()
        r.skip()
        if (r.i == text.length) v else null
    } catch (_: Exception) {
        null
    }

    private class Reader(val s: String) {
        var i = 0
        fun skip() { while (i < s.length && s[i].isWhitespace()) i++ }
        fun value(): Any? {
            skip()
            return when (s[i]) {
                '[' -> {
                    i++
                    val out = ArrayList<Any?>()
                    skip()
                    if (s[i] == ']') { i++; return out }
                    while (true) {
                        out.add(value()); skip()
                        if (s[i] == ',') i++ else if (s[i] == ']') { i++; return out } else error("array")
                    }
                    out
                }
                '{' -> {
                    i++
                    val out = LinkedHashMap<String, Any?>()
                    skip()
                    if (s[i] == '}') { i++; return out }
                    while (true) {
                        skip()
                        val k = string(); skip()
                        if (s[i++] != ':') error("colon")
                        out[k] = value(); skip()
                        if (s[i] == ',') i++ else if (s[i] == '}') { i++; return out } else error("object")
                    }
                    out
                }
                '"' -> string()
                else -> {
                    val start = i
                    while (i < s.length && s[i] !in ",]} \t\r\n") i++
                    when (val w = s.substring(start, i)) {
                        "true" -> true
                        "false" -> false
                        "null" -> null
                        else -> w.toDoubleOrNull() ?: error("token")
                    }
                }
            }
        }
        fun string(): String {
            if (s[i++] != '"') error("string")
            val sb = StringBuilder()
            while (true) {
                val ch = s[i++]
                when (ch) {
                    '"' -> return sb.toString()
                    '\\' -> when (val e = s[i++]) {
                        'n' -> sb.append('\n'); 'r' -> sb.append('\r'); 't' -> sb.append('\t')
                        'b' -> sb.append('\b'); 'f' -> sb.append('\u000c')
                        'u' -> { sb.append(s.substring(i, i + 4).toInt(16).toChar()); i += 4 }
                        else -> sb.append(e)
                    }
                    else -> sb.append(ch)
                }
            }
        }
    }
}
