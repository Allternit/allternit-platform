package com.allternit.feature.computer

import android.content.Context
import android.content.SharedPreferences
import androidx.annotation.DrawableRes
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import com.allternit.core.design.R as DesignR
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

/*
 * ACI home's views store (Shell IA 12-04, step A5). Same keys, JSON shape and defaults as the shared contract
 * (feature/shell ModeHubSpec.kt ShellIA.Keys / aciViewIds / aciDefault*, web src/shell/rail/rail-model.ts):
 *   allternit:aci:views    {"order":[…],"hidden":[…],"big":[…],"bottom":[…]}  (bottom: only while a tab sits there)
 *   allternit:aci:layout   "list" | "grid" | "deck"
 *   allternit:aci:widgets  ["computers","needs-you"]  (ids: computers, needs-you, usage, next-task)
 *   allternit:aci:dock     ["browser","computers","projects","automation","artifacts","files","catalog"] (D2-10a, web #1683, iOS #3774)
 * Kept here, not in feature:shell, because feature:shell depends on feature:computer; the ACI home (this module) and
 * the drawer's ACI list (feature:shell) both read and write [AciViewsStore].
 */

/** One ACI view as ACI home, the edit sheet and the ACI drawer list show it (web aci-views.tsx ACI_VIEW_META). */
data class AciViewMeta(val id: String, val label: String, @DrawableRes val icon: Int, val blurb: String)

object AciViews {
    /** The 12 views in the default order O5 (ModeHubSpec ShellIA.aciViewIds). */
    val ids: List<String> = listOf(
        "browser", "computers", "projects", "artifacts", "automation", "catalog",
        "files", "freeweights", "extensions", "teach", "meetings", "phones",
    )
    val defaultBig: List<String> = listOf("browser", "computers")
    /** On a phone Next task starts off. */
    val defaultWidgets: List<String> = listOf(WIDGET_COMPUTERS, WIDGET_NEEDS_YOU)
    /** Every widget id the shared key may hold, in console order (iOS ACIHomeStore.widgetIds). */
    val widgetIds: List<String> = listOf(WIDGET_COMPUTERS, WIDGET_NEEDS_YOU, WIDGET_USAGE, WIDGET_NEXT_TASK)
    /** The widgets this build draws on the home. */
    val drawnWidgetIds: List<String> = widgetIds
    /** Default dock pins, in dock order (ModeHubSpec ShellIA.aciDockDefaultPins; web ACI_DOCK_DEFAULT_PINS). */
    val dockDefaultPins: List<String> = listOf("browser", "computers", "projects", "automation", "artifacts", "files", "catalog")

    const val WIDGET_COMPUTERS = "computers"
    const val WIDGET_NEEDS_YOU = "needs-you"
    const val WIDGET_NEXT_TASK = "next-task"
    const val WIDGET_USAGE = "usage"
    val widgetLabels: List<Pair<String, String>> = listOf(
        WIDGET_COMPUTERS to "Computers", WIDGET_NEEDS_YOU to "Needs you", WIDGET_USAGE to "Usage", WIDGET_NEXT_TASK to "Next task",
    )

    // Icons: the nearest Phosphor drawables core/design has (no Shapes, Timer, Barbell or Files yet; ModeHubSpec notes the gap).
    private val meta: Map<String, AciViewMeta> = listOf(
        AciViewMeta("browser", "Browser", DesignR.drawable.ph_globe, "Search or enter a URL. Your agents browse here too."),
        AciViewMeta("computers", "Computers", DesignR.drawable.ph_desktop, "Every computer your agents can use, and the servers you run."),
        AciViewMeta("projects", "Projects", DesignR.drawable.ph_folder, "Your projects and their chats."),
        AciViewMeta("artifacts", "Artifacts", DesignR.drawable.ph_file_text, "Everything your agents made."),
        AciViewMeta("automation", "Automation Tasks", DesignR.drawable.ph_clock, "Scheduled and recurring tasks."),
        AciViewMeta("catalog", "Catalog", DesignR.drawable.ph_sliders_horizontal, "Skills, MCP apps and connectors."),
        AciViewMeta("files", "Files", DesignR.drawable.ph_list_dashes, "Files on your computers."),
        AciViewMeta("freeweights", "Freeweights Studio", DesignR.drawable.ph_cpu, "Train and test open models."),
        AciViewMeta("extensions", "ACI Extensions", DesignR.drawable.ph_puzzle_piece, "Extensions for the ACI browser."),
        AciViewMeta("teach", "Teach", DesignR.drawable.ph_record_fill, "Show a task once and a bot repeats it."),
        AciViewMeta("meetings", "Meetings", DesignR.drawable.ph_video_camera, "Meetings your bots join."),
        AciViewMeta("phones", "Phones", DesignR.drawable.ph_device_mobile, "Your bots’ phones."),
    ).associateBy { it.id }

