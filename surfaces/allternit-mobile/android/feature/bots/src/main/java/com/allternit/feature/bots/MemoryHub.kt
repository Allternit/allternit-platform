package com.allternit.feature.bots

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArt
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.HoldButton
import com.allternit.core.design.SkeletonRows
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import com.allternit.core.design.R as DesignR

/*
 * Memory, app-wide (Shell IA P2, steps 2A1-2A5; web allternit-ai #1694 #1698 #1701 #1710). One kit for both pages:
 *  - Settings › Memory (scope = null): status strip on top (Sleep, Memory Drive, Behavior, Reflect lines; each opens a
 *    bottom sheet, Reflect opens in place), the capsule (Search · Summary | Saved · Ask), Summary with "Ask or update"
 *    -> Changed N · Undo, Saved with edit / forget per store.
 *  - A bot's Memory page (scope = bot:<id>, M6 option 1): the same capsule; Summary = tiles About <bot> / About you /
 *    Files / Behavior, then Upkeep rows (Sleep, Memory Drive), then "What <bot> knows"; Saved grouped About <bot> /
 *    About you, the memory map and Tidy now under it.
 * Routes (relative to /api/v1, web memory-api.ts): memory/saved, memory/drive/entries/:id, memory/v2/facts/:id,
 * cowork/memory/:id, memory/summary(+/regenerate, /ask, /undo), reflect(+/generate), agent-preferences, memory/sleep/... .
 * Summary, Ask and Reflect spend model tokens: they run only on a tap, never on open.
 */

/** Who a memory page is about: null = the whole account (Settings › Memory), else one bot (scope bot:<id>). */
data class MemoryBotScope(val id: String, val name: String)

// MARK: - Data

/** One memory call's outcome, in the web memory-api's kinds (toMemoryError). */
internal sealed interface MemLoad<out T> {
    data object Loading : MemLoad<Nothing>
    data class Ready<T>(val data: T) : MemLoad<T>
    data object SignedOut : MemLoad<Nothing>
    /** 503: no running computer or Allternit Cloud. */
    data object NoEngine : MemLoad<Nothing>
    /** 404: the runtime predates the route. */
    data object Old : MemLoad<Nothing>
    data class Failed(val message: String) : MemLoad<Nothing>
}

internal data class SavedEntry(val store: String, val id: String, val ref: String, val text: String, val createdAt: String?)

internal data class MemSummary(val overview: String, val sections: List<Pair<String, String>>, val updatedAt: String?, val stale: Boolean, val entryCount: Int)

internal data class AskOutcome(val changed: Int, val token: String)

internal enum class ReflectPeriod(val wire: String, val label: String, val word: String) {
    Month("30d", "Past month", "month"), Quarter("90d", "Past 3 months", "3 months"), Year("365d", "Past year", "year");
    fun next() = entries[(ordinal + 1) % entries.size]
}

internal data class Reflection(val title: String?, val text: String, val topics: List<Triple<String, Double, String?>>, val prompts: List<String>, val generatedAt: String?)

internal data class ReflectData(
    val mostActiveDay: String?, val peakHour: Int?, val conversations: Int, val daysActive: Int, val daysInPeriod: Int, val reflection: Reflection?,
)

private fun <T> ApiResult<JsonElement>.mem(doing: String, map: (JsonElement) -> T): MemLoad<T> = when (this) {
    is ApiResult.Ok -> MemLoad.Ready(map(value))
    is ApiResult.HttpError -> when {
        status == 401 || status == 403 -> MemLoad.SignedOut
        status == 503 || code == "no_engine" || code == "runtime_unavailable" -> MemLoad.NoEngine
        status == 404 -> MemLoad.Old
        else -> MemLoad.Failed(friendly(doing))
    }
    else -> MemLoad.Failed(friendly(doing))
}

private fun strings(e: JsonElement?): List<String> = (e as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull } ?: emptyList()

internal object MemoryApi {
    private fun botQ(scope: MemoryBotScope?) = scope?.let { "?bot=" + LibraryNet.escape(it.id) } ?: ""
    private fun e(s: String) = LibraryNet.escape(s)

    suspend fun saved(scope: MemoryBotScope?): MemLoad<List<SavedEntry>> =
        LibraryNet.get("memory/saved" + botQ(scope)).mem("load saved memories") { j ->
            j.listUnder("entries").mapNotNull { o ->
                val store = o.str("store") ?: return@mapNotNull null
                val id = o.str("id") ?: return@mapNotNull null
                SavedEntry(store, id, o.str("ref") ?: "$store:$id", o.str("text").orEmpty(), o.str("created_at"))
            }
        }

    /** Edit one entry in the store its ref names (facts keep history: the edit supersedes and may get a new id). */
    suspend fun edit(entry: SavedEntry, text: String): String? {
        val r = when (entry.store) {
            "bot" -> LibraryNet.send("PATCH", "cowork/memory/${e(entry.id)}", buildJsonObject { put("content", text) })
            "facts" -> LibraryNet.send("PATCH", "memory/v2/facts/${e(entry.id)}", buildJsonObject { put("fact", text) })
            else -> LibraryNet.send("PATCH", "memory/drive/entries/${e(entry.id)}", buildJsonObject { put("text", text) })
        }
        return errorWords(r, "save that memory")
    }

    /** Forget one entry. A 404 means it is already gone, which counts as done. */
    suspend fun forget(entry: SavedEntry): String? {
        val r = when (entry.store) {
            "bot" -> LibraryNet.send("DELETE", "cowork/memory/${e(entry.id)}")
            "facts" -> LibraryNet.send("DELETE", "memory/v2/facts/${e(entry.id)}")
            else -> LibraryNet.send("DELETE", "memory/drive/entries/${e(entry.id)}")
        }
        return if (r is ApiResult.HttpError && r.status == 404) null else errorWords(r, "forget that memory")
    }

