package com.allternit.feature.projects

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.InlineEmpty
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.FilterLabel
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject

// MARK: - Model (iOS ProjectPadStore: ProjectPad, PadTile, PadData)

enum class PadSize(val label: String) { S("Small"), M("Medium"), L("Large"), W("Wide") }

enum class PadTileId(val raw: String, val title: String, val style: Boolean, val defaultSize: PadSize) {
    Decision("decision", "Your decision", true, PadSize.M), Countdown("countdown", "Countdown", true, PadSize.S),
    Progress("progress", "Progress", true, PadSize.S), Team("team", "Team", true, PadSize.M), Chart("chart", "Activity", true, PadSize.S),
    Schedule("schedule", "Schedule", true, PadSize.M), Files("files", "Files", true, PadSize.M), Activity("activity", "Latest changes", true, PadSize.L),
    Actions("actions", "Quick actions", false, PadSize.M), Links("links", "Links", false, PadSize.M), Notes("notes", "Notes", false, PadSize.M),
    Checklist("checklist", "Checklist", false, PadSize.L), Threads("threads", "Threads", false, PadSize.M);

    companion object { fun of(raw: String?) = entries.firstOrNull { it.raw == raw } }
}

data class PadTile(val id: PadTileId, val size: PadSize)
data class PadLink(val title: String, val url: String)
data class PadCheck(val id: String, val text: String, val done: Boolean)
data class PadAction(val id: String, val kind: String, val label: String, val value: String)

data class ProjectPad(
    val view: String = "pad",
    val layout: String = "pad",
    val colors: String = "quiet",
    val template: String? = null,
    val tiles: List<PadTile> = emptyList(),
    val notes: String = "",
    val links: List<PadLink> = emptyList(),
    val checklist: List<PadCheck> = emptyList(),
    val actions: List<PadAction> = emptyList(),
    val updatedAt: Long = 0,
    /** Fields this app does not edit (hidden, and anything newer) ride along unchanged. */
    val extra: JsonObject = JsonObject(emptyMap()),
    val extraData: JsonObject = JsonObject(emptyMap()),
) {
    fun toJson(): JsonObject = buildJsonObject {
        extra.forEach { (k, v) -> put(k, v) }
        put("v", 1); put("view", view); put("layout", layout); put("colors", colors)
        if (extra["hidden"] == null) putJsonArray("hidden") {}
        if (template == null) put("template", JsonNull) else put("template", template)
        putJsonArray("tiles") { tiles.take(24).forEach { t -> add(buildJsonObject { put("id", t.id.raw); put("size", t.size.name) }) } }
        putJsonObject("data") {
            extraData.forEach { (k, v) -> put(k, v) }
            put("notes", notes.take(4000))
            putJsonArray("links") { links.take(20).forEach { l -> add(buildJsonObject { put("title", l.title.take(80)); put("url", l.url.take(2048)) }) } }
            putJsonArray("checklist") { checklist.take(50).forEach { c -> add(buildJsonObject { put("id", c.id.take(40)); put("text", c.text.take(200)); put("done", c.done) }) } }
            putJsonArray("actions") { actions.take(12).forEach { a -> add(buildJsonObject { put("id", a.id.take(40)); put("kind", a.kind); put("label", a.label.take(40)); put("value", a.value.take(2048)) }) } }
        }
        put("updatedAt", updatedAt)
    }

    /** A Style layout (one of the 10 Styles) draws the dashboard instead of the free grid. */
    val isStyle: Boolean get() = layout != "pad"

    companion object {
        fun from(o: JsonObject?): ProjectPad? {
            o ?: return null
            val data = o.child("data")
            return ProjectPad(
                view = o.str("view") ?: "pad", layout = o.str("layout") ?: "pad", colors = o.str("colors") ?: "quiet", template = o.str("template"),
                tiles = o.list("tiles").mapNotNull { t -> PadTileId.of(t.str("id"))?.let { id -> PadTile(id, PadSize.entries.firstOrNull { it.name == t.str("size") } ?: id.defaultSize) } },
                notes = data.str("notes") ?: "",
                links = data.list("links").mapNotNull { l -> l.str("url")?.let { PadLink(l.str("title") ?: it, it) } },
                checklist = data.list("checklist").mapNotNull { c -> c.str("id")?.let { PadCheck(it, c.str("text") ?: "", c.bool("done") ?: false) } },
                actions = data.list("actions").mapNotNull { a -> a.str("id")?.let { PadAction(it, a.str("kind") ?: "link", a.str("label") ?: "", a.str("value") ?: "") } },
                updatedAt = o.num("updatedAt")?.toLong() ?: 0,
                extraData = JsonObject(data.orEmpty().filterKeys { it !in setOf("notes", "links", "checklist", "actions") }),
                extra = JsonObject(o.filterKeys { it !in setOf("v", "view", "layout", "colors", "template", "tiles", "data", "updatedAt") }),
            )
        }
    }
}

