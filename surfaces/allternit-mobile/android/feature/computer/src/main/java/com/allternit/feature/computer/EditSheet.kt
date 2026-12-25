package com.allternit.feature.computer

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.CustomizeField
import com.allternit.core.design.CustomizeHint
import com.allternit.core.design.CustomizeLabel
import com.allternit.core.design.CustomizeLinkRow
import com.allternit.core.design.CustomizeSeg
import com.allternit.core.design.CustomizeSwitchRow
import com.allternit.core.design.CustomizeTextAction
import com.allternit.core.design.ModeGlyph
import com.allternit.core.design.ModeGlyphKind
import com.allternit.core.design.R as DesignR
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

/** Set by "Put chats into sections": the drawer enters its arrange mode. */
object DrawerArrange {
    var asked by mutableStateOf(false)
}

/** The mode switcher prefs (key `allternit:rail:modes`, same JSON as web/iOS; ids `chat` / `code` / `bot` / `browser`). */
data class ModesPref(
    val order: List<String> = ShellEditPrefs.MODE_IDS,
    val hidden: List<String> = emptyList(),
    val inRail: Boolean = true,
    val inComposer: Boolean = false,
    /** [hidden] was written by the hide control; without it a saved value from before that control is ignored. */
    val hideSet: Boolean = false,
) {
    val shown: List<String> get() = order.filter { it !in hidden }
    fun shows(inRail: Boolean) = if (inRail) this.inRail else inComposer

    /** Hide or show a mode; the last shown one cannot be hidden. */
    fun toggleHidden(id: String): ModesPref = when {
        id in hidden -> copy(hidden = hidden - id, hideSet = true)
        shown.size > 1 -> copy(hidden = hidden + id, hideSet = true)
        else -> this
    }

    fun moved(id: String, by: Int): ModesPref {
        val from = order.indexOf(id)
        if (from < 0 || from + by !in order.indices) return this
        return copy(order = order.toMutableList().also { it.add(from + by, it.removeAt(from)) })
    }

    /** [saved] is the JSON this replaces: fields this build does not know stay in it. */
    fun encode(saved: String?): String {
        val next = LinkedHashMap<String, JsonElement>(shellJson(saved).orEmpty())
        next["order"] = JsonArray(order.map { JsonPrimitive(it) })
        next["hidden"] = JsonArray(hidden.map { JsonPrimitive(it) })
        next["inRail"] = JsonPrimitive(inRail)
        next["inComposer"] = JsonPrimitive(inComposer)
        if (hideSet) next["hideSet"] = JsonPrimitive(true) else next.remove("hideSet")
        return JsonObject(next).toString()
    }

    companion object {
        fun parse(raw: String?): ModesPref {
            val o = shellJson(raw) ?: return ModesPref()
            val all = ShellEditPrefs.MODE_IDS
            fun ids(k: String) = (o[k] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.filter { it in all }.distinct()
            val order = ids("order").let { it + all.filter { m -> m !in it } }
            val hideSet = (o["hideSet"] as? JsonPrimitive)?.booleanOrNull == true
            val hidden = if (hideSet) ids("hidden").takeIf { it.size < all.size }.orEmpty() else emptyList()
            val composer = (o["inComposer"] as? JsonPrimitive)?.booleanOrNull ?: false
            val rail = (o["inRail"] as? JsonPrimitive)?.booleanOrNull ?: true
            return ModesPref(order, hidden, rail || !composer, composer, hideSet)
        }
    }
}

private fun shellJson(raw: String?): JsonObject? = raw?.let { runCatching { Json.parseToJsonElement(it) as? JsonObject }.getOrNull() }

/**
 * Sidebar settings, as Compose state over the shell prefs file: each drawer's tabs, widgets and Recents count
 * (`allternit:rail:mode-layouts`) and the mode switcher (`allternit:rail:modes`). They stay on this device.
 */
object ShellEditPrefs {
    val MODE_IDS = listOf("chat", "code", "bot", "browser")
    private const val VIEWS = "allternit:rail:views"
    private const val MODES = "allternit:rail:modes"
    private const val RECENTS = "allternit:rail:recents-count"
    // Same keys the 12-05 Edit rail sheet wrote, so a saved choice carries over.
    private const val RECENTS_MORE = "rail-recents-more"
    private const val RECENTS_SEE_ALL = "rail-recents-see-all"
    private val RECENTS_OPTIONS = listOf(3, 5, 10)
    private var views: MutableState<List<String>>? = null
    private var modes: MutableState<ModesPref>? = null
    private var recents: MutableState<Int>? = null
    private var moreState: MutableState<Boolean>? = null
    private var seeAllState: MutableState<Boolean>? = null

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(AciHomePrefs.FILE, Context.MODE_PRIVATE)

    fun railViews(context: Context): List<String> = (views ?: mutableStateOf(
        runCatching { (Json.parseToJsonElement(prefs(context).getString(VIEWS, null) ?: "[]") as JsonArray).mapNotNull { it.jsonPrimitive.contentOrNull } }
            .getOrDefault(emptyList()).filter { it in AciViews.ids }.distinct()
    ).also { views = it }).value

    private const val MODE_LAYOUTS = "allternit:rail:mode-layouts"
    private var layouts: MutableState<JsonObject>? = null

    private fun layouts(context: Context): MutableState<JsonObject> = layouts ?: mutableStateOf(
        runCatching { Json.parseToJsonElement(prefs(context).getString(MODE_LAYOUTS, "{}")!!) as JsonObject }
            .getOrDefault(JsonObject(emptyMap()))
    ).also { layouts = it }

    private fun layout(context: Context, mode: String): JsonObject? = layouts(context).value[mode] as? JsonObject
    private fun savedIds(o: JsonObject?, key: String): List<String>? = (o?.get(key) as? JsonArray)
        ?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }?.filter { it in AciViews.ids }?.distinct()

    /** One drawer's tabs. A layout with no `bottom` has them all at the top; nothing is rewritten on read. */
    fun tabs(context: Context, mode: String): TabGroups {
        if (mode == "browser") return AciViewsStore.current(context).tabs
        val own = layout(context, mode)
        val views = savedIds(own, "views") ?: if (mode == "chat" || mode == "code") railViews(context) else emptyList()
        return TabGroups.split(views, savedIds(own, "bottom").orEmpty())
    }

    fun updateTabs(context: Context, mode: String, change: (TabGroups) -> TabGroups) {
        val now = tabs(context, mode)
        val next = change(now)
        if (next == now) return
        if (mode == "browser") AciViewsStore.update(context) { it.withTabs(next) }
        else setLayout(context, mode, mapOf("views" to idArray(next.all), "bottom" to next.bottom.takeIf { it.isNotEmpty() }?.let(::idArray)))
    }

    private fun idArray(ids: List<String>) = JsonArray(ids.map { JsonPrimitive(it) })

    val widgetIds = listOf("chat", "code", "bot") + AciViews.ids
    fun widgetLabel(id: String) = when (id) { "chat" -> "Home"; "code" -> "Code"; "bot" -> "Bots"; else -> AciViews.meta(id).label }
    private fun defaultWidgets(mode: String) = when (mode) { "chat" -> listOf("chat", "bot"); "code" -> listOf("code", "computers"); "bot" -> emptyList(); else -> AciViews.defaultBig }
    fun drawerWidgets(context: Context, mode: String): List<String> = if (mode == "browser") AciViewsStore.current(context).big.take(2) else
        ((layout(context, mode)?.get("big") as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
            ?.filter { it in widgetIds }?.distinct() ?: defaultWidgets(mode)).take(2)

    /** Writes fields of one drawer's layout (null removes one); every other field and drawer stays as it is saved. */
    private fun setLayout(context: Context, mode: String, fields: Map<String, JsonElement?>) {
        val state = layouts(context)
        val next = LinkedHashMap<String, JsonElement>((state.value[mode] as? JsonObject).orEmpty())
        fields.forEach { (key, value) -> if (value == null) next.remove(key) else next[key] = value }
        state.value = JsonObject(state.value + (mode to JsonObject(next)))
        prefs(context).edit().putString(MODE_LAYOUTS, state.value.toString()).apply()
    }

    fun setDrawerWidgets(context: Context, mode: String, ids: List<String>) {
        val two = ids.distinct().take(2)
        if (mode == "browser") AciViewsStore.update(context) { it.copy(big = two.filter { id -> id in AciViews.ids }) }
        else setLayout(context, mode, mapOf("big" to idArray(two.filter { it in widgetIds })))
    }

    fun drawerRecents(context: Context, mode: String): Int =
        (layout(context, mode)?.get("recentsCount") as? JsonPrimitive)?.contentOrNull?.toIntOrNull()?.takeIf { it in RECENTS_OPTIONS }
            ?: recentsCount(context)

    fun setDrawerRecents(context: Context, mode: String, count: Int) {
        if (count in RECENTS_OPTIONS) setLayout(context, mode, mapOf("recentsCount" to JsonPrimitive(count)))
    }

    /** The shipped tabs, widgets and Recents of one drawer, with nothing at the bottom. */
    fun resetDrawer(context: Context, mode: String) {
        if (mode == "browser") return AciViewsStore.resetDrawer(context)
        updateTabs(context, mode) { TabGroups() }
        setDrawerWidgets(context, mode, defaultWidgets(mode))
        if (mode == "bot") return
        setDrawerRecents(context, mode, 10)
        setRecentsMore(context, true)
        setRecentsSeeAll(context, true)
    }

    fun modes(context: Context): ModesPref = (modes ?: mutableStateOf(ModesPref.parse(prefs(context).getString(MODES, null))).also { modes = it }).value

    fun setModes(context: Context, change: (ModesPref) -> ModesPref) {
        val now = modes(context)
        val next = change(now)
        if (next == now || next.shown.isEmpty() || (!next.inRail && !next.inComposer)) return
        modes!!.value = next
        prefs(context).edit().putString(MODES, next.encode(prefs(context).getString(MODES, null))).apply()
    }

    fun recentsCount(context: Context): Int = (recents ?: mutableStateOf(
        prefs(context).all[RECENTS]?.toString()?.trim()?.removeSuffix(".0")?.toIntOrNull()?.takeIf { it in RECENTS_OPTIONS } ?: 10
    ).also { recents = it }).value

    val recentsOptions get() = RECENTS_OPTIONS

    /** Recents "Show N more" / "Show less" rows in the drawer (Eoj 12-05 R1), on by default. */
    fun recentsMore(context: Context): Boolean =
        (moreState ?: mutableStateOf(prefs(context).getBoolean(RECENTS_MORE, true)).also { moreState = it }).value

    fun setRecentsMore(context: Context, on: Boolean) {
        recentsMore(context)
        moreState!!.value = on
        prefs(context).edit().putBoolean(RECENTS_MORE, on).apply()
    }

    /** The "See all in Sessions" row under Recents (Eoj 12-05 R1), on by default. */
    fun recentsSeeAll(context: Context): Boolean =
        (seeAllState ?: mutableStateOf(prefs(context).getBoolean(RECENTS_SEE_ALL, true)).also { seeAllState = it }).value

    fun setRecentsSeeAll(context: Context, on: Boolean) {
        recentsSeeAll(context)
        seeAllState!!.value = on
        prefs(context).edit().putBoolean(RECENTS_SEE_ALL, on).apply()
    }
}

/** Four drawer scopes; wire ids match the shared mode layout contract. */
enum class DrawerEditMode(val id: String, val label: String, val glyph: ModeGlyphKind) {
    Home("chat", "Home", ModeGlyphKind.Home), Code("code", "Code", ModeGlyphKind.Code),
    Aci("browser", "ACI", ModeGlyphKind.Aci), Bots("bot", "Bots", ModeGlyphKind.Bots);
    companion object {
        fun of(raw: String) = when (raw) { "home", "chat" -> Home; "code" -> Code; "aci", "browser" -> Aci; else -> Bots }
    }
}

/** One of the drawer's own sections, as the editor shows it. */
data class SidebarSection(val id: String, val name: String)

/** The drawer's sections and what can be done to them. The shell owns them (RailSectionsStore). */
class SidebarSections(
    val list: List<SidebarSection>,
    /** Makes a section and returns its id. */
    val onAdd: () -> String,
    val onRename: (id: String, name: String) -> Unit,
    val onRemove: (id: String) -> Unit,
    val onMove: (from: Int, to: Int) -> Unit,
)

/**
 * Customize > Sidebar: one drawer's tabs (top and bottom), widgets, Recents and sections, then the mode switcher.
 * Every change applies at once. [onArrange] starts the drawer's own arrange mode; null while another mode is edited.
 */
@Composable
fun SidebarEditor(
    mode: DrawerEditMode,
    onMode: (DrawerEditMode) -> Unit,
    sections: SidebarSections,
    onArrange: (() -> Unit)?,
    onDockAndWidgets: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // What TalkBack says after a move, since the row that moved keeps its own words.
    var said by remember { mutableStateOf("") }
    Column(modifier.fillMaxWidth().testTag("sidebarEditor"), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Box(Modifier.size(1.dp).semantics { liveRegion = LiveRegionMode.Polite; contentDescription = said })
        ModePicker(mode, onMode) { said = it }
        key(mode) {
            DrawerTabs(mode) { said = it }
            DrawerWidgets(mode)
            if (mode == DrawerEditMode.Home || mode == DrawerEditMode.Code) {
                Recents(mode.id)
                Sections(sections, onArrange) { said = it }
            }
            if (mode == DrawerEditMode.Aci) CustomizeLinkRow("Dock and widgets", DesignR.drawable.ph_desktop, "sidebarDockAndWidgets", onClick = onDockAndWidgets)
        }
        ModeSwitcher(mode)
    }
}

/** Which drawer is edited. The capsule is in the switcher's own order: drag a mode sideways to move it. */
@Composable
private fun ModePicker(mode: DrawerEditMode, onMode: (DrawerEditMode) -> Unit, say: (String) -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val modes = ShellEditPrefs.modes(context)
    var width by remember { mutableIntStateOf(1) }
    fun move(id: String, by: Int): Boolean {
        val before = ShellEditPrefs.modes(context)
        ShellEditPrefs.setModes(context) { it.moved(id, by) }
        val after = ShellEditPrefs.modes(context)
        if (after == before) return false
        say("${DrawerEditMode.of(id).label} moved to position ${after.order.indexOf(id) + 1} of ${after.order.size}")
        return true
    }
    Row(
        Modifier.fillMaxWidth().clip(CircleShape).background(c.fillNeutral).border(1.dp, c.borderSubtle, CircleShape).padding(4.dp)
            .onSizeChanged { width = it.width }.selectableGroup().semantics { contentDescription = "Sidebar to edit" },
    ) {
        modes.order.forEach { id -> key(id) {
            val m = DrawerEditMode.of(id)
            val on = m == mode
            val off = id in modes.hidden
            val tint = (if (on) c.textPrimary else c.textSecondary).copy(alpha = if (off) 0.45f else 1f)
            Column(
                Modifier.weight(1f).heightIn(min = 52.dp).clip(CircleShape)
                    .background(if (on) c.bgPrimary else Color.Transparent)
                    .pointerInput(id) {
                        var offset = 0f
                        detectHorizontalDragGestures(onDragStart = { offset = 0f }) { change, amount ->
                            change.consume()
                            offset += amount
                            val step = width / DrawerEditMode.entries.size.toFloat()
                            if (offset > step / 2 && move(id, 1)) offset -= step
                            if (offset < -step / 2 && move(id, -1)) offset += step
                        }
                    }
                    .selectable(selected = on, role = Role.RadioButton) { onMode(m) }
                    .semantics {
                        if (off) stateDescription = "Hidden in the switcher"
                        customActions = listOf(
                            CustomAccessibilityAction("Move left") { move(id, -1) },
                            CustomAccessibilityAction("Move right") { move(id, 1) },
                        )
                    }
                    .padding(vertical = 7.dp).testTag("sidebarMode_$id"),
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterVertically),
            ) {
                ModeGlyph(m.glyph, tint = tint, size = 17.dp, bold = on)
                Text(
                    m.label, color = tint, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
                    textDecoration = if (off) TextDecoration.LineThrough else TextDecoration.None,
                )
            }
        } }
    }
}

