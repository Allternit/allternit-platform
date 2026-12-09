package com.allternit.feature.computer

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.shape.CircleShape
import com.allternit.core.design.ModeGlyph
import com.allternit.core.design.ModeGlyphKind
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.MutableState
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import android.content.Context
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/** Legacy entry-point targets, retained so callers open the same editor without a category tab bar. */
enum class EditTab(val label: String) { Rail("Rail"), Widgets("Widgets"), Modes("Modes"), Recents("Recents") }

/** Opens the Edit sheet from anywhere (drawer ⋯, ACI rail ⋯, ACI home ✎); the shell mounts it once. */
object EditSheetHost {
    var open by mutableStateOf<EditTab?>(null)
    /** Set by the Rail tab's "Put chats into sections": the drawer enters its arrange mode. */
    var arrange by mutableStateOf(false)
}

/** The mode switcher prefs (key `allternit:rail:modes`, same JSON as web/iOS; ids `chat` / `code` / `bot` / `browser`). */
data class ModesPref(
    val order: List<String> = ShellEditPrefs.MODE_IDS,
    val hidden: List<String> = emptyList(),
    val inRail: Boolean = true,
    val inComposer: Boolean = false,
) {
    val shown: List<String> get() = order.filter { it !in hidden }
    fun shows(inRail: Boolean) = if (inRail) this.inRail else inComposer
}