/** iOS PadTemplate.builtIns (order and tiles verbatim). */
data class PadTemplate(val id: String, val name: String, val blurb: String, val tiles: List<PadTile>, val actions: List<PadAction> = emptyList())

private fun t(id: PadTileId, size: PadSize) = PadTile(id, size)

val builtInPadTemplates = listOf(
    PadTemplate("launch", "Launch", "Decisions, countdown and the launch list", listOf(t(PadTileId.Decision, PadSize.M), t(PadTileId.Countdown, PadSize.S), t(PadTileId.Progress, PadSize.S), t(PadTileId.Checklist, PadSize.L), t(PadTileId.Schedule, PadSize.M), t(PadTileId.Actions, PadSize.M))),
    PadTemplate("client", "Client work", "What the client needs, files and notes", listOf(t(PadTileId.Decision, PadSize.M), t(PadTileId.Progress, PadSize.S), t(PadTileId.Schedule, PadSize.S), t(PadTileId.Files, PadSize.M), t(PadTileId.Notes, PadSize.M), t(PadTileId.Links, PadSize.W))),
    PadTemplate("build", "Build", "Agents, changes and run buttons", listOf(t(PadTileId.Decision, PadSize.M), t(PadTileId.Actions, PadSize.M), t(PadTileId.Activity, PadSize.L), t(PadTileId.Team, PadSize.M), t(PadTileId.Progress, PadSize.S), t(PadTileId.Chart, PadSize.S))),
    PadTemplate("research", "Research", "Notes, sources and threads", listOf(t(PadTileId.Notes, PadSize.L), t(PadTileId.Threads, PadSize.M), t(PadTileId.Links, PadSize.M), t(PadTileId.Files, PadSize.W))),
    PadTemplate("launchpad", "Launchpad", "Your buttons and links, nothing else", listOf(t(PadTileId.Actions, PadSize.W), t(PadTileId.Links, PadSize.M), t(PadTileId.Notes, PadSize.M), t(PadTileId.Threads, PadSize.W))),
)

/** Default template per mode (chat research, code build, design client, bot launchpad). */
internal fun builtInDefault(mode: ProjectMode): PadTemplate {
    val id = when (mode) { ProjectMode.Chat -> "research"; ProjectMode.Code -> "build"; ProjectMode.Design -> "client"; ProjectMode.Bot -> "launchpad" }
    return builtInPadTemplates.first { it.id == id }
}

/** What a new project shows; [tpl] is the person's own choice for the mode. */
fun defaultPad(mode: ProjectMode, tpl: PadTemplate = builtInDefault(mode)): ProjectPad {
    return ProjectPad(template = tpl.id, tiles = tpl.tiles, actions = tpl.actions)
}

/** The tiles for a description (allternit-ai tilesForPrompt with `pad: true`). Vague words get the main four. */
internal fun tilesForPrompt(words: String): List<PadTileId> {
    val text = words.lowercase()
    return PROMPT_RULES.filter { (_, rule) -> rule.containsMatchIn(text) }.map { it.first }
        .ifEmpty { listOf(PadTileId.Decision, PadTileId.Countdown, PadTileId.Progress, PadTileId.Schedule) }
}

private val PROMPT_RULES = listOf(
    PadTileId.Decision to Regex("decision|decide|needs? me|needs? you|approv|blocker|waiting"),
    PadTileId.Countdown to Regex("countdown|deadline|due|launch|days? left"),
    PadTileId.Schedule to Regex("date|schedule|calendar|deadline|upcoming|coming up|routine"),
    PadTileId.Progress to Regex("progress|steps?|percent|how far|done"),
    PadTileId.Team to Regex("team|bots?|who|people|crew"),
    PadTileId.Chart to Regex("chart|graph|activity|numbers?|trend"),
    PadTileId.Files to Regex("files?|made|artifacts?|documents?|docs?|assets?"),
    PadTileId.Activity to Regex("changes?|log|latest|feed|stream|history"),
    PadTileId.Actions to Regex("quick actions?|\\bactions?\\b|\\bbuttons?\\b|shortcuts?"),
    PadTileId.Links to Regex("\\blinks?\\b|\\burls?\\b|bookmarks?|websites?|\\bsites?\\b"),
    PadTileId.Notes to Regex("\\bnotes?\\b|\\bmemos?\\b|\\bjot|scratch ?pad|write ?down"),
    PadTileId.Checklist to Regex("check ?list|to-?dos?\\b|\\btasks?\\b|tick off"),
    PadTileId.Threads to Regex("\\bthreads?\\b|\\bchats?\\b|conversations?|messages?"),
)