@Composable
private fun DrawerTabs(mode: DrawerEditMode, say: (String) -> Unit) {
    val context = LocalContext.current
    val tabs = ShellEditPrefs.tabs(context, mode.id)
    val available = AciViews.ids.filter { it !in tabs.all }
    var adding by remember { mutableStateOf(false) }
    val picking = adding && available.isNotEmpty()
    BackHandler(enabled = picking) { adding = false }

    fun change(id: String, how: (TabGroups) -> TabGroups): Boolean {
        val before = ShellEditPrefs.tabs(context, mode.id)
        ShellEditPrefs.updateTabs(context, mode.id, how)
        val after = ShellEditPrefs.tabs(context, mode.id)
        if (after == before) return false
        val name = AciViews.meta(id).label
        val group = if (after.isBottom(id)) after.bottom else after.top
        say(
            if (id !in after.all) "$name removed"
            else "$name, ${if (after.isBottom(id)) "bottom" else "top"}, position ${group.indexOf(id) + 1} of ${group.size}",
        )
        return true
    }

    Column(Modifier.fillMaxWidth()) {
        CustomizeLabel("Tabs at the top", action = if (available.isEmpty()) null else ({
            CustomizeTextAction(if (picking) "Done" else "Add", "sidebarAddTab", if (picking) DesignR.drawable.ph_x else DesignR.drawable.ph_plus) { adding = !picking }
        }))
        if (picking) available.forEach { id ->
            val meta = AciViews.meta(id)
            Row(
                Modifier.fillMaxWidth().heightIn(min = RowHeight).clickable(role = Role.Button, onClickLabel = "Add ${meta.label}") {
                    change(id) { it.plus(id) }
                    if (available.size == 1) adding = false
                }.testTag("sidebarAdd_$id"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Glyph(meta.icon, AllternitTheme.colors.textSecondary)
                Text(meta.label, color = AllternitTheme.colors.textSecondary, fontSize = 16.sp, modifier = Modifier.weight(1f))
                Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) { Glyph(DesignR.drawable.ph_plus, AllternitTheme.colors.textSecondary, 14) }
            }
        }
        if (tabs.top.isEmpty()) CustomizeHint("No tabs at the top.")
        // One list with the heading in it, so a tab can be dragged past the heading into the other group.
        (tabs.top + BOTTOM_HEADING + tabs.bottom).forEach { id -> key(id) {
            if (id == BOTTOM_HEADING) CustomizeLabel("Tabs at the bottom", Modifier.padding(top = 14.dp, bottom = 4.dp))
            else TabRow(id, low = tabs.isBottom(id), first = id == tabs.top.firstOrNull(), last = id == tabs.bottom.lastOrNull(), change = ::change)
        } }
        when (mode) {
            DrawerEditMode.Home, DrawerEditMode.Code -> LockedRow("ACI", DesignR.drawable.ph_squares_four)
            DrawerEditMode.Bots -> LockedRow("Group chats", DesignR.drawable.ph_users_three)
            DrawerEditMode.Aci -> if (tabs.bottom.isEmpty()) CustomizeHint("No tabs at the bottom.")
        }
    }
}