    fun meta(id: String): AciViewMeta = meta.getValue(id)
}

/** List · Grid · Deck for ACI home (the `allternit:aci:layout` strings). */
enum class AciHomeLayout(val raw: String, val label: String, @DrawableRes val icon: Int) {
    List("list", "List", DesignR.drawable.ph_list),
    Grid("grid", "Grid", DesignR.drawable.ph_squares_four),
    Deck("deck", "Deck", DesignR.drawable.ph_stack);

    companion object {
        fun of(raw: String?): AciHomeLayout? = entries.firstOrNull { it.raw == raw }
    }
}

/**
 * A drawer's tabs in its two groups (web rail-model splitTabs). What is saved holds every tab, top ones first, plus
 * `bottom`, the ids that sit at the bottom; a layout saved before there was a bottom has them all at the top.
 */
data class TabGroups(val top: List<String> = emptyList(), val bottom: List<String> = emptyList()) {
    /** Every tab in the order the dock and the launcher use. */
    val all: List<String> get() = top + bottom

    fun isBottom(id: String) = id in bottom

    /** Moves a tab to the end of the other group. */
    fun flipped(id: String): TabGroups = when (id) {
        in top -> TabGroups(top - id, bottom + id)
        in bottom -> TabGroups(top + id, bottom - id)
        else -> this
    }

    /** One place up or down; past the edge of its group a tab goes into the other one. */
    fun moved(id: String, by: Int): TabGroups = when {
        id in top -> top.shifted(id, by)?.let { copy(top = it) } ?: if (by > 0) TabGroups(top - id, listOf(id) + bottom) else this
        id in bottom -> bottom.shifted(id, by)?.let { copy(bottom = it) } ?: if (by < 0) TabGroups(top + id, bottom - id) else this
        else -> this
    }

    fun without(id: String) = TabGroups(top - id, bottom - id)

    /** A new tab goes to the end of the top group. */
    fun plus(id: String) = if (id in all) this else copy(top = top + id)

    private fun List<String>.shifted(id: String, by: Int): List<String>? {
        val from = indexOf(id)
        if (from + by !in indices) return null
        return toMutableList().also { it.add(from + by, it.removeAt(from)) }
    }

    companion object {
        /** Ids in [bottom] that are not visible tabs are ignored. */
        fun split(visible: List<String>, bottom: List<String>) = TabGroups(visible.filter { it !in bottom }, visible.filter { it in bottom })
    }
}