/** iOS ProjectColorSet: the six presets and their main colour. */
val padColorSets = listOf(
    "quiet" to ("Quiet orange" to Color(0xFFC8451F)), "blue" to ("Quiet blue" to Color(0xFF2F54EB)), "green" to ("Quiet green" to Color(0xFF0F7F57)),
    "mono" to ("Black and white" to Color(0xFF3A3D45)), "bright" to ("Bright" to Color(0xFFE5484D)), "sunset" to ("Sunset" to Color(0xFFF76B15)),
)

fun padAccent(colors: String): Color =
    padColorSets.firstOrNull { it.first == colors }?.second?.second
        ?: colors.split(",").firstOrNull()?.takeIf { it.startsWith("#") }?.let { hexColor(it) }
        ?: Color(0xFFC8451F)

// MARK: - Store (GET/PUT project-pad/<scope>, local copy, 400 ms debounce, last write wins)

class ProjectPadStore(private val context: Context, private val scope: String, private val mode: ProjectMode) {
    var pad by mutableStateOf(defaultPad(mode).copy(view = "al")); private set
    var status by mutableStateOf<String?>(null); private set
    var error by mutableStateOf<String?>(null); private set
    var signedOut by mutableStateOf(false); private set
    private var pending: Job? = null
    private var supportsAl = false
    private val owner = com.allternit.feature.artifacts.WorkspaceRuntime.accountKey
    private val selection = com.allternit.feature.artifacts.WorkspaceRuntime.selection
    private val accountEpoch = com.allternit.core.api.DeletionReceipts.epoch()
    private var runtimeId: String? by mutableStateOf(null)
    /** A change can be kept: someone is signed in and this pad's computer is known. */
    val canEdit: Boolean get() = !signedOut && runtimeId != null && currentContext()
    private val prefs get() = context.getSharedPreferences("allternit_pads", Context.MODE_PRIVATE)
    private val legacyKey get() = "allternit.pad.v1.$scope"
    private val localKey get() = "allternit.pad.v2.${owner.orEmpty()}.${runtimeId.orEmpty()}.$scope"
    val localDeleteScope get() = "$owner:$scope:${runtimeId ?: selection}"
    private val path get() = "project-pad/" + java.net.URLEncoder.encode(scope, "UTF-8").replace("+", "%20")
    private fun currentContext() = owner != null && owner == com.allternit.feature.artifacts.WorkspaceRuntime.accountKey && selection == com.allternit.feature.artifacts.WorkspaceRuntime.selection && accountEpoch == com.allternit.core.api.DeletionReceipts.epoch()
    private fun cached(key: String) = prefs.getString(key, null)?.let { runCatching { ApiJson.default.parseToJsonElement(it) as? JsonObject }.getOrNull() }
    private suspend fun bind(): Boolean {
        if (!currentContext()) return false
        if (runtimeId != null) return true
        val result = com.allternit.feature.artifacts.WorkspaceRuntime.resolveRuntime?.invoke()
        if (!currentContext()) return false
        runtimeId = (result as? ApiResult.Ok)?.value
        return runtimeId != null
    }
    private suspend fun request(method: String, body: JsonObject? = null): ApiResult<kotlinx.serialization.json.JsonElement> {
        if (!currentContext() || runtimeId == null) return ApiResult.HttpError(409, "context_changed", "The account or selected computer changed. Reopen the project.")
        return com.allternit.feature.artifacts.WorkspaceRuntime.onRuntime(runtimeId, method, path, body)
    }