/** A tab: move it to the other group, remove it, or drag it. TalkBack has the same moves as actions. */
@Composable
private fun TabRow(id: String, low: Boolean, first: Boolean, last: Boolean, change: (String, (TabGroups) -> TabGroups) -> Boolean) {
    val c = AllternitTheme.colors
    val meta = AciViews.meta(id)
    val other = if (low) "top" else "bottom"
    ReorderRow(
        name = meta.label, testTag = "sidebarTab_$id", canUp = !first, canDown = !last,
        onMove = { by -> change(id) { it.moved(id, by) } },
        leading = { Glyph(meta.icon, c.textPrimary) },
        title = { Text(meta.label, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = it) },
    ) {
        RowButton(if (low) DesignR.drawable.ph_arrow_line_up else DesignR.drawable.ph_arrow_line_down, "Move ${meta.label} to the $other", "sidebarFlip_$id") { change(id) { it.flipped(id) } }
        RowButton(DesignR.drawable.ph_minus, "Remove ${meta.label}", "sidebarRemove_$id") { change(id) { it.without(id) } }
    }
}

/** A row with a drag handle at its end. [onMove] answers false at an edge. */
@Composable
private fun ReorderRow(
    name: String, testTag: String, canUp: Boolean, canDown: Boolean, onMove: (Int) -> Boolean,
    leading: @Composable () -> Unit, title: @Composable (Modifier) -> Unit, buttons: @Composable () -> Unit,
) {
    val c = AllternitTheme.colors
    val rowPx = with(LocalDensity.current) { RowHeight.toPx() }
    val moveNow by rememberUpdatedState(onMove)
    var held by remember { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().heightIn(min = RowHeight).clip(RoundedCornerShape(10.dp)).background(if (held) c.fillNeutral else Color.Transparent)
            .semantics {
                customActions = listOfNotNull(
                    if (canUp) CustomAccessibilityAction("Move up") { moveNow(-1) } else null,
                    if (canDown) CustomAccessibilityAction("Move down") { moveNow(1) } else null,
                )
            }.testTag(testTag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leading()
        title(Modifier.weight(1f).padding(start = 12.dp))
        buttons()
        Box(
            Modifier.size(width = 40.dp, height = 48.dp).pointerInput(Unit) {
                var offset = 0f
                detectVerticalDragGestures(
                    onDragStart = { offset = 0f; held = true }, onDragEnd = { held = false }, onDragCancel = { held = false },
                ) { change, amount ->
                    change.consume()
                    offset += amount
                    if (offset > rowPx / 2 && moveNow(1)) offset -= rowPx
                    if (offset < -rowPx / 2 && moveNow(-1)) offset += rowPx
                }
            }.semantics { contentDescription = "Drag to move $name" }.testTag("${testTag}_grip"),
            contentAlignment = Alignment.Center,
        ) { Glyph(DesignR.drawable.ph_dots_six_vertical, c.textTertiary, 16) }
    }
}

@Composable
private fun RowButton(icon: Int, label: String, testTag: String, onClick: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = label }.testTag(testTag),
        contentAlignment = Alignment.Center,
    ) { Glyph(icon, AllternitTheme.colors.textSecondary, 16) }
}