/**
 * Shell settings the Edit sheet writes, as Compose state over the shell prefs file: plain drawer views
 * (`allternit:rail:views`), the mode switcher (`allternit:rail:modes`) and the Recents count.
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

    fun toggleRailView(context: Context, id: String) {
        val now = railViews(context)
        val next = if (id in now) now - id else now + id
        views!!.value = next
        prefs(context).edit().putString(VIEWS, buildJsonArray { next.forEach { add(JsonPrimitive(it)) } }.toString()).apply()
    }

    private const val MODE_LAYOUTS = "allternit:rail:mode-layouts"
    private var layouts: MutableState<JsonObject>? = null

    private fun layouts(context: Context): MutableState<JsonObject> = layouts ?: mutableStateOf(
        runCatching { Json.parseToJsonElement(prefs(context).getString(MODE_LAYOUTS, "{}")!!) as JsonObject }
            .getOrDefault(JsonObject(emptyMap()))
    ).also { layouts = it }

    private fun layout(context: Context, mode: String): JsonObject? = layouts(context).value[mode] as? JsonObject
    private fun savedIds(o: JsonObject?, key: String): List<String>? = (o?.get(key) as? JsonArray)
        ?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }?.filter { it in AciViews.ids }?.distinct()

    fun drawerViews(context: Context, mode: String): List<String> =
        savedIds(layout(context, mode), "views") ?: if (mode == "chat" || mode == "code") railViews(context) else emptyList()

    val widgetIds = listOf("chat", "code", "bot") + AciViews.ids
    fun widgetLabel(id: String) = when (id) { "chat" -> "Home"; "code" -> "Code"; "bot" -> "Bots"; else -> AciViews.meta(id).label }
    private fun defaultWidgets(mode: String) = when (mode) { "chat" -> listOf("chat", "bot"); "code" -> listOf("code", "computers"); "bot" -> emptyList(); else -> AciViews.defaultBig }
    fun drawerWidgets(context: Context, mode: String): List<String> =
        ((layout(context, mode)?.get("big") as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
            ?.filter { it in widgetIds }?.distinct() ?: defaultWidgets(mode)).take(2)

    private fun setLayout(context: Context, mode: String, field: String, value: kotlinx.serialization.json.JsonElement) {
        val state = layouts(context)
        val nextMode = (state.value[mode] as? JsonObject).orEmpty() + (field to value)
        state.value = JsonObject(state.value + (mode to JsonObject(nextMode)))
        prefs(context).edit().putString(MODE_LAYOUTS, state.value.toString()).apply()
    }

    fun setDrawerViews(context: Context, mode: String, ids: List<String>) =
        setLayout(context, mode, "views", buildJsonArray { ids.filter { it in AciViews.ids }.distinct().forEach { add(JsonPrimitive(it)) } })

    fun setDrawerWidgets(context: Context, mode: String, ids: List<String>) =
        setLayout(context, mode, "big", buildJsonArray { ids.filter { it in widgetIds }.distinct().take(2).forEach { add(JsonPrimitive(it)) } })

    fun drawerRecents(context: Context, mode: String): Int =
        (layout(context, mode)?.get("recentsCount") as? JsonPrimitive)?.contentOrNull?.toIntOrNull()?.takeIf { it in RECENTS_OPTIONS }
            ?: recentsCount(context)

    fun setDrawerRecents(context: Context, mode: String, count: Int) {
        if (count in RECENTS_OPTIONS) setLayout(context, mode, "recentsCount", JsonPrimitive(count))
    }

    fun resetDrawer(context: Context, mode: String) {
        setDrawerViews(context, mode, emptyList())
        setDrawerWidgets(context, mode, defaultWidgets(mode))
        setDrawerRecents(context, mode, 10)
    }

    fun modes(context: Context): ModesPref = (modes ?: mutableStateOf(parseModes(prefs(context).getString(MODES, null))).also { modes = it }).value

    fun setModes(context: Context, change: (ModesPref) -> ModesPref) {
        val now = modes(context)
        var next = change(now)
        if (next.shown.isEmpty()) next = next.copy(hidden = emptyList())
        if (!next.inRail && !next.inComposer) return
        modes!!.value = next
        prefs(context).edit().putString(MODES, buildJsonObject {
            put("order", buildJsonArray { next.order.forEach { add(JsonPrimitive(it)) } })
            put("hidden", buildJsonArray { next.hidden.forEach { add(JsonPrimitive(it)) } })
            put("inRail", next.inRail)
            put("inComposer", next.inComposer)
        }.toString()).apply()
    }

    private fun parseModes(raw: String?): ModesPref {
        val o = runCatching { Json.parseToJsonElement(raw ?: "") as JsonObject }.getOrNull() ?: return ModesPref()
        fun ids(k: String) = ((o[k] as? JsonArray)?.mapNotNull { it.jsonPrimitive.contentOrNull } ?: emptyList()).filter { it in MODE_IDS }.distinct()
        val order = ids("order").let { it + MODE_IDS.filter { m -> m !in it } }
        val hidden = emptyList<String>() // All four modes remain available; Edit now only changes switcher placement.
        val composer = (o["inComposer"] as? JsonPrimitive)?.booleanOrNull ?: false
        val rail = (o["inRail"] as? JsonPrimitive)?.booleanOrNull ?: true
        return ModesPref(order, hidden, rail || !composer, composer)
    }

    fun recentsCount(context: Context): Int = (recents ?: mutableStateOf(
        prefs(context).all[RECENTS]?.toString()?.trim()?.removeSuffix(".0")?.toIntOrNull()?.takeIf { it in RECENTS_OPTIONS } ?: 10
    ).also { recents = it }).value

    fun setRecentsCount(context: Context, n: Int) {
        if (n !in RECENTS_OPTIONS) return
        recentsCount(context)
        recents!!.value = n
        prefs(context).edit().putString(RECENTS, n.toString()).apply()
    }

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

/** Option A: four mode orbs, followed by one scroll of that drawer's settings. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EditSheet(start: EditTab, onDismiss: () -> Unit, initialMode: String = "home") {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val views = AciViewsStore.current(context)
    var mode by remember(initialMode) { mutableStateOf(DrawerEditMode.of(initialMode)) }
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = state, containerColor = c.bgPrimary,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().testTag("editSheet")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp))
                    .clickable(role = Role.Button, onClickLabel = "Reset ${mode.label} drawer") {
                        if (mode == DrawerEditMode.Aci) AciViewsStore.reset(context) else ShellEditPrefs.resetDrawer(context, mode.id)
                    }.padding(horizontal = 4.dp).testTag("editReset"), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Icon(painterResource(DesignR.drawable.ph_arrow_counter_clockwise), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                    Text("Reset", color = c.textSecondary, fontSize = 14.sp)
                }
                Text("Edit", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center, modifier = Modifier.weight(1f).semantics { heading() })
                Box(Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClick = onDismiss)
                    .padding(horizontal = 4.dp).testTag("editDone"), contentAlignment = Alignment.Center) {
                    Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                }
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp).selectableGroup(), horizontalArrangement = Arrangement.SpaceEvenly) {
                DrawerEditMode.entries.forEach { m ->
                    val on = mode == m
                    Column(Modifier.selectable(selected = on, role = Role.RadioButton) { mode = m }
                        .padding(horizontal = 8.dp, vertical = 4.dp).testTag("editMode_${m.id}"),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp)) {
                        Box(Modifier.size(44.dp).clip(CircleShape).background(if (on) c.fillNeutral else c.bgPrimary)
                            .border(if (on) 2.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle, CircleShape), contentAlignment = Alignment.Center) {
                            ModeGlyph(m.glyph, tint = if (on) c.textPrimary else c.textSecondary, size = 18.dp, bold = on)
                        }
                        Text(m.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 12.sp,
                            fontWeight = if (on) FontWeight.SemiBold else FontWeight.Medium)
                    }
                }
            }
            Column(Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 20.dp)) {
                DrawerTabs(mode, views)
                DrawerWidgets(mode, views)
                if (mode == DrawerEditMode.Home || mode == DrawerEditMode.Code) {
                    RecentsTab(mode.id)
                    SectionHead("Sections")
                    Box(Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp))
                        .clickable(role = Role.Button) { EditSheetHost.arrange = true; onDismiss() }.testTag("editArrange"), contentAlignment = Alignment.Center) {
                        Text("Put chats into sections in the drawer", color = c.textPrimary, fontSize = 14.sp)
                    }
                }
                ModePlacement()
            }
        }
    }
}

@Composable
private fun DrawerTabs(mode: DrawerEditMode, views: AciViewsState) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val selected = if (mode == DrawerEditMode.Aci) views.visible else ShellEditPrefs.drawerViews(context, mode.id)
    var adding by remember(mode) { mutableStateOf(false) }
    fun save(ids: List<String>) {
        if (mode == DrawerEditMode.Aci) AciViewsStore.update(context) { s -> s.copy(
            order = ids + s.order.filter { it !in ids }, hidden = AciViews.ids.filter { it !in ids }) }
        else ShellEditPrefs.setDrawerViews(context, mode.id, ids)
    }
    SectionHead("Tabs")
    if (selected.isNotEmpty()) DrawerTabList(selected, onOrder = ::save, onRemove = { save(selected - it) })
    if (mode != DrawerEditMode.Aci) Group {
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(painterResource(if (mode == DrawerEditMode.Bots) DesignR.drawable.ph_users_three else DesignR.drawable.ph_squares_four), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
            Text(if (mode == DrawerEditMode.Bots) "Group chats" else "ACI", color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            Text("Always last", color = c.textTertiary, fontSize = 12.sp)
        }
    }
    Box(Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(role = Role.Button) { adding = !adding }
        .padding(horizontal = 12.dp).testTag("editAddTab"), contentAlignment = Alignment.CenterStart) {
        Text(if (adding) "Close tab picker" else "Add a tab", color = c.textPrimary, fontSize = 14.sp)
    }
    if (adding) Chips(AciViews.ids.filter { it !in selected }, "editRailAdd_") { save(selected + it); adding = false }
}

/** Both pointer drag and TalkBack actions reorder only this mode's visible tabs. */
@Composable
private fun DrawerTabList(ids: List<String>, onOrder: (List<String>) -> Unit, onRemove: (String) -> Unit) {
    val c = AllternitTheme.colors
    val rowPx = with(LocalDensity.current) { RowHeight.toPx() }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    val currentIds by androidx.compose.runtime.rememberUpdatedState(ids)
    val currentOrder by androidx.compose.runtime.rememberUpdatedState(onOrder)
    fun move(id: String, by: Int): Boolean {
        val from = currentIds.indexOf(id)
        val to = from + by
        if (from < 0 || to !in currentIds.indices) return false
        currentOrder(currentIds.toMutableList().also { it.add(to, it.removeAt(from)) })
        return true
    }
    Group {
        ids.forEachIndexed { index, id -> key(id) {
            val meta = AciViews.meta(id)
            Row(Modifier.fillMaxWidth().height(RowHeight).background(c.bgPrimary)
                .then(if (index > 0) Modifier.topBorder() else Modifier)
                .semantics { customActions = listOfNotNull(
                    if (index > 0) CustomAccessibilityAction("Move up") { move(id, -1) } else null,
                    if (index < ids.lastIndex) CustomAccessibilityAction("Move down") { move(id, 1) } else null) }
                .padding(start = 12.dp, end = 4.dp).testTag("editRailView_$id"), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
                Text(meta.label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                Box(Modifier.size(44.dp).clickable(role = Role.Button, onClickLabel = "Remove ${meta.label}") { onRemove(id) }
                    .semantics { contentDescription = "Remove ${meta.label}" }, contentAlignment = Alignment.Center) {
                    Icon(painterResource(DesignR.drawable.ph_minus_circle_fill), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                }
                Box(Modifier.size(44.dp).pointerInput(id) {
                    detectDragGestures(onDragStart = { dragOffset = 0f },
                        onDragEnd = { dragOffset = 0f }, onDragCancel = { dragOffset = 0f }) { change, amount ->
                        change.consume(); dragOffset += amount.y
                        if (dragOffset > rowPx / 2 && move(id, 1)) dragOffset -= rowPx
                        if (dragOffset < -rowPx / 2 && move(id, -1)) dragOffset += rowPx
                    }
                }.testTag("editRailGrip_$id"), contentAlignment = Alignment.Center) {
                    Icon(painterResource(DesignR.drawable.ph_dots_three_vertical), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
                }
            }
        } }
    }
}

@Composable
private fun DrawerWidgets(mode: DrawerEditMode, views: AciViewsState) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val widgets = if (mode == DrawerEditMode.Aci) views.big.take(2) else ShellEditPrefs.drawerWidgets(context, mode.id)
    var slot by remember(mode) { mutableStateOf<Int?>(null) }
    fun save(ids: List<String>) {
        if (mode == DrawerEditMode.Aci) AciViewsStore.update(context) { it.copy(big = ids.take(2)) }
        else ShellEditPrefs.setDrawerWidgets(context, mode.id, ids)
    }
    SectionHead("Widgets · ${widgets.size} of 2")
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        (0..1).forEach { index ->
            val id = widgets.getOrNull(index)
            val label = id?.let { ShellEditPrefs.widgetLabel(it) } ?: "Add a widget"
            val shape = RoundedCornerShape(14.dp)
            Box(Modifier.weight(1f).height(96.dp).clip(shape).border(1.dp, c.borderSubtle, shape).background(c.bgPrimary)
                .clickable(role = Role.Button, onClickLabel = "Choose widget ${index + 1}") { slot = index }
                .testTag("editWidgetSlot_$index")) {
                Column(Modifier.align(Alignment.BottomStart).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    val glyph = when (id) { "chat" -> ModeGlyphKind.Home; "code" -> ModeGlyphKind.Code; "bot" -> ModeGlyphKind.Bots; else -> null }
                    if (glyph != null) ModeGlyph(glyph, tint = c.textPrimary, size = 18.dp)
                    else Icon(painterResource(id?.let { AciViews.meta(it).icon } ?: DesignR.drawable.ph_plus), null,
                        tint = if (id == null) c.textTertiary else c.textPrimary, modifier = Modifier.size(18.dp))
                    Text(label, color = if (id == null) c.textTertiary else c.textPrimary, fontSize = 13.sp,
                        fontWeight = if (id == null) FontWeight.Normal else FontWeight.SemiBold)
                }
                if (id != null) Box(Modifier.align(Alignment.TopEnd).size(36.dp)
                    .clickable(role = Role.Button, onClickLabel = "Remove $label widget") { save(widgets - id) }
                    .semantics { contentDescription = "Remove $label widget" }, contentAlignment = Alignment.Center) {
                    Icon(painterResource(DesignR.drawable.ph_minus_circle_fill), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                }
            }
        }
    }
    slot?.let { index ->
        val available = (if (mode == DrawerEditMode.Aci) AciViews.ids else ShellEditPrefs.widgetIds).filter { it !in widgets }
        Group {
            available.forEach { id ->
                Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(role = Role.Button) {
                    save(widgets.toMutableList().also { if (index < it.size) it[index] = id else it.add(id) }); slot = null
                }.padding(horizontal = 12.dp).testTag("editWidget_$id"), verticalAlignment = Alignment.CenterVertically) {
                    Text(ShellEditPrefs.widgetLabel(id), color = c.textPrimary, fontSize = 14.sp)
                }
            }
        }
    }
}

@Composable
private fun ModePlacement() {
    val context = LocalContext.current
    val c = AllternitTheme.colors
    val modes = ShellEditPrefs.modes(context)
    var choosing by remember { mutableStateOf(false) }
    val placement = if (modes.inRail && modes.inComposer) "In both places" else if (modes.inComposer) "Above the composer" else "In the drawer"
    SectionHead("Mode switcher")
    Group {
        Box {
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClickLabel = "Choose mode switcher placement") { choosing = true }
                .padding(horizontal = 12.dp).testTag("editModeSwitcherPlace"), verticalAlignment = Alignment.CenterVertically) {
                Text("Show", color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                Text(placement, color = c.textSecondary, fontSize = 14.sp)
            }
            androidx.compose.material3.DropdownMenu(expanded = choosing, onDismissRequest = { choosing = false }) {
                listOf("In the drawer" to "rail", "Above the composer" to "composer", "In both places" to "both").forEach { (label, place) ->
                    androidx.compose.material3.DropdownMenuItem(text = { Text(label) }, onClick = {
                        choosing = false
                        ShellEditPrefs.setModes(context) { it.copy(inRail = place != "composer", inComposer = place != "rail") }
                    })
                }
            }
        }
    }
    Note("Home, Code, ACI and Bots stay available in the switcher.")
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Chips(ids: List<String>, tagPrefix: String, selected: (String) -> Boolean = { false }, onTap: (String) -> Unit) {
    val c = AllternitTheme.colors
    FlowRow(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ids.forEach { id ->
            val meta = AciViews.meta(id)
            val on = selected(id)
            Row(
                Modifier.heightIn(min = 36.dp).clip(RoundedCornerShape(18.dp)).background(if (on) c.textPrimary else c.fillNeutral)
                    .toggleable(value = on, role = Role.Checkbox) { onTap(id) }
                    .padding(horizontal = 12.dp).testTag("$tagPrefix$id"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(painterResource(meta.icon), null, tint = if (on) c.bgPrimary else c.textSecondary, modifier = Modifier.size(14.dp))
                Text(meta.label, color = if (on) c.bgPrimary else c.textPrimary, fontSize = 13.sp)
            }
        }
    }
}

@Composable
private fun RecentsTab(mode: String) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val n = ShellEditPrefs.drawerRecents(context, mode)
    SectionHead("Recents shown")
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(2.dp).selectableGroup()) {
        ShellEditPrefs.recentsOptions.forEach { k ->
            val on = k == n
            Box(
                Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp)).background(if (on) c.bgPrimary else c.fillNeutral)
                    .selectable(selected = on, role = Role.RadioButton) { ShellEditPrefs.setDrawerRecents(context, mode, k) }
                    .testTag("editRecents$k"),
                contentAlignment = Alignment.Center,
            ) { Text("$k", color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
        }
    }
    SectionHead("In the drawer")
    Group {
        SwitchRow("Show more", ShellEditPrefs.recentsMore(context), "editRecentsMore", first = true) {
            ShellEditPrefs.setRecentsMore(context, !ShellEditPrefs.recentsMore(context))
        }
        SwitchRow("See all", ShellEditPrefs.recentsSeeAll(context), "editRecentsSeeAll", first = false) {
            ShellEditPrefs.setRecentsSeeAll(context, !ShellEditPrefs.recentsSeeAll(context))
        }
    }
}