    suspend fun load() {
        pending?.cancel()
        supportsAl = false // Every load/restart/downgrade re-negotiates; never reuse another computer's capability.
        if (!bind()) { status = "Connect and select your computer to load its pad."; return }
        val localRaw = cached(localKey)
        localRaw?.let { ProjectPad.from(it) }?.let { pad = it }
        when (val r = request("GET")) {
            is ApiResult.Ok -> {
                if (!currentContext()) return
                signedOut = false
                supportsAl = (r.value.obj?.get("supported_views") as? JsonArray)?.any { (it as? kotlinx.serialization.json.JsonPrimitive)?.content == "al" } == true
                val raw = r.value.obj.child("pad")
                if (raw != null) {
                    // An unbound legacy cache may only supply a view preference after the complete remote echo confirms its data.
                    val merged = ProjectPadNegotiation.merge(localRaw ?: cached(legacyKey), raw, supportsAl)
                    val remote = ProjectPad.from(merged)
                    if (remote != null) { pad = remote; writeLocal(remote); status = null; error = null }
                    else error = "The runtime sent a pad this app could not read."
                } else if (r.value.obj?.get("pad") != null && r.value.obj?.get("pad") !is JsonNull) error = "The runtime sent a pad this app could not read."
                else {
                    // A new project starts with the template picked for its kind in Customize.
                    if (localRaw == null) {
                        val mine = PadTemplatesClient().also { it.load() }.defaultTemplate(mode)
                        if (!currentContext()) return
                        // A change made while that was read stays.
                        if (cached(localKey) == null) pad = defaultPad(mode, mine).copy(view = pad.view)
                    }
                    put(pad)
                } // Never upload an unbound legacy cache into a different account/runtime.
            }
            is ApiResult.HttpError -> if (currentContext()) setStatus(r.status, loading = true)
            else -> if (currentContext()) status = "Saved on this device only. Connect a computer to sync."
        }
    }

    private fun setStatus(code: Int, loading: Boolean) {
        when (code) {
            503 -> status = "Saved on this device only. Connect a computer to sync."
            404 -> status = "Update your computer to sync pads."
            401, 403 -> { signedOut = true; status = "Sign in to customize" }
            else -> error = if (loading) "The pad could not be loaded. It shows what this device has." else "The pad could not be synced. It is saved on this device."
        }
    }

    private fun writeLocal(p: ProjectPad) { prefs.edit().putString(localKey, p.toJson().toString()).apply() }

    /** Shows the change at once, keeps it locally, PUTs it 400 ms later (the newest change wins). */
    fun save(next: ProjectPad, launcher: kotlinx.coroutines.CoroutineScope) {
        if (signedOut || !currentContext() || runtimeId == null) return
        val stamped = next.copy(updatedAt = System.currentTimeMillis())
        pad = stamped
        writeLocal(stamped)
        pending?.cancel()
        pending = launcher.launch { delay(400); put(stamped) }
    }

    private suspend fun put(p: ProjectPad) {
        supportsAl = false
        if (!currentContext() || !bind()) return
        // A supporting runtime can restart/downgrade while this screen stays open: negotiate again before every PUT.
        val capability = request("GET")
        if (!currentContext()) return
        if (capability !is ApiResult.Ok) {
            if (capability is ApiResult.HttpError) setStatus(capability.status, loading = false)
            else status = "Saved on this device only. Connect a computer to sync."
            return
        }
        supportsAl = (capability.value.obj?.get("supported_views") as? JsonArray)?.any { (it as? kotlinx.serialization.json.JsonPrimitive)?.content == "al" } == true
        val wire = ProjectPadNegotiation.wire(p.toJson(), supportsAl)
        when (val r = request("PUT", buildJsonObject { put("pad", wire) })) {
            is ApiResult.Ok -> if (currentContext()) { status = null; error = null }
            is ApiResult.HttpError -> if (currentContext()) setStatus(r.status, loading = false)
            else -> if (currentContext()) status = "Saved on this device only. Connect a computer to sync."
        }
    }

    companion object {
        /** `project:<mode>:<id>` (runtime regex `^project:[a-z]{2,16}:[A-Za-z0-9_.:-]{1,128}$`). */
        fun scope(mode: ProjectMode, id: String) = "project:${mode.appearanceMode}:$id"
    }
}

// MARK: - Pad card (iOS ProjectPadCard + ProjectTabCard + ProjectPadView)

/** What the pad's live tiles read: the project's threads and files. */
data class PadBoardData(
    val threads: List<ProjectSession>,
    val files: List<String>,
    val needsYou: Int = 0,
    /** The board the Style tiles read (iOS ProjectBoardData). */
    val board: ProjectBoardData = ProjectBoardData(null, emptyList(), files),
    val onOpenStatus: () -> Unit = {},
)