    /** null when it worked, else the plain words (web toMemoryError). */
    fun errorWords(r: ApiResult<JsonElement>, doing: String): String? = when {
        r is ApiResult.Ok -> null
        r is ApiResult.HttpError && (r.status == 401 || r.status == 403) -> "Sign in to Allternit to see and change your memory."
        r is ApiResult.HttpError && r.status == 503 -> "Memory needs a running computer or Allternit Cloud. Start one and try again."
        r is ApiResult.HttpError && r.status == 400 -> "That edit isn't valid."
        else -> r.friendly(doing)
    }

    private fun summaryOf(j: JsonElement): MemSummary {
        val o = j.obj
        val sections = o.list("sections").map { (it.str("title").orEmpty()) to (it.str("body").orEmpty()) }
        return MemSummary(o.str("overview").orEmpty(), sections, o.str("updated_at"), o.bool("stale") == true, o.num("entry_count")?.toInt() ?: 0)
    }

    suspend fun summary(scope: MemoryBotScope?): MemLoad<MemSummary> = LibraryNet.get("memory/summary" + botQ(scope)).mem("load the summary", ::summaryOf)

    /** Spends model tokens: only on a tap. */
    suspend fun regenerate(scope: MemoryBotScope?): MemLoad<MemSummary> =
        LibraryNet.send("POST", "memory/summary/regenerate" + botQ(scope), JsonObject(emptyMap())).mem("write the summary", ::summaryOf)

    suspend fun ask(text: String, scope: MemoryBotScope?): MemLoad<AskOutcome> =
        LibraryNet.send("POST", "memory/summary/ask" + botQ(scope), buildJsonObject { put("text", text) }).mem("update memory") { j ->
            AskOutcome((j.obj?.get("changes") as? JsonArray)?.size ?: 0, j.obj.str("undo_token").orEmpty())
        }

    /** The engine validates `{ undo_token }`; a 404 means the token expired (15 minutes) or was used. */
    suspend fun undo(token: String, scope: MemoryBotScope?): ApiResult<JsonElement> =
        LibraryNet.send("POST", "memory/summary/undo" + botQ(scope), buildJsonObject { put("undo_token", token) })

    suspend fun sleepStatus(): MemLoad<JsonObject> = LibraryNet.get("memory/sleep/status").mem("load Sleep") { it.obj ?: JsonObject(emptyMap()) }

    suspend fun setSleep(on: Boolean): ApiResult<JsonElement> = LibraryNet.send("PUT", "memory/sleep/settings", buildJsonObject {
        put("enabled", on)
        if (on) put("stages", buildJsonObject { put("orchestrator", true) })
    })

    suspend fun driveInfo(): MemLoad<JsonObject> = LibraryNet.get("memory/drive/info").mem("load your drive") { it.obj ?: JsonObject(emptyMap()) }

    /** The account's Behavior (`agent-preferences` `style`); a runtime without `style` reads as [MemLoad.Old]. */
    suspend fun userBehavior(): MemLoad<BotBehavior> = when (val r = LibraryNet.get("agent-preferences").mem("load Behavior") { it.obj.child("style") }) {
        is MemLoad.Ready -> r.data?.let { MemLoad.Ready(BotBehavior.fromStyle(it)) } ?: MemLoad.Old
        is MemLoad.Loading -> MemLoad.Loading
        is MemLoad.SignedOut -> MemLoad.SignedOut
        is MemLoad.NoEngine -> MemLoad.NoEngine
        is MemLoad.Old -> MemLoad.Old
        is MemLoad.Failed -> MemLoad.Failed(r.message)
    }

    suspend fun saveUserBehavior(style: JsonObject): ApiResult<JsonElement> = LibraryNet.send("PUT", "agent-preferences", buildJsonObject { put("style", style) })

    /** Minutes east of UTC, as the Reflect routes take it. */
    private fun tz() = java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60_000

    private fun reflectOf(j: JsonElement): ReflectData {
        val o = j.obj
        val s = o.child("stats")
        val r = o.child("reflection")
        return ReflectData(
            s.str("most_active_day"), s.num("peak_hour")?.toInt(), s.num("conversations")?.toInt() ?: 0, s.num("days_active")?.toInt() ?: 0,
            s.num("days_in_period")?.toInt() ?: 0,
            r?.let { x ->
                Reflection(
                    x.str("title"), x.str("text").orEmpty(),
                    x.list("topics").map { t -> Triple(t.str("label").orEmpty(), t.num("percent") ?: 0.0, t.str("description")) },
                    strings(x["prompts"]), x.str("generated_at"),
                )
            },
        )
    }

    suspend fun reflect(p: ReflectPeriod): MemLoad<ReflectData> =
        LibraryNet.get("reflect?period=${p.wire}&tz_offset_minutes=${tz()}").mem("load your reflection", ::reflectOf)

    /** Spends model tokens: only on a tap. */
    suspend fun generateReflect(p: ReflectPeriod): MemLoad<ReflectData> =
        LibraryNet.send("POST", "reflect/generate", buildJsonObject { put("period", p.wire); put("tz_offset_minutes", tz()) }).mem("write your reflection", ::reflectOf)

    suspend fun deleteReflections(): ApiResult<JsonElement> = LibraryNet.send("DELETE", "reflect")

    suspend fun promote(id: String): ApiResult<JsonElement> = LibraryNet.send("POST", "cowork/memory/${e(id)}/promote", buildJsonObject { put("scope", "global") })

    suspend fun curate(botId: String): ApiResult<JsonElement> = LibraryNet.send("POST", "cowork/memory/curate", buildJsonObject { put("botId", botId) })

    /** cloud-api `/api/v1/notifications/quiet-hours` (one account-wide setting; Settings › Notifications edits it). */
    suspend fun quietHours(): ApiResult<JsonElement> {
        val base = LibraryNet.config.cloudBaseUrl.toString().trimEnd('/')
        val url = ("$base/api/v1/notifications/quiet-hours").toHttpUrlOrNull() ?: return ApiResult.Ok(JsonNull)
        return when (val r = ApiCall.execute(LibraryNet.okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonElement.serializer())) {
            is ApiResult.Decode -> ApiResult.Ok(JsonNull)
            else -> r
        }
    }
}