@Composable
private fun SwitchRow(label: String, on: Boolean, tag: String, first: Boolean, onToggle: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().toggleable(value = on, role = Role.Switch) { onToggle() }
            .then(if (!first) Modifier.topBorder() else Modifier)
            .padding(horizontal = 12.dp, vertical = 6.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        Switch(checked = on, onCheckedChange = null, colors = SwitchDefaults.colors(checkedTrackColor = c.textPrimary, checkedThumbColor = c.bgPrimary))
    }
}

@Composable
private fun Note(text: String) {
    Text(text, color = AllternitTheme.colors.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 4.dp, vertical = 8.dp))
}

private val RowHeight = 52.dp

@Composable
private fun SectionHead(title: String) {
    Text(
        title.uppercase(), color = AllternitTheme.colors.textTertiary, fontSize = 10.5.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
        modifier = Modifier.padding(start = 4.dp, top = 16.dp, bottom = 6.dp).semantics { heading() },
    )
}

@Composable
private fun Group(content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, c.borderSubtle, shape).background(c.bgPrimary)) { content() }
}

/** The 1 dp line between rows of a group. */
@Composable
private fun Modifier.topBorder(): Modifier {
    val line = AllternitTheme.colors.borderSubtle
    return drawBehind { drawLine(line, Offset(0f, 0f), Offset(size.width, 0f), strokeWidth = 1.dp.toPx()) }
}