@Composable
fun ProjectPadCard(
    title: String,
    mode: ProjectMode,
    store: ProjectPadStore,
    folderColor: Color,
    data: PadBoardData,
    onEdit: () -> Unit,
    onOpenThread: (String) -> Unit,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val pad = store.pad
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).testTag("projectPadCard")) {
        Box(Modifier.fillMaxWidth().height(3.dp).background(folderColor))
        Row(
            Modifier.fillMaxWidth().heightIn(min = 34.dp).background(folderColor.copy(alpha = 0.22f)).padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Column(Modifier.weight(1f)) {
                Text(title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(mode.label, color = c.textSecondary, fontSize = 12.sp)
            }
            // Preserve a synced Al choice in the model while this pad-only card displays Pad.
            PillRow(listOf("pad", "list"), if (pad.view == "al") "pad" else pad.view, { if (it == "pad") "Pad" else "List" }, { "projectPadView$it" }) { v -> store.save(pad.copy(view = v), scope) }
            if (!store.signedOut) {
                Text(
                    "Edit", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(CircleShape).background(c.fillNeutral).testTag("projectPadEdit").clickable(onClick = onEdit)
                        .semantics { contentDescription = "Edit pad" }.padding(horizontal = 12.dp, vertical = 8.dp),
                )
            }
        }
        if (data.needsYou > 0) {
            Text("Needs you · ${data.needsYou}", color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.padding(12.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(10.dp))
        }
        Column(Modifier.fillMaxWidth().background(c.bgPanel).background(folderColor.copy(alpha = 0.05f)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (pad.view == "list") {
                ListGroup("Needs you", if (data.needsYou == 0) listOf() else listOf("${data.needsYou} waiting"), "Nothing needs you", art = EmptyArtKind.Bell)
                ListGroup("Threads", data.threads.take(8).map { it.name.ifEmpty { "Untitled" } }, "No threads yet", art = EmptyArtKind.Envelope)
                ListGroup("Files", data.files, "No files yet", art = EmptyArtKind.Sheets)
            } else if (pad.isStyle) {
                ProjectStyleDashboard(pad, data.board, data.onOpenStatus)
            } else if (pad.tiles.isEmpty()) {
                InlineEmpty(if (store.signedOut) "No tiles yet." else "No tiles yet. Choose Edit to add some.", art = EmptyArtKind.Sheets)
            } else {
                // Phones use 2 columns: S takes 1, M / L / W take the row (iOS PadFlowLayout on a phone).
                val rows = mutableListOf<List<PadTile>>()
                var pendingSmall: PadTile? = null
                pad.tiles.forEach { tile ->
                    if (tile.size == PadSize.S) {
                        if (pendingSmall == null) pendingSmall = tile else { rows += listOf(pendingSmall!!, tile); pendingSmall = null }
                    } else {
                        pendingSmall?.let { rows += listOf(it); pendingSmall = null }
                        rows += listOf(tile)
                    }
                }
                pendingSmall?.let { rows += listOf(it) }
                rows.forEach { row ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        row.forEach { tile ->
                            PadTileCard(tile, pad, store, data, Modifier.weight(1f), onOpenThread = onOpenThread, onOpenLink = { com.allternit.feature.artifacts.openUrlExternally(context, it) })
                        }
                        if (row.size == 1 && row[0].size == PadSize.S) Spacer(Modifier.weight(1f))
                    }
                }
            }
            (store.status ?: store.error)?.let { Text(it, color = c.textTertiary, fontSize = 12.sp, softWrap = true, modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp)) }
        }
    }
}