/** "Off", or "22:00 to 07:00" (the account's quiet hours, for the bot settings Limits row). */
internal fun quietHoursLine(o: JsonObject?): String? {
    if (o == null) return null
    if (o.bool("enabled") != true) return "Off"
    val start = o.str("start") ?: return "On"
    val end = o.str("end") ?: return "On"
    return "$start to $end"
}

private fun ago(raw: String?): String = raw?.let { parseTime(it) }?.takeIf { it > 0 }?.let { relativeTime(it) }.orEmpty()

// MARK: - Status lines (web MemoryStatusStrip)

internal data class StatusLine(val text: String, val attention: Boolean = false, val live: Boolean = false)

private fun unavailable(l: MemLoad<*>, what: String): StatusLine? = when (l) {
    MemLoad.Loading -> StatusLine("")
    MemLoad.SignedOut -> StatusLine("Sign in")
    MemLoad.NoEngine -> StatusLine("Needs a computer")
    MemLoad.Old -> StatusLine("Update Allternit to use $what")
    is MemLoad.Failed -> StatusLine("Couldn't load")
    is MemLoad.Ready -> null
}

internal fun sleepIsOn(o: JsonObject): Boolean = o.bool("enabled") == true && o.child("stages").bool("orchestrator") == true

private fun sleepLine(l: MemLoad<JsonObject>): StatusLine {
    unavailable(l, "Sleep")?.let { return it }
    val o = (l as MemLoad.Ready).data
    if (!sleepIsOn(o)) return StatusLine("Off")
    val last = o.child("last_cycle")
    val open = o.num("open_disputes")?.toInt() ?: 0
    return when {
        last.str("state") == "running" -> StatusLine("Sleeping now", live = true)
        open > 0 -> StatusLine(if (open == 1) "1 change waits for your OK" else "$open changes wait for your OK", attention = true)
        last.str("state") == "failed" || last.str("state") == "error" -> StatusLine("Last sleep failed ${ago(last.str("finished_at") ?: last.str("started_at"))}".trim(), attention = true)
        last != null -> StatusLine(listOfNotNull("Last sleep ${ago(last.str("finished_at") ?: last.str("started_at"))}".trim(), last.str("summary")?.trim()?.ifEmpty { null }).joinToString(" · "))
        else -> StatusLine("On · has not slept yet")
    }
}

private fun driveLine(l: MemLoad<JsonObject>): StatusLine {
    unavailable(l, "Memory Drive")?.let { return it }
    val o = (l as MemLoad.Ready).data
    val n = (o.num("entry_count") ?: o.num("entries") ?: o.num("files"))?.toInt()
    val changed = ago(o.str("updated_at") ?: o.str("last_commit_at"))
    return StatusLine(listOfNotNull(n?.let { if (it == 1) "1 entry" else "$it entries" }, changed.ifEmpty { null }?.let { "changed $it" }).joinToString(" · ").ifEmpty { "Ready" })
}

/** The phone line for a Behavior: the non-default stops in short words, else "Default". */
internal fun behaviorLine(b: BotBehavior, unset: String = "Default"): String {
    val words = BehaviorField.entries.mapNotNull { f -> when (b.stops[f]) { "less" -> f.lessShort; "more" -> f.moreShort; else -> null } }
    return when {
        words.isEmpty() && b.instructions.isBlank() -> unset
        words.isEmpty() -> "Instructions"
        else -> words.joinToString(" · ")
    }
}

@Composable
private fun StatusRow(icon: Int, title: String, line: StatusLine, tag: String, last: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().testTag(tag).clickable(role = Role.Button, onClick = onClick).heightIn(min = 48.dp).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Text(title, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        if (line.live) CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
        if (line.text.isEmpty()) SkeletonRows(1, Modifier.width(72.dp), rowHeight = 12.dp)
        else Text(line.text, color = if (line.attention) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = if (line.attention) FontWeight.Medium else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1.4f, fill = false))
        Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(14.dp))
    }
    if (!last) Hairline()
}

// MARK: - Capsule (M7 a: Search · Summary | Saved · Ask, top right)

@Composable
private fun MemoryCapsule(
    view: MemoryView, onView: (MemoryView) -> Unit, searchOpen: Boolean, onSearch: () -> Unit, action: String, onAction: () -> Unit,
    dim: Boolean = false, busy: Boolean = false, segment: Boolean = true,
) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), horizontalArrangement = Arrangement.End) {
        Row(
            Modifier.alpha(if (dim) 0.5f else 1f).clip(CircleShape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), CircleShape).padding(3.dp).testTag("memoryCapsule"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (busy) Box(Modifier.size(34.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = c.textSecondary) }
            else Box(
                Modifier.size(34.dp).clip(CircleShape).background(if (searchOpen) c.bgPrimary else androidx.compose.ui.graphics.Color.Transparent)
                    .clickable(enabled = !dim, role = Role.Button, onClick = onSearch).semantics { contentDescription = "Search memory" }.testTag("memoryCapsuleSearch"),
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(DesignR.drawable.ph_magnifying_glass), null, tint = c.textSecondary, modifier = Modifier.size(16.dp)) }
            if (segment) MemoryView.entries.forEach { v ->
                val on = v == view
                Text(
                    v.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.5.sp, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                    modifier = Modifier.clip(CircleShape).background(if (on) c.bgPrimary else androidx.compose.ui.graphics.Color.Transparent)
                        .clickable(enabled = !dim, role = Role.Tab) { onView(v) }.semantics { selected = on }.padding(horizontal = 12.dp, vertical = 8.dp).testTag("memoryCapsule${v.name}"),
                )
            }
            Text(
                action, color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium,
                modifier = Modifier.clip(CircleShape).clickable(enabled = !dim, role = Role.Button, onClick = onAction).padding(horizontal = 12.dp, vertical = 8.dp).testTag("memoryCapsuleAction"),
            )
        }
    }
}

internal enum class MemoryView(val label: String) { Summary("Summary"), Saved("Saved") }