@Composable
private fun Glyph(icon: Int, tint: Color, size: Int = 18) = Icon(painterResource(icon), null, tint = tint, modifier = Modifier.size(size.dp))

/** What always sits below the person's own bottom tabs. */
@Composable
private fun LockedRow(label: String, icon: Int) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().heightIn(min = RowHeight).semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Glyph(icon, c.textPrimary)
        Text(label, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
        Text("Always here", color = c.textSecondary, fontSize = 13.sp)
        Box(Modifier.size(width = 40.dp, height = 48.dp), contentAlignment = Alignment.Center) { Glyph(DesignR.drawable.ph_lock, c.textTertiary, 14) }
    }
}

@Composable
private fun DrawerWidgets(mode: DrawerEditMode) {
    val context = LocalContext.current
    val widgets = ShellEditPrefs.drawerWidgets(context, mode.id)
    val choices = if (mode == DrawerEditMode.Aci) AciViews.ids else ShellEditPrefs.widgetIds
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CustomizeLabel("Widgets")
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(9.dp)) {
            repeat(2) { index ->
                val id = widgets.getOrNull(index)
                WidgetSlot(index, id, choices.filter { it == id || it !in widgets }, Modifier.weight(1f).fillMaxHeight()) { next ->
                    val list = widgets.toMutableList()
                    if (index < list.size) list.removeAt(index)
                    if (next != null) list.add(minOf(index, list.size), next)
                    ShellEditPrefs.setDrawerWidgets(context, mode.id, list)
                }
            }
        }
    }
}