@Composable
private fun ListGroup(title: String, rows: List<String>, empty: String, art: EmptyArtKind? = null) {
    val c = AllternitTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(title, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        if (rows.isEmpty()) InlineEmpty(empty, art = art)
        rows.forEach { Text(it, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
    }
}

@Composable
private fun PadTileCard(tile: PadTile, pad: ProjectPad, store: ProjectPadStore, data: PadBoardData, modifier: Modifier, onOpenThread: (String) -> Unit, onOpenLink: (String) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val readOnly = store.signedOut
    if (tile.id.style) {
        // iOS draws a Style tile with ProjectDashboardView (Bento) holding only that tile.
        StyleTile(tile.id, data.board, pad.colors, modifier, onOpenStatus = data.onOpenStatus)
        return
    }
    Column(
        modifier.heightIn(min = if (tile.size == PadSize.L) 220.dp else 110.dp).clip(RoundedCornerShape(20.dp)).background(c.bgPanel)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(20.dp)).padding(16.dp).testTag("padTile${tile.id.raw}"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(tile.id.title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
        when (tile.id) {
            PadTileId.Notes -> {
                var text by remember(pad.notes) { mutableStateOf(pad.notes) }
                var job by remember { mutableStateOf<Job?>(null) }
                if (readOnly) { if (pad.notes.isEmpty()) InlineEmpty("No notes yet.", art = EmptyArtKind.Sheets) else Text(pad.notes, color = c.textSecondary, fontSize = 14.sp) }
                else {
                    Box(Modifier.fillMaxWidth().heightIn(min = 88.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(10.dp)) {
                        if (text.isEmpty()) Text("No notes yet. Write anything this project should remember.", color = c.textTertiary, fontSize = 14.sp)
                        BasicTextField(
                            text, { v -> text = v.take(4000); job?.cancel(); job = scope.launch { delay(500); store.save(store.pad.copy(notes = text), scope) } },
                            textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp), cursorBrush = SolidColor(c.textPrimary),
                            modifier = Modifier.fillMaxWidth().testTag("padNotes"),
                        )
                    }
                    if (4000 - text.length <= 400) Text("${4000 - text.length} characters left", color = c.textTertiary, fontSize = 12.sp)
                }
            }
            PadTileId.Links -> {
                if (pad.links.isEmpty()) InlineEmpty("No links yet. Add the sites this project uses.", art = EmptyArtKind.Sheets)
                pad.links.forEachIndexed { i, l ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(l.title, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f).heightIn(min = 44.dp).clickable { onOpenLink(l.url) }.padding(vertical = 12.dp))
                        if (!readOnly) LibraryIconButton(DesignR.drawable.ph_x, "Remove link ${l.title}", iconSize = 14, localCancellationKey = "${store.localDeleteScope}:link:${l.url}:${l.title}") { store.save(store.pad.copy(links = store.pad.links.toMutableList().apply { remove(l) }), scope) }
                    }
                }
                if (!readOnly) AddLinkRow(pad.links.size >= 20) { title, url -> store.save(store.pad.copy(links = store.pad.links + PadLink(title.ifBlank { url }, url)), scope) }
            }
            PadTileId.Checklist -> {
                val done = pad.checklist.count { it.done }
                Text("$done of ${pad.checklist.size} done", color = c.textTertiary, fontSize = 12.sp)
                if (pad.checklist.isEmpty()) InlineEmpty("Nothing on the list yet.", art = EmptyArtKind.Sheets)
                pad.checklist.forEach { item ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 40.dp).clickable(enabled = !readOnly) {
                            store.save(store.pad.copy(checklist = store.pad.checklist.map { if (it.id == item.id) it.copy(done = !it.done) else it }), scope)
                        },
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(painterResource(if (item.done) DesignR.drawable.ph_check_circle_fill else DesignR.drawable.ph_check), null, tint = if (item.done) c.accentPrimary else c.textTertiary, modifier = Modifier.size(18.dp))
                        Text(item.text, color = if (item.done) c.textTertiary else c.textPrimary, fontSize = 14.sp)
                    }
                }
                if (!readOnly) {
                    if (pad.checklist.size >= 50) Text("Up to 50 items.", color = c.textTertiary, fontSize = 12.sp)
                    else InlineAdd("Add an item", "padChecklistAdd") { text -> store.save(store.pad.copy(checklist = store.pad.checklist + PadCheck("c" + System.currentTimeMillis().toString(36), text.take(200), false)), scope) }
                }
            }
            PadTileId.Actions -> {
                if (pad.actions.isEmpty()) InlineEmpty("No quick actions yet. Add a button that opens a thread or a link.", art = EmptyArtKind.Envelope)
                pad.actions.forEach { a ->
                    Text(
                        a.label, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                            .clickable { if (a.kind == "thread") onOpenThread(a.value) else onOpenLink(a.value) }.padding(12.dp),
                    )
                }
                if (!readOnly && pad.actions.size < 12) AddLinkRow(false, buttonTitle = "Add action", nameLabel = "Button name") { title, url ->
                    if (title.isNotBlank()) store.save(store.pad.copy(actions = store.pad.actions + PadAction("a" + System.currentTimeMillis().toString(36), "link", title, url)), scope)
                }
                if (pad.actions.size >= 12) Text("Up to 12 actions.", color = c.textTertiary, fontSize = 12.sp)
            }
            PadTileId.Threads -> {
                val shown = data.threads.sortedByDescending { it.updatedAt }.take(if (tile.size == PadSize.L) 8 else 4)
                if (shown.isEmpty()) InlineEmpty("No threads yet.", art = EmptyArtKind.Envelope)
                shown.forEach { s ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 40.dp).clickable { onOpenThread(s.id) }, verticalAlignment = Alignment.CenterVertically) {
                        Text(s.name.ifEmpty { "Untitled" }, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text(relativeTime(s.updatedAt), color = c.textTertiary, fontSize = 12.sp)
                    }
                }
            }
            else -> Unit
        }
    }
}

@Composable
private fun InlineAdd(placeholder: String, tag: String, onAdd: (String) -> Unit) {
    val c = AllternitTheme.colors
    var text by remember { mutableStateOf("") }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(10.dp)) {
            if (text.isEmpty()) Text(placeholder, color = c.textTertiary, fontSize = 14.sp)
            BasicTextField(text, { text = it }, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp), cursorBrush = SolidColor(c.textPrimary), modifier = Modifier.fillMaxWidth().testTag(tag))
        }
        TextButton(enabled = text.isNotBlank(), onClick = { onAdd(text.trim()); text = "" }) { Text("Add") }
    }
}