/** A centred empty / unavailable block with the app's animated art (never a static icon). */
@Composable
private fun MemoryBlock(art: EmptyArtKind, title: String, body: String? = null, action: String? = null, actionTag: String = "memoryBlockAction", onAction: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        EmptyArt(art, size = 72.dp)
        Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
        if (body != null) Text(body, color = c.textSecondary, fontSize = 13.5.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        if (action != null && onAction != null) Pill(action, actionTag, primary = true, onClick = onAction)
    }
}

@Composable
private fun <T> MemLoadBlock(l: MemLoad<T>, oldWords: String, onRetry: () -> Unit, onAddComputer: (() -> Unit)? = null): Boolean {
    when (l) {
        MemLoad.Loading -> SkeletonRows(3, Modifier.padding(horizontal = 16.dp))
        MemLoad.SignedOut -> MemoryBlock(EmptyArtKind.Key, "Sign in to see this", "Sign in to Allternit to see and change your memory.")
        MemLoad.NoEngine -> MemoryBlock(EmptyArtKind.ConnectScene, "Needs a computer", "Memory needs a running computer or Allternit Cloud. Start one and try again.", if (onAddComputer != null) "Add a computer" else null, "memoryAddComputer", onAddComputer)
        MemLoad.Old -> MemoryBlock(EmptyArtKind.Model, "Needs an update", oldWords)
        is MemLoad.Failed -> MemoryBlock(EmptyArtKind.Log, "Couldn't load", l.message, "Try again", "memoryRetry", onRetry)
        is MemLoad.Ready -> return false
    }
    return true
}

// MARK: - The hub

/**
 * The memory page body (no scroll of its own: the caller's page scrolls). [scope] null = Settings › Memory, else the
 * bot's Memory page. [onOpenDrive] opens the Memory Drive browser; [onOpenBehavior] / [onOpenFiles] open the bot's
 * settings pages (bot scope); [onAddComputer] is the No engine action. [below] draws under the hub (Settings keeps its
 * history switch, documents and knowledge rows there).
 */
@Composable
fun ColumnScope.MemoryHub(
    scope: MemoryBotScope?,
    signedIn: Boolean,
    onOpenDrive: () -> Unit,
    onAddComputer: (() -> Unit)? = null,
    below: @Composable ColumnScope.() -> Unit = {},
) = MemoryHubImpl(scope, signedIn, onOpenDrive, onAddComputer, null, null, null, below)

@Composable
internal fun ColumnScope.MemoryHubImpl(
    scope: MemoryBotScope?,
    signedIn: Boolean,
    onOpenDrive: () -> Unit,
    onAddComputer: (() -> Unit)?,
    onOpenBehavior: (() -> Unit)?,
    onOpenFiles: (() -> Unit)?,
    botSaved: (@Composable ColumnScope.() -> Unit)?,
    below: @Composable ColumnScope.() -> Unit,
) {
    val c = AllternitTheme.colors
    var view by remember(scope) { mutableStateOf(MemoryView.Summary) }
    var searchOpen by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var reflectOpen by remember { mutableStateOf(false) }
    var sheet by remember { mutableStateOf<String?>(null) }
    var tick by remember { mutableIntStateOf(0) }
    var saved by remember(scope) { mutableStateOf<MemLoad<List<SavedEntry>>>(MemLoad.Loading) }
    var sleep by remember { mutableStateOf<MemLoad<JsonObject>>(MemLoad.Loading) }
    var drive by remember { mutableStateOf<MemLoad<JsonObject>>(MemLoad.Loading) }
    var behavior by remember(scope) { mutableStateOf<MemLoad<BotBehavior>>(MemLoad.Loading) }
    var askOpen by remember { mutableStateOf(false) }
    var addOpen by remember { mutableStateOf(false) }
    var outcome by remember { mutableStateOf<AskOutcome?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(scope, tick, signedIn) { saved = if (signedIn) MemoryApi.saved(scope) else MemLoad.SignedOut }
    // The Sleep line pauses while its sheet is open (the sheet loads), so status is fetched once, not twice.
    LaunchedEffect(tick, signedIn, sheet == "sleep") { if (sheet != "sleep") sleep = if (signedIn) MemoryApi.sleepStatus() else MemLoad.SignedOut }
    LaunchedEffect(tick, signedIn) { drive = if (signedIn) MemoryApi.driveInfo() else MemLoad.SignedOut }
    LaunchedEffect(scope, tick, signedIn, sheet == "behavior") {
        if (sheet == "behavior") return@LaunchedEffect
        behavior = when {
            !signedIn -> MemLoad.SignedOut
            scope != null -> when (val b = BotSettingsApi.behavior(scope.id)) {
                is BotLoad.Ready -> MemLoad.Ready(b.data)
                BotLoad.SignedOut -> MemLoad.SignedOut
                BotLoad.Unavailable -> MemLoad.Old
                is BotLoad.Failed -> MemLoad.Failed(b.message)
                BotLoad.Loading -> MemLoad.Loading
            }
            else -> MemoryApi.userBehavior()
        }
    }

    if (reflectOpen && scope == null) {
        ReflectPane(onBack = { reflectOpen = false }, onAddComputer = onAddComputer)
        return
    }

    val action = if (view == MemoryView.Saved && scope != null) "Add" else "Ask"
    MemoryCapsule(view, { view = it; outcome = null }, searchOpen, { searchOpen = !searchOpen; if (!searchOpen) query = "" }, action, {
        if (action == "Add") addOpen = true else askOpen = true
    })
    if (searchOpen) LibrarySearchField(query, scope?.let { "Search ${it.name}'s memory" } ?: "Search memory", "memorySearch", Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) { query = it; view = MemoryView.Saved }

    // Settings: the status strip on top (M7 option 2).
    if (scope == null) {
        RowGroup(Modifier.padding(top = 6.dp).testTag("memoryStatusStrip")) {
            StatusRow(DesignR.drawable.ph_moon_fill, "Sleep", sleepLine(sleep), "memoryLineSleep", false) { sheet = "sleep" }
            StatusRow(DesignR.drawable.ph_hard_drives, "Memory Drive", driveLine(drive), "memoryLineDrive", false) { sheet = "drive" }
            StatusRow(DesignR.drawable.ph_chat_text, "Behavior", unavailable(behavior, "Behavior") ?: StatusLine(behaviorLine((behavior as MemLoad.Ready).data)), "memoryLineBehavior", false) { sheet = "behavior" }
            StatusRow(DesignR.drawable.ph_sparkle, "Reflect", StatusLine("A moment to reflect"), "memoryLineReflect", true) { reflectOpen = true }
        }
    }

    notice?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }

    when (view) {
        MemoryView.Summary -> {
            if (scope != null) {
                BotTiles(scope, saved, behavior, onAbout = { view = MemoryView.Saved }, onOpenBehavior = onOpenBehavior, onOpenFiles = onOpenFiles)
                SectionHeader("Upkeep")
                RowGroup(Modifier.testTag("botMemoryUpkeep")) {
                    StatusRow(DesignR.drawable.ph_moon_fill, "Sleep", sleepLine(sleep), "botMemoryLineSleep", false) { sheet = "sleep" }
                    StatusRow(DesignR.drawable.ph_hard_drives, "Memory Drive", driveLine(drive), "botMemoryLineDrive", true) { sheet = "drive" }
                }
                SectionHeader("What ${scope.name} knows")
            }
            SummaryPane(scope, tick, outcome, onUndone = { outcome = null; tick++ })
        }
        MemoryView.Saved -> {
            SavedPane(scope, saved, query, reload = { tick++ }, onNotice = { notice = it })
            botSaved?.invoke(this)
        }
    }
    below()

    if (askOpen) AskSheet(scope, onDismiss = { askOpen = false }) { o -> askOpen = false; outcome = o; view = MemoryView.Summary; tick++ }
    if (addOpen && scope != null) AddSheet(scope, onDismiss = { addOpen = false }) { addOpen = false; notice = "Added to memory."; tick++ }
    when (sheet) {
        "sleep" -> SleepSheet(onDismiss = { sheet = null; tick++ })
        "drive" -> LibrarySheet(title = "Memory Drive", testTag = "memoryDriveSheet", onDismiss = { sheet = null }, trailing = LibrarySheetAction("Done", bold = true) { sheet = null }) {
            Text("The files behind your memory: browse and edit them, see history, and bring memory over from another AI.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
            Text(driveLine(drive).text, color = c.textTertiary, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp))
            Box(Modifier.padding(20.dp)) { Pill("Open Memory Drive", "memoryOpenDrive", primary = true) { sheet = null; onOpenDrive() } }
        }
        "behavior" -> UserBehaviorSheet(onDismiss = { sheet = null })
    }
}