@Composable
private fun WidgetSlot(index: Int, id: String?, choices: List<String>, modifier: Modifier, onPick: (String?) -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    var open by remember { mutableStateOf(false) }
    val edge = c.borderStrong
    Box(modifier) {
        Column(
            Modifier.fillMaxWidth().fillMaxHeight().heightIn(min = 104.dp).clip(shape)
                .then(
                    if (id != null) Modifier.border(1.dp, c.borderSubtle, shape)
                    else Modifier.drawBehind {
                        val line = 1.dp.toPx()
                        val dash = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 4.dp.toPx()))
                        drawRoundRect(edge, Offset(line / 2, line / 2), Size(size.width - line, size.height - line), CornerRadius(14.dp.toPx()), Stroke(line, pathEffect = dash))
                    },
                )
                .clickable(role = Role.DropdownList, onClickLabel = "Choose widget ${index + 1}") { open = true }
                .padding(12.dp).testTag("sidebarWidget_$index"),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            val glyph = when (id) { "chat" -> ModeGlyphKind.Home; "code" -> ModeGlyphKind.Code; "bot" -> ModeGlyphKind.Bots; else -> null }
            if (glyph != null) ModeGlyph(glyph, tint = c.textPrimary, size = 18.dp)
            else Glyph(id?.let { AciViews.meta(it).icon } ?: DesignR.drawable.ph_plus, if (id == null) c.textSecondary else c.textPrimary)
            Column(Modifier.padding(top = 14.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    Text(
                        id?.let(ShellEditPrefs::widgetLabel) ?: "Add a widget", color = if (id == null) c.textSecondary else c.textPrimary,
                        fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f, fill = false),
                    )
                    Glyph(DesignR.drawable.ph_caret_down, c.textSecondary, 10)
                }
                if (id != null) Text(if (glyph != null) "Latest chats" else "Live view", color = c.textSecondary, fontSize = 13.sp)
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = shape) {
            (listOf<String?>(null) + choices).forEach { choice ->
                DropdownMenuItem(
                    text = { Text(choice?.let(ShellEditPrefs::widgetLabel) ?: "None", color = c.textPrimary, fontSize = 15.sp) },
                    trailingIcon = if (choice == id) ({ Icon(painterResource(DesignR.drawable.ph_check), "Current", tint = c.textPrimary, modifier = Modifier.size(16.dp)) }) else null,
                    onClick = { open = false; if (choice != id) onPick(choice) },
                    modifier = Modifier.testTag("sidebarWidget_${index}_${choice ?: "none"}"),
                )
            }
        }
    }
}