/** "Add link": Name (optional) + https:// (iOS PadLinkForm), with the iOS address check. */
@Composable
private fun AddLinkRow(full: Boolean, buttonTitle: String = "Add link", nameLabel: String = "Name (optional)", onAdd: (String, String) -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var url by remember { mutableStateOf("") }
    var err by remember { mutableStateOf<String?>(null) }
    if (full) { Text("Up to 20 links.", color = c.textTertiary, fontSize = 12.sp); return }
    if (!open) { TextButton(onClick = { open = true }) { Text(buttonTitle) }; return }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        com.allternit.feature.artifacts.LibraryField("", name, nameLabel, "padLinkName") { name = it }
        com.allternit.feature.artifacts.LibraryField("", url, "https://", "padLinkUrl") { url = it }
        err?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp) }
        Row {
            TextButton(onClick = { open = false; name = ""; url = ""; err = null }) { Text("Cancel") }
            TextButton(onClick = {
                val u = url.trim()
                val ok = (u.startsWith("https://") || u.startsWith("http://")) && android.net.Uri.parse(u).host?.contains('.') == true
                if (!ok) err = "Enter a full web address, like https://example.com." else { onAdd(name.trim(), u); open = false; name = ""; url = ""; err = null }
            }) { Text("Add") }
        }
    }
}

// MARK: - Pad edit sheet: the order and size of the tiles (iOS PadEditSheet). The rest is in Customize.

@Composable
fun PadEditSheet(store: ProjectPadStore, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val pad = store.pad
    LibrarySheet(
        "Edit tiles", "padEditSheet", onDismiss = onDismiss,
        trailing = LibrarySheetAction("Done", bold = true, testTag = "padEditDone", onClick = onDismiss),
    ) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 28.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (pad.isStyle) {
                Text("This page style places its tiles itself. Choose which ones show in Customize.", color = c.textSecondary, fontSize = 14.sp)
                TextButton(onClick = { store.save(pad.copy(layout = "pad"), scope) }) { Text("Go back to the free pad") }
            } else {
                pad.tiles.forEachIndexed { i, tile ->
                    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(10.dp).testTag("padEditTile${tile.id.raw}")) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(tile.id.title, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                            LibraryIconButton(DesignR.drawable.ph_arrow_up, "Move up", enabled = i > 0, iconSize = 16) { store.save(pad.copy(tiles = pad.tiles.toMutableList().apply { add(i - 1, removeAt(i)) }), scope) }
                            LibraryIconButton(DesignR.drawable.ph_arrow_down, "Move down", enabled = i < pad.tiles.size - 1, iconSize = 16) { store.save(pad.copy(tiles = pad.tiles.toMutableList().apply { add(i + 1, removeAt(i)) }), scope) }
                            LibraryIconButton(DesignR.drawable.ph_trash, "Remove ${tile.id.title}", iconSize = 16, localCancellationKey = "${store.localDeleteScope}:tile:${tile.id.raw}:${tile.size}") { store.save(store.pad.copy(tiles = store.pad.tiles.toMutableList().apply { remove(tile) }), scope) }
                        }
                        PillRow(PadSize.entries, tile.size, { it.label }, { "padSize${tile.id.raw}${it.name}" }) { s ->
                            store.save(pad.copy(tiles = pad.tiles.mapIndexed { j, t -> if (j == i) t.copy(size = s) else t }), scope)
                        }
                    }
                }
                val missing = PadTileId.entries.filter { id -> pad.tiles.none { it.id == id } }
                if (missing.isNotEmpty() && pad.tiles.size < 24) {
                    FilterLabel("Add tile")
                    missing.forEach { id ->
                        com.allternit.feature.artifacts.LibraryRowButton("Add ${id.title}", DesignR.drawable.ph_plus, "padAdd${id.raw}") {
                            store.save(pad.copy(tiles = pad.tiles + PadTile(id, id.defaultSize)), scope)
                        }
                    }
                }
                Text("Up to 24 tiles. Templates, styles and colours are in Customize.", color = c.textTertiary, fontSize = 12.sp)
            }
            (store.status ?: store.error)?.let { Text(it, color = c.textTertiary, fontSize = 12.sp, softWrap = true, modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp)) }
        }
    }
}

/**
 * The account's saved pad templates (iOS PadTemplatesClient + PadTemplatesStore):
 * `GET/PUT {cloud}/api/v1/account/pad-templates` with `{ templates, modeDefaults }`. A save keeps
 * every other field of the doc (modeDefaults) and adds the new template first (at most 24).
 */