// MARK: - Bot tiles (M6 option 1)

@Composable
private fun BotTiles(scope: MemoryBotScope, saved: MemLoad<List<SavedEntry>>, behavior: MemLoad<BotBehavior>, onAbout: () -> Unit, onOpenBehavior: (() -> Unit)?, onOpenFiles: (() -> Unit)?) {
    val rows = (saved as? MemLoad.Ready)?.data
    fun count(n: Int?) = when (saved) {
        MemLoad.Loading -> ""
        MemLoad.NoEngine -> "Needs a computer"
        MemLoad.Old -> "Needs an update"
        MemLoad.SignedOut -> "Sign in"
        is MemLoad.Failed -> "Couldn't load"
        is MemLoad.Ready -> if (n == 1) "1 memory" else "${n ?: 0} memories"
    }
    val behaviorText = unavailable(behavior, "Behavior")?.text ?: behaviorLine((behavior as MemLoad.Ready).data, unset = "Inherits Gizzi")
    Column(Modifier.padding(horizontal = 16.dp, vertical = 6.dp).testTag("botMemoryTiles"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Tile(DesignR.drawable.ph_brain, "About ${scope.name}", count(rows?.count { it.store == "bot" }), "botMemoryTileBot", Modifier.weight(1f), onAbout)
            Tile(DesignR.drawable.ph_user, "About you", count(rows?.count { it.store != "bot" }), "botMemoryTileYou", Modifier.weight(1f), onAbout)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Tile(DesignR.drawable.ph_file_text, "Files", "Personality files", "botMemoryTileFiles", Modifier.weight(1f), onOpenFiles)
            Tile(DesignR.drawable.ph_chat_text, "Behavior", behaviorText, "botMemoryTileBehavior", Modifier.weight(1f), onOpenBehavior)
        }
    }
}