@Composable
private fun Recents(mode: String) {
    val context = LocalContext.current
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CustomizeLabel("Recents to show")
        CustomizeSeg("Recents to show", ShellEditPrefs.recentsOptions.map { it to "$it" }, ShellEditPrefs.drawerRecents(context, mode), "sidebarRecents") {
            ShellEditPrefs.setDrawerRecents(context, mode, it)
        }
        CustomizeSwitchRow("Show more", ShellEditPrefs.recentsMore(context), "sidebarRecentsMore") { ShellEditPrefs.setRecentsMore(context, it) }
        CustomizeSwitchRow("See all in Sessions", ShellEditPrefs.recentsSeeAll(context), "sidebarRecentsSeeAll") { ShellEditPrefs.setRecentsSeeAll(context, it) }
    }
}

@Composable
private fun Sections(sections: SidebarSections, onArrange: (() -> Unit)?, say: (String) -> Unit) {
    val c = AllternitTheme.colors
    var renaming by remember { mutableStateOf<String?>(null) }
    BackHandler(enabled = renaming != null) { renaming = null }
    val now by rememberUpdatedState(sections)
    Column(Modifier.fillMaxWidth()) {
        CustomizeLabel("Sections", action = { CustomizeTextAction("Add", "sidebarAddSection", DesignR.drawable.ph_plus) { renaming = sections.onAdd() } })
        sections.list.forEachIndexed { index, section -> key(section.id) {
            ReorderRow(
                name = section.name, testTag = "sidebarSection_${section.id}", canUp = index > 0, canDown = index < sections.list.lastIndex,
                onMove = { by ->
                    val from = now.list.indexOfFirst { it.id == section.id }
                    val to = from + by
                    if (from < 0 || to !in now.list.indices) false else {
                        now.onMove(from, to)
                        say("${section.name} moved to position ${to + 1} of ${now.list.size}")
                        true
                    }
                },
                leading = { Glyph(DesignR.drawable.ph_folder_plus, c.textPrimary) },
                title = { modifier ->
                    if (renaming == section.id) CustomizeField(section.name, "Section name", "Section name", "sidebarSectionName", 60, modifier) { now.onRename(section.id, it); renaming = null }
                    else Text(section.name, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = modifier)
                },
            ) {
                if (renaming == section.id) RowButton(DesignR.drawable.ph_check, "Done renaming", "sidebarRenameDone") { renaming = null }
                else {
                    RowButton(DesignR.drawable.ph_pencil_simple, "Rename ${section.name}", "sidebarRename_${section.id}") { renaming = section.id }
                    RowButton(DesignR.drawable.ph_minus, "Remove ${section.name}", "sidebarRemoveSection_${section.id}") { now.onRemove(section.id) }
                }
            }
        } }
        if (onArrange != null) CustomizeLinkRow("Put chats into sections", DesignR.drawable.ph_chat_circle, "sidebarArrange", onClick = onArrange)
    }
}