internal class PadTemplatesClient {
    var templates by mutableStateOf<List<PadTemplate>>(emptyList()); private set
    var loading by mutableStateOf(false); private set
    var loaded by mutableStateOf(false); private set
    var saving by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    var message by mutableStateOf<String?>(null); private set
    /** Why the last "New projects start with" pick did not save. */
    var defaultsProblem by mutableStateOf<String?>(null); private set
    private var doc: JsonObject by mutableStateOf(JsonObject(emptyMap()))

    /** What a new project of [mode] starts with: the person's choice, else the built-in one. */
    fun defaultTemplate(mode: ProjectMode): PadTemplate {
        val id = doc.child("modeDefaults").str(mode.raw)
        return (builtInPadTemplates + templates).firstOrNull { it.id == id } ?: builtInDefault(mode)
    }

    private val url get() = LibraryNet.config.cloudBaseUrl.newBuilder().addPathSegments("api/v1/account/pad-templates").build()

    private fun parse(o: JsonObject): List<PadTemplate> = o.list("templates").mapNotNull { t ->
        val id = t.str("id") ?: return@mapNotNull null
        PadTemplate(id, t.str("name") ?: "Template", t.str("blurb").orEmpty(),
            t.list("tiles").mapNotNull { tile -> PadTileId.of(tile.str("id"))?.let { tid -> PadTile(tid, PadSize.entries.firstOrNull { it.name == tile.str("size") } ?: tid.defaultSize) } },
            t.list("actions").mapNotNull { a -> a.str("id")?.let { PadAction(it, a.str("kind") ?: "link", a.str("label") ?: "", a.str("value") ?: "") } })
    }

    suspend fun load() {
        loading = true
        error = null
        when (val r = com.allternit.core.api.ApiCall.execute(LibraryNet.okHttp, ApiJson.default, com.allternit.core.api.ApiCall.request("GET", url, null), JsonObject.serializer())) {
            is ApiResult.Ok -> { doc = r.value; templates = parse(r.value); loaded = true }
            is ApiResult.HttpError -> error = if (r.status == 401 || r.status == 403) "Sign in to save templates to your account." else "Could not load your templates"
            else -> error = "Could not load your templates"
        }
        loading = false
    }

    /** What shows is what is saved, so a refusal only needs saying. */
    suspend fun setDefault(mode: ProjectMode, id: String) {
        val defaults = JsonObject(ProjectMode.entries.associate { it.raw to kotlinx.serialization.json.JsonPrimitive(if (it == mode) id else defaultTemplate(it).id) })
        put(JsonObject(doc + ("modeDefaults" to defaults)), done = null, failed = "That did not save. Try again.")
        defaultsProblem = message
        message = null
    }

    suspend fun save(name: String, tiles: List<PadTile>, actions: List<PadAction>) {
        val entry = buildJsonObject {
            put("id", "user-" + java.util.UUID.randomUUID().toString().lowercase())
            put("name", name.take(40))
            put("createdAt", System.currentTimeMillis())
            putJsonArray("actions") { actions.forEach { a -> add(buildJsonObject { put("id", a.id); put("kind", a.kind); put("label", a.label); put("value", a.value) }) } }
            putJsonArray("tiles") { tiles.take(24).forEach { t -> add(buildJsonObject { put("id", t.id.raw); put("size", t.size.name) }) } }
        }
        val list = listOf<kotlinx.serialization.json.JsonElement>(entry) + (doc["templates"] as? kotlinx.serialization.json.JsonArray).orEmpty()
        val next = JsonObject(doc + ("templates" to kotlinx.serialization.json.JsonArray(list.take(24))))
        put(next, done = "Saved \"$name\".", failed = "Couldn't save the template. Try again.")
    }

    private suspend fun put(next: JsonObject, done: String?, failed: String) {
        saving = true
        message = null
        defaultsProblem = null
        when (val r = com.allternit.core.api.ApiCall.execute(LibraryNet.okHttp, ApiJson.default, com.allternit.core.api.ApiCall.request("PUT", url, next.toString()), JsonObject.serializer())) {
            is ApiResult.Ok -> { doc = r.value; templates = parse(r.value); message = done }
            is ApiResult.Decode -> { doc = next; templates = parse(next); message = done }
            is ApiResult.HttpError -> message = if (r.status == 401 || r.status == 403) "Sign in to save templates to your account." else failed
            is ApiResult.Network -> message = "You're offline. Check your connection and try again."
        }
        saving = false
    }
}