@Composable
private fun Tile(icon: Int, title: String, value: String, tag: String, modifier: Modifier, onClick: (() -> Unit)?) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier.clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape)
            .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier).heightIn(min = 76.dp).padding(12.dp).testTag(tag),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
        Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (value.isEmpty()) SkeletonRows(1, Modifier.width(64.dp), rowHeight = 10.dp)
        else Text(value, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

// MARK: - Summary (web MemorySummaryView)

@Composable
private fun SummaryPane(scope: MemoryBotScope?, tick: Int, outcome: AskOutcome?, onUndone: () -> Unit) {
    val c = AllternitTheme.colors
    val co = rememberCoroutineScope()
    var state by remember(scope) { mutableStateOf<MemLoad<MemSummary>>(MemLoad.Loading) }
    var writing by remember { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    var undoNote by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(scope, tick, reload) { state = MemoryApi.summary(scope) }
    fun write() {
        writing = true; error = null
        co.launch {
            when (val r = MemoryApi.regenerate(scope)) {
                is MemLoad.Ready -> state = r
                MemLoad.NoEngine -> state = r
                else -> error = "Couldn't write the summary. Try again."
            }
            writing = false
        }
    }
    if (outcome != null) Row(Modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("memoryAskOutcome"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (outcome.changed == 0) Text("Nothing needed to change.", color = c.textSecondary, fontSize = 13.sp)
        else {
            Text("Changed ${outcome.changed}", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text("·", color = c.textTertiary, fontSize = 13.sp)
            Text("Undo", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.clip(CircleShape).clickable(role = Role.Button) {
                co.launch {
                    val r = MemoryApi.undo(outcome.token, scope)
                    undoNote = when {
                        r is ApiResult.Ok -> "Undone."
                        r is ApiResult.HttpError && r.status == 404 -> "Undo has expired (it lasts 15 minutes)."
                        else -> MemoryApi.errorWords(r, "undo that")
                    }
                    if (r is ApiResult.Ok) onUndone()
                }
            }.padding(horizontal = 6.dp, vertical = 4.dp).testTag("memoryAskUndo"))
        }
    }
    undoNote?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) }
    if (writing) { MemoryBlock(EmptyArtKind.Writing, "Writing the summary"); return }
    if (MemLoadBlock(state, "Memory summaries need a newer Allternit. Update Allternit to see one.", onRetry = { reload++ })) return
    val s = (state as MemLoad.Ready).data
    when {
        s.overview.isBlank() && s.entryCount == 0 -> MemoryBlock(
            EmptyArtKind.Memory, "Nothing to summarise yet.",
            scope?.let { "What ${it.name} learns in its chats, and what you ask it to remember, shows up here as a short summary. Use Ask to tell it something." }
                ?: "Things you ask Allternit to remember show up here as a short summary. Use Ask to tell it something.",
        )
        s.overview.isBlank() -> MemoryBlock(EmptyArtKind.Memory, "No summary yet.", "Allternit can write a short summary of your ${s.entryCount} saved memories.", "Write summary", "memoryWriteSummary") { write() }
        else -> {
            RowGroup(Modifier.padding(top = 6.dp).testTag("memorySummary")) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Overview", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Text(s.overview, color = c.textPrimary, fontSize = 15.sp, lineHeight = 21.sp)
                    s.sections.forEach { (title, body) ->
                        Spacer(Modifier.height(4.dp))
                        Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        Text(body, color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
                    }
                }
            }
            Row(Modifier.padding(horizontal = 20.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(listOfNotNull(ago(s.updatedAt).ifEmpty { null }?.let { "Updated $it" }, if (s.stale) "new memories since" else null).joinToString(" · "), color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.weight(1f))
                Pill("Write summary", "memoryRewriteSummary", icon = DesignR.drawable.ph_arrow_clockwise) { write() }
            }
        }
    }
    error?.let { ErrorLine(it) }
}

@Composable
private fun AskSheet(scope: MemoryBotScope?, onDismiss: () -> Unit, onDone: (AskOutcome) -> Unit) {
    val co = rememberCoroutineScope()
    var text by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LibrarySheet(title = "Ask or update", testTag = "memoryAskSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction(if (busy) "Sending…" else "Send", enabled = text.isNotBlank() && !busy, bold = true, testTag = "memoryAskSend") {
            busy = true; error = null
            co.launch {
                when (val r = MemoryApi.ask(text.trim(), scope)) {
                    is MemLoad.Ready -> onDone(r.data)
                    MemLoad.NoEngine -> error = "Memory needs a running computer or Allternit Cloud. Start one and try again."
                    MemLoad.Old -> error = "Memory summaries need a newer Allternit. Update Allternit to see one."
                    MemLoad.SignedOut -> error = "Sign in to Allternit to see and change your memory."
                    is MemLoad.Failed -> error = r.message
                    MemLoad.Loading -> Unit
                }
                busy = false
            }
        },
    ) {
        Box(Modifier.padding(16.dp)) { LibraryField("", text, "Ask or update: \"forget my old address\"", "memoryAskField", singleLine = false, minHeight = 96) { text = it.take(2000) } }
        error?.let { ErrorLine(it) }
    }
}

@Composable
private fun AddSheet(scope: MemoryBotScope, onDismiss: () -> Unit, onDone: () -> Unit) {
    val co = rememberCoroutineScope()
    var text by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LibrarySheet(title = "New memory", testTag = "botMemoryAddSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction("Remember", enabled = text.isNotBlank() && !busy, bold = true, testTag = "botMemoryRemember") {
            busy = true; error = null
            co.launch {
                when (val r = BotsApi.addMemory(scope.id, text.trim())) {
                    is BotsResult.Ok -> onDone()
                    is BotsResult.Failed -> error = "Couldn't save that. Try again."
                }
                busy = false
            }
        },
    ) {
        Box(Modifier.padding(16.dp)) { LibraryField("", text, "Something ${scope.name} should always know…", "botMemoryDraft", singleLine = false, minHeight = 96) { text = it.take(2000) } }
        error?.let { ErrorLine(it) }
    }
}

// MARK: - Saved (web SavedMemoriesView; bot scope grouped About <bot> / About you)