/** ACI home and the ACI drawer list: view order, hidden, Big, layout and widgets (web AciViewsState). */
data class AciViewsState(
    val order: List<String> = AciViews.ids,
    val hidden: List<String> = emptyList(),
    val big: List<String> = AciViews.defaultBig,
    val layout: AciHomeLayout = AciHomeLayout.Grid,
    val widgets: List<String> = AciViews.defaultWidgets,
    val dock: List<String> = AciViews.dockDefaultPins,
    /** Which of the visible views sit at the bottom of the ACI drawer. */
    val bottom: List<String> = emptyList(),
) {
    /** The ACI drawer's tabs, hidden views left out. */
    val tabs: TabGroups get() = TabGroups.split(order.filter { it !in hidden }, bottom)

    /** Views to show, in the user's order: the drawer's top tabs, then its bottom ones. */
    val visible: List<String> get() = tabs.all

    /** The state with these tabs: a view that is in neither group is hidden and keeps its place in the order. */
    fun withTabs(next: TabGroups): AciViewsState {
        val shown = next.all.filter { it in order }
        val places = shown.iterator()
        return copy(
            order = order.map { if (it in shown) places.next() else it },
            hidden = order.filter { it !in shown },
            bottom = next.bottom.filter { it in shown },
        )
    }

    fun move(from: Int, to: Int): AciViewsState {
        if (from == to || from !in order.indices || to !in order.indices) return this
        val next = order.toMutableList()
        next.add(to, next.removeAt(from))
        return copy(order = next)
    }
    fun toggleHidden(id: String) = copy(hidden = hidden.toggled(id))
    fun toggleBig(id: String) = copy(big = big.toggled(id))
    fun toggleWidget(id: String) = copy(widgets = widgets.toggled(id))
    fun toggleDock(id: String) = if (id in AciViews.ids) copy(dock = dock.toggled(id)) else this

    /** Dock pins that still show, in the order of the ACI tabs (web dockInRailOrder; a hidden view leaves the dock too). */
    val dockPins: List<String> get() = visible.filter { it in dock }

    /** The widgets drawn as 2x2 tiles: every one that is on, in console order. */
    val homeWidgets: List<String> get() = AciViews.drawnWidgetIds.filter { it in widgets }
    fun withLayout(l: AciHomeLayout) = copy(layout = l)

    private fun List<String>.toggled(x: String) = if (x in this) this - x else this + x
}

/** Reads and writes [AciViewsState] (pure parse/encode, so the JSON shape is testable without Android). */
object AciHomePrefs {
    /** The shell's prefs file (RailSectionsPrefs.FILE), where the other `allternit:rail:*` keys live. */
    const val FILE = "allternit_shell"
    const val KEY_VIEWS = "allternit:aci:views"
    const val KEY_LAYOUT = "allternit:aci:layout"
    const val KEY_WIDGETS = "allternit:aci:widgets"
    const val KEY_DOCK = "allternit:aci:dock"

    private val json = Json { ignoreUnknownKeys = true }

    /** Saved order first; ids it lacks keep their O5 place after it; unknown ids and repeats are dropped. */
    fun normalizeOrder(saved: List<String>): List<String> {
        val known = saved.filter { it in AciViews.ids }.distinct()
        return known + AciViews.ids.filter { it !in known }
    }

    private fun ids(v: Any?): List<String>? =
        (v as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.contentOrNull }

    /** Any missing or broken value falls back to its default, field by field (web readAciViews). */
    fun parse(viewsJson: String?, layoutRaw: String?, widgetsJson: String?, dockJson: String? = null): AciViewsState {
        val d = AciViewsState()
        val views = viewsJson?.let { runCatching { json.parseToJsonElement(it) as? JsonObject }.getOrNull() }
        val widgets = widgetsJson?.let { runCatching { ids(json.parseToJsonElement(it)) }.getOrNull() }
        val dock = dockJson?.let { runCatching { ids(json.parseToJsonElement(it)) }.getOrNull() }
        return AciViewsState(
            order = ids(views?.get("order"))?.let(::normalizeOrder) ?: d.order,
            hidden = ids(views?.get("hidden"))?.filter { it in AciViews.ids }?.distinct() ?: d.hidden,
            big = ids(views?.get("big"))?.filter { it in AciViews.ids }?.distinct() ?: d.big,
            // The layout is stored as the bare word (web writeRaw); a JSON-quoted word is read too.
            layout = AciHomeLayout.of(layoutRaw?.trim()?.removeSurrounding("\"")) ?: d.layout,
            widgets = widgets?.filter { it in AciViews.widgetIds }?.distinct() ?: d.widgets,
            dock = dock?.filter { it in AciViews.ids }?.distinct() ?: d.dock,
            bottom = ids(views?.get("bottom"))?.filter { it in AciViews.ids }?.distinct() ?: d.bottom,
        )
    }

    /** [saved] is the JSON this replaces: fields this build does not know stay in it. */
    fun encodeViews(s: AciViewsState, saved: String? = null): String {
        val base = saved?.let { runCatching { json.parseToJsonElement(it) as? JsonObject }.getOrNull() }.orEmpty()
        val bottom = s.tabs.bottom
        // Saved top first, so a build that does not know `bottom` still shows the same order.
        val places = s.visible.iterator()
        val order = s.order.map { if (it in s.hidden) it else places.next() }
        val next = LinkedHashMap<String, JsonElement>(base)
        next["order"] = array(order)
        next["hidden"] = array(s.hidden)
        next["big"] = array(s.big)
        if (bottom.isEmpty()) next.remove("bottom") else next["bottom"] = array(bottom)
        return JsonObject(next).toString()
    }