/** Where the mode switcher shows, and whether the mode being edited is in it. */
@Composable
private fun ModeSwitcher(mode: DrawerEditMode) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val modes = ShellEditPrefs.modes(context)
    val shown = mode.id !in modes.hidden
    val last = shown && modes.shown.size <= 1
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CustomizeLabel("Mode switcher")
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).selectableGroup(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(Triple("Sidebar", true, false), Triple("Message box", false, true), Triple("Both", true, true)).forEach { (label, rail, composer) ->
                val on = modes.inRail == rail && modes.inComposer == composer
                val shape = RoundedCornerShape(10.dp)
                Column(
                    Modifier.weight(1f).fillMaxHeight().clip(shape).background(c.fillNeutral).border(2.dp, if (on) c.textPrimary else Color.Transparent, shape)
                        .selectable(selected = on, role = Role.RadioButton) { ShellEditPrefs.setModes(context) { it.copy(inRail = rail, inComposer = composer) } }
                        .padding(7.dp).testTag("sidebarPlace_$label"),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    PlaceDrawing(rail, composer)
                    Text(label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 12.5.sp, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, textAlign = TextAlign.Center)
                }
            }
        }
        CustomizeSwitchRow("Show ${mode.label} in the switcher", shown, "sidebarModeShown", enabled = !last) { ShellEditPrefs.setModes(context) { it.toggleHidden(mode.id) } }
        if (last) CustomizeHint("At least one mode stays in the switcher.")
        CustomizeHint("Drag the modes at the top to reorder them.")
    }
}

/** A small drawing of the app: the drawer, the message box, and the switcher where it would sit. */
@Composable
private fun PlaceDrawing(rail: Boolean, composer: Boolean) {
    val c = AllternitTheme.colors
    val ink = c.textSecondary
    val mark = c.accentPrimary
    Canvas(Modifier.fillMaxWidth().aspectRatio(72f / 46f)) {
        val u = size.width / 72f
        fun box(color: Color, x: Float, y: Float, w: Float, h: Float) = drawRoundRect(color, Offset(x * u, y * u), Size(w * u, h * u), CornerRadius(3 * u))
        drawRoundRect(ink.copy(alpha = 0.5f), Offset(u / 2, u / 2), Size(71 * u, 45 * u), CornerRadius(6 * u), Stroke(u))
        drawLine(ink.copy(alpha = 0.4f), Offset(22 * u, u), Offset(22 * u, 45 * u), u)
        box(ink.copy(alpha = 0.35f), 30f, 35f, 34f, 6f)
        if (rail) box(mark, 4f, 5f, 15f, 6f)
        if (composer) box(mark, 30f, 26f, 17f, 6f)
    }
}

private val RowHeight = 48.dp
private const val BOTTOM_HEADING = "bottom-heading"