@Composable
private fun SavedPane(scope: MemoryBotScope?, state: MemLoad<List<SavedEntry>>, query: String, reload: () -> Unit, onNotice: (String) -> Unit) {
    val c = AllternitTheme.colors
    if (MemLoadBlock(state, "Saved memories need a newer Allternit. Update Allternit to see them here.", onRetry = reload)) return
    val all = (state as MemLoad.Ready).data
    if (all.isEmpty()) {
        MemoryBlock(
            EmptyArtKind.Memory, "No saved memories yet.",
            scope?.let { "What ${it.name} learns about itself and about you is saved here. Use Add to save one yourself." }
                ?: "Things you ask Allternit to remember are saved here. Use Ask to tell it something.",
        )
        return
    }
    val q = query.trim()
    val rows = if (q.isEmpty()) all else all.filter { it.text.contains(q, ignoreCase = true) }
    if (rows.isEmpty()) { MemoryBlock(EmptyArtKind.Search, "No memories match \"$q\"."); return }
    val groups = if (scope == null) listOf("Saved memories" to rows) else listOf("About ${scope.name}" to rows.filter { it.store == "bot" }, "About you" to rows.filter { it.store != "bot" })
    groups.forEach { (title, list) ->
        if (list.isEmpty()) return@forEach
        SectionHeader(title)
        RowGroup(Modifier.testTag("memorySaved")) {
            list.forEachIndexed { i, e -> SavedRow(scope, e, reload, onNotice); if (i < list.lastIndex) Hairline() }
        }
    }
    Text("Saved memories: ${rows.size}", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
}

@Composable
private fun SavedRow(scope: MemoryBotScope?, e: SavedEntry, reload: () -> Unit, onNotice: (String) -> Unit) {
    val c = AllternitTheme.colors
    val co = rememberCoroutineScope()
    var open by remember(e.ref) { mutableStateOf(false) }
    var draft by remember(e.ref) { mutableStateOf(e.text) }
    var busy by remember(e.ref) { mutableStateOf<String?>(null) }
    var error by remember(e.ref) { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxWidth().clickable(role = Role.Button, onClickLabel = "Edit memory") { open = !open; draft = e.text; error = null }.padding(horizontal = 16.dp, vertical = 10.dp).testTag("memorySaved_${e.ref}")) {
        if (!open) {
            Text(e.text, color = c.textPrimary, fontSize = 14.5.sp, maxLines = 4, overflow = TextOverflow.Ellipsis)
            ago(e.createdAt).ifEmpty { null }?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.padding(top = 2.dp)) }
        } else {
            LibraryField("Edit memory", draft, "", "memoryEditField_${e.ref}", singleLine = false, minHeight = 72) { draft = it.take(2000) }
            Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Pill(if (busy == "save") "Saving…" else "Save", "memorySave_${e.ref}", primary = true, enabled = draft.isNotBlank() && draft != e.text && busy == null) {
                    busy = "save"
                    co.launch { error = MemoryApi.edit(e, draft.trim()); busy = null; if (error == null) { open = false; reload() } }
                }
                Pill("Cancel", "memoryCancel_${e.ref}") { open = false }
                if (scope != null && e.store == "bot") Pill("Share with every bot", "memoryShare_${e.ref}", icon = DesignR.drawable.ph_globe) {
                    co.launch {
                        val r = MemoryApi.promote(e.id)
                        if (r is ApiResult.Ok) { onNotice("Shared with every bot: \"${e.text.take(60)}\""); open = false; reload() } else error = "Couldn't share that entry."
                    }
                }
            }
            // Forgetting is a hold, never a dialog (the Android pattern for "Forget this memory?").
            HoldButton(if (busy == "forget") "Forgetting…" else "Hold to forget", "memoryForget_${e.ref}", Modifier.padding(top = 8.dp), danger = true, enabled = busy == null) {
                busy = "forget"
                co.launch { error = MemoryApi.forget(e); busy = null; if (error == null) reload() }
            }
            error?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.padding(top = 6.dp)) }
        }
    }
}

// MARK: - Sleep sheet (moved from MemoryPage's Sleep card)

@Composable
private fun SleepSheet(onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val co = rememberCoroutineScope()
    var state by remember { mutableStateOf<MemLoad<JsonObject>>(MemLoad.Loading) }
    var tick by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(tick) { state = MemoryApi.sleepStatus() }
    LibrarySheet(title = "Sleep", testTag = "memorySleepSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        if (!MemLoadBlock(state, "Update Allternit to use Sleep.", onRetry = { tick++ })) {
            val o = (state as MemLoad.Ready).data
            val on = sleepIsOn(o)
            RowGroup(Modifier.padding(vertical = 8.dp)) {
                ToggleRow("Sleep when idle", if (on) "Tidies and links your memories while you are away." else "Off. Memories are kept as they are.", on, "memory_sleep_toggle") { v ->
                    co.launch { val r = MemoryApi.setSleep(v); error = MemoryApi.errorWords(r, "change Sleep"); if (error == null) tick++ }
                }
            }
            Text(sleepLine(state).text, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
        }
        error?.let { ErrorLine(it) }
        Spacer(Modifier.height(16.dp))
    }
}

// MARK: - Behavior sheet (the account's Behavior; a bot's lives on its settings Behavior page)

@Composable
private fun UserBehaviorSheet(onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val co = rememberCoroutineScope()
    var state by remember { mutableStateOf<MemLoad<BotBehavior>>(MemLoad.Loading) }
    var tick by remember { mutableIntStateOf(0) }
    var draft by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var saved by remember { mutableStateOf(false) }
    LaunchedEffect(tick) { state = MemoryApi.userBehavior() }
    fun save(style: JsonObject, optimistic: BotBehavior) {
        val before = (state as? MemLoad.Ready)?.data ?: return
        state = MemLoad.Ready(optimistic); error = null; saved = false
        co.launch {
            val r = MemoryApi.saveUserBehavior(style)
            if (r is ApiResult.Ok) saved = true else { state = MemLoad.Ready(before); error = "Couldn't save. Try again." }
        }
    }
    LibrarySheet(title = "Behavior", testTag = "memoryBehaviorSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        if (!MemLoadBlock(state, "Behavior needs a newer Allternit. Update Allternit to change how Gizzi responds.", onRetry = { tick++ })) {
            val b = (state as MemLoad.Ready).data
            Text("Applies to every bot that has no Behavior of its own.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            SectionHeader("Instructions")
            Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                val text = draft ?: b.instructions
                LibraryField("", text, "Be direct. Lead with the answer, then the reasoning.", "memoryBehaviorInstructions", singleLine = false, minHeight = 96) { draft = it.take(4000) }
                if (draft != null && draft != b.instructions) Row { Spacer(Modifier.weight(1f)); Pill("Save", "memoryBehaviorSave", primary = true) { val d = draft.orEmpty(); draft = null; save(buildJsonObject { put("instructions", d) }, b.copy(instructions = d)) } }
            }
            SectionHeader("Style and tone")
            BehaviorControls(b, "memoryBehavior") { f, stop -> save(buildJsonObject { put(f.wire, stop) }, b.copy(stops = b.stops + (f to stop))) }
            if (error != null) ErrorLine(error!!) else if (saved) Text("Saved", color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
        }
        Spacer(Modifier.height(16.dp))
    }
}

// MARK: - Reflect (web ReflectView, M9 A: story first)