    private fun array(ids: List<String>) = JsonArray(ids.map { JsonPrimitive(it) })

    fun encodeWidgets(s: AciViewsState): String = buildJsonArray { s.widgets.forEach { add(JsonPrimitive(it)) } }.toString()

    fun encodeDock(s: AciViewsState): String = buildJsonArray { s.dock.forEach { add(JsonPrimitive(it)) } }.toString()

    fun load(prefs: SharedPreferences): AciViewsState =
        parse(prefs.getString(KEY_VIEWS, null), prefs.getString(KEY_LAYOUT, null), prefs.getString(KEY_WIDGETS, null), prefs.getString(KEY_DOCK, null))

    fun save(prefs: SharedPreferences, s: AciViewsState) {
        prefs.edit()
            .putString(KEY_VIEWS, encodeViews(s, prefs.getString(KEY_VIEWS, null)))
            .putString(KEY_LAYOUT, s.layout.raw)
            .putString(KEY_WIDGETS, encodeWidgets(s))
            .putString(KEY_DOCK, encodeDock(s))
            .apply()
    }
}

/**
 * The one live copy of the ACI views state on this device, shared by ACI home, its edit sheet and the drawer's ACI
 * list, so a change in one shows in the others at once (web useAciViews + RAIL_MODEL_EVENT).
 */
object AciViewsStore {
    // Made on first read with the saved value, so reading it during composition never writes an observed state.
    private var holder: MutableState<AciViewsState>? = null

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(AciHomePrefs.FILE, Context.MODE_PRIVATE)

    private fun state(context: Context): MutableState<AciViewsState> =
        holder ?: mutableStateOf(AciHomePrefs.load(prefs(context))).also { holder = it }

    /** The saved state (read once per process; every later change goes through [update]). Observable in composition. */
    fun current(context: Context): AciViewsState = state(context).value

    fun update(context: Context, change: (AciViewsState) -> AciViewsState) {
        val s = state(context)
        val next = change(s.value)
        s.value = next
        AciHomePrefs.save(prefs(context), next)
    }

    /** The Sidebar tab's Reset for ACI: its tabs and drawer widgets. The dock, home widgets and layout are the ACI tab's. */
    fun resetDrawer(context: Context) = update(context) { s -> AciViewsState().let { d -> s.copy(order = d.order, hidden = d.hidden, big = d.big, bottom = d.bottom) } }
}

/**
 * The last page the ACI browser finished loading (url, title), so ACI home's Browser card and the drawer's Browser
 * card can show it. Android's browser is one WebView with no tab store; this is its only memory.
 */
object AciBrowserRecent {
    private const val KEY = "allternit:aci:browser-recent"

    data class Page(val url: String, val title: String) {
        val host: String get() = runCatching { android.net.Uri.parse(url).host }.getOrNull()?.removePrefix("www.").orEmpty()
    }

    private var holder: MutableState<Page?>? = null

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(AciHomePrefs.FILE, Context.MODE_PRIVATE)

    private fun read(context: Context): Page? = prefs(context).getString(KEY, null)?.let { raw ->
        runCatching {
            val o = Json.parseToJsonElement(raw) as JsonObject
            val url = (o["url"] as? JsonPrimitive)?.contentOrNull ?: return@runCatching null
            Page(url, (o["title"] as? JsonPrimitive)?.contentOrNull.orEmpty())
        }.getOrNull()
    }

    private fun state(context: Context): MutableState<Page?> = holder ?: mutableStateOf(read(context)).also { holder = it }

    /** The last page, or null before the browser opened one. Observable in composition. */
    fun current(context: Context): Page? = state(context).value

    fun record(context: Context, url: String, title: String?) {
        if (!url.startsWith("http")) return
        val p = Page(url, title?.takeIf { it.isNotBlank() && it != url }.orEmpty())
        state(context).value = p
        prefs(context).edit().putString(KEY, buildJsonObject { put("url", p.url); put("title", p.title) }.toString()).apply()
    }
}