@Composable
private fun ReflectPane(onBack: () -> Unit, onAddComputer: (() -> Unit)?) {
    val c = AllternitTheme.colors
    val co = rememberCoroutineScope()
    var period by remember { mutableStateOf(ReflectPeriod.Month) }
    var state by remember { mutableStateOf<MemLoad<ReflectData>>(MemLoad.Loading) }
    var generating by remember { mutableStateOf(false) }
    var tick by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }
    var deleting by remember { mutableStateOf(false) }
    androidx.activity.compose.BackHandler(onBack = onBack)
    LaunchedEffect(period, tick) { state = MemLoad.Loading; state = MemoryApi.reflect(period) }
    val data = (state as? MemLoad.Ready)?.data
    val story = data?.reflection
    fun generate() {
        generating = true; error = null
        co.launch {
            when (val r = MemoryApi.generateReflect(period)) {
                is MemLoad.Ready -> state = r
                MemLoad.NoEngine -> state = r
                MemLoad.Old -> error = "Writing a reflection needs a newer Gizzi. Update Gizzi on your computer and try again."
                else -> error = "Couldn't write your reflection. Try again."
            }
            generating = false
        }
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.heightIn(min = 44.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onBack).padding(horizontal = 8.dp).semantics { contentDescription = "Back to Memory" }.testTag("reflectBack"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            Text("Reflect", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
        }
        Spacer(Modifier.weight(1f))
        // Reflect controls: the period chip and one refresh; they dim with a spinner while a refresh runs.
        Row(
            Modifier.alpha(if (generating) 0.5f else 1f).clip(CircleShape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), CircleShape).padding(3.dp).testTag("reflectCapsule"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(period.label, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.clip(CircleShape).clickable(enabled = !generating, role = Role.Button) { period = period.next() }.padding(horizontal = 12.dp, vertical = 8.dp).testTag("reflectPeriod"))
            if (story != null) Box(
                Modifier.size(34.dp).clip(CircleShape).clickable(enabled = !generating, role = Role.Button) { generate() }.semantics { contentDescription = "Refresh reflection" }.testTag("reflectRefresh"),
                contentAlignment = Alignment.Center,
            ) {
                if (generating) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
                else Icon(painterResource(DesignR.drawable.ph_arrow_clockwise), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            }
        }
    }
    when {
        // Generating (nothing written yet): the writing drawing, never a plain icon.
        generating && story == null -> MemoryBlock(EmptyArtKind.Writing, "Surfacing themes and patterns…", "This should only take a minute or so.")
        state is MemLoad.NoEngine -> MemoryBlock(
            EmptyArtKind.ConnectScene, "Connect Gizzi on a computer to write your reflection.", "Reflect runs on your computer, the same as Memory and Sleep.",
            if (onAddComputer != null) "Add a computer" else null, "reflectAddComputer", onAddComputer,
        )
        MemLoadBlock(state, "Reflect needs a newer Allternit. Update Allternit to see it.", onRetry = { tick++ }) -> Unit
        story == null -> if ((data?.conversations ?: 0) == 0) MemoryBlock(EmptyArtKind.Envelope, "Nothing to reflect on yet.", "Your past ${period.word} with Gizzi shows up here once you have chatted.")
            else MemoryBlock(EmptyArtKind.Envelope, "A moment to reflect", "Your past ${period.word} with Gizzi, written as a short story.", "Write reflection", "reflectWrite") { generate() }
        else -> Column(Modifier.testTag("reflectReady")) {
            val d = data ?: return@Column
            // Refreshing: the old reflection stays under shimmer lines while the new one is written.
            if (generating) SkeletonRows(2, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), rowHeight = 16.dp)
            Column(Modifier.alpha(if (generating) 0.45f else 1f).padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(story.title ?: "Your past ${period.word}", color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                Text(story.text, color = c.textPrimary, fontSize = 15.sp, lineHeight = 22.sp)
            }
            if (story.topics.isNotEmpty()) {
                SectionHeader("What you used Gizzi for")
                RowGroup {
                    story.topics.forEachIndexed { i, (label, pct, desc) ->
                        Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row { Text(label, color = c.textPrimary, fontSize = 14.5.sp, modifier = Modifier.weight(1f)); Text("${pct.toInt()}%", color = c.textSecondary, fontSize = 13.sp) }
                            Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(c.borderSubtle)) {
                                Box(Modifier.fillMaxWidth((pct / 100.0).toFloat().coerceIn(0f, 1f)).height(4.dp).clip(CircleShape).background(c.textSecondary))
                            }
                            if (!desc.isNullOrBlank()) Text(desc, color = c.textSecondary, fontSize = 12.5.sp)
                        }
                        if (i < story.topics.lastIndex) Hairline()
                    }
                }
            }
            if (story.prompts.isNotEmpty()) {
                RowGroup(Modifier.padding(top = 8.dp)) {
                    story.prompts.forEachIndexed { i, p -> Text(p, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp)); if (i < story.prompts.lastIndex) Hairline() }
                }
            }
            SectionHeader("Your time with Gizzi")
            RowGroup {
                NavRow("Most active day", null, d.mostActiveDay ?: "None yet", "reflectActiveDay", last = false) {}
                NavRow("Peak hour", null, d.peakHour?.let { h -> "%d:00".format(h) } ?: "None yet", "reflectPeakHour", last = false) {}
                NavRow("Conversations", null, d.conversations.toString(), "reflectConversations", last = false) {}
                NavRow("Days active", null, "${d.daysActive} of ${d.daysInPeriod}", "reflectDays") {}
            }
            SectionHeader("Stored reflections")
            Column(Modifier.padding(horizontal = 16.dp)) {
                Text("Delete every stored reflection?", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(bottom = 6.dp))
                HoldButton(if (deleting) "Deleting…" else "Hold to delete", "reflectDelete", danger = true, enabled = !deleting) {
                    deleting = true
                    co.launch {
                        val r = MemoryApi.deleteReflections()
                        error = when {
                            r is ApiResult.Ok -> null
                            r is ApiResult.HttpError && r.status == 503 -> "Your reflections are kept on your computer. Connect Gizzi on a computer to delete them."
                            else -> "Couldn't delete your reflections. Try again."
                        }
                        deleting = false
                        if (error == null) tick++
                    }
                }
            }
        }
    }
    error?.let { ErrorLine(it) }
}
