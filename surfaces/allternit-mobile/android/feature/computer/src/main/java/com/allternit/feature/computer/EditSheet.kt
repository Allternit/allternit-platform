package com.allternit.feature.computer

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/** The one Edit sheet's tabs (Eoj 12-07; web `EditSheet`, iOS `EditRailSheet`). Android has no ACI dock, so no Dock tab. */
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
    private var icons: MutableState<List<String>>? = null
    private var modes: MutableState<ModesPref>? = null
    private var recents: MutableState<Int>? = null
    private var moreState: MutableState<Boolean>? = null
    private var seeAllState: MutableState<Boolean>? = null

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(AciHomePrefs.FILE, Context.MODE_PRIVATE)

    fun railViews(context: Context): List<String> = (views ?: mutableStateOf(
        runCatching { (Json.parseToJsonElement(prefs(context).getString(VIEWS, null) ?: "[]") as JsonArray).mapNotNull { it.jsonPrimitive.contentOrNull } }
            .getOrDefault(emptyList()).filter { it in AciViews.ids }.distinct()
    ).also { views = it }).value

    fun railIcons(context: Context): List<String> = (icons ?: mutableStateOf(
        runCatching { (Json.parseToJsonElement(prefs(context).getString("allternit:rail:icons", null) ?: "[]") as JsonArray).mapNotNull { it.jsonPrimitive.contentOrNull } }
            .getOrDefault(emptyList()).filter { it in AciViews.ids }.distinct()
    ).also { icons = it }).value

    fun toggleRailIcon(context: Context, id: String) {
        if (id !in AciViews.ids) return
        val now = railIcons(context)
        val next = if (id in now) now - id else now + id
        icons!!.value = next
        prefs(context).edit().putString("allternit:rail:icons", buildJsonArray { next.forEach { add(JsonPrimitive(it)) } }.toString()).apply()
    }

    fun toggleRailView(context: Context, id: String) {
        val now = railViews(context)
        val next = if (id in now) now - id else now + id
        views!!.value = next
        prefs(context).edit().putString(VIEWS, buildJsonArray { next.forEach { add(JsonPrimitive(it)) } }.toString()).apply()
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
        val hidden = ids("hidden").let { if (it.size >= MODE_IDS.size) emptyList() else it }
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

/**
 * Edit (Eoj 12-07): the ONE editor for the drawer, widgets, modes and recents. It replaces Edit ACI home, the ACI rail's
 * inline edit and the drawer's "Customize". Every entry point opens it through [EditSheetHost]; the entry point only
 * picks the tab. Every change is saved at once. Test ids `editSheet`, `editTab_<Tab>`, `editReset`, `editDone`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EditSheet(start: EditTab, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val views = AciViewsStore.current(context)
    var tab by remember(start) { mutableStateOf(start) }
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        containerColor = c.bgPrimary,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().testTag("editSheet")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp))
                        .clickable(role = Role.Button, onClickLabel = "Reset ${tab.label}") {
                            when (tab) {
                                EditTab.Modes -> ShellEditPrefs.setModes(context) { ModesPref() }
                                EditTab.Recents -> ShellEditPrefs.setRecentsCount(context, 10)
                                else -> AciViewsStore.reset(context)
                            }
                        }
                        .padding(horizontal = 4.dp).testTag("editReset"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_arrow_counter_clockwise), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                    Text("Reset", color = c.textSecondary, fontSize = 14.sp)
                }
                Text(
                    "Edit", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                Box(
                    Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClick = onDismiss)
                        .padding(horizontal = 4.dp).testTag("editDone"),
                    contentAlignment = Alignment.Center,
                ) { Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
            }
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp).clip(RoundedCornerShape(10.dp))
                    .background(c.fillNeutral).padding(2.dp).selectableGroup(),
            ) {
                EditTab.entries.forEach { t ->
                    val on = tab == t
                    Box(
                        Modifier.weight(1f).height(34.dp).clip(RoundedCornerShape(8.dp))
                            .background(if (on) c.bgPrimary else c.fillNeutral)
                            .selectable(selected = on, role = Role.Tab) { tab = t }
                            .testTag("editTab_${t.name}"),
                        contentAlignment = Alignment.Center,
                    ) { Text(t.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
                }
            }
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 20.dp)) {
                when (tab) {
                    EditTab.Rail -> RailTab(views, onArrange = { EditSheetHost.arrange = true; onDismiss() })
                    EditTab.Widgets -> WidgetsTab(views)
                    EditTab.Modes -> ModesTab()
                    EditTab.Recents -> RecentsTab()
                }
            }
        }
    }
}

@Composable
private fun RailTab(views: AciViewsState, onArrange: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    SectionHead("ACI views · drag to reorder")
    ViewsList(views)
    Note("ACI home and the ACI list follow this order.")

    SectionHead("On the Home and Code drawer")
    val added = ShellEditPrefs.railViews(context)
    if (added.isNotEmpty()) Group {
        added.forEachIndexed { i, id ->
            val meta = AciViews.meta(id)
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).then(if (i > 0) Modifier.topBorder() else Modifier)
                    .padding(start = 12.dp, end = 4.dp).testTag("editRailView_$id"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
                Text(meta.label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                Box(
                    Modifier.size(40.dp).clip(RoundedCornerShape(8.dp))
                        .clickable(role = Role.Button, onClickLabel = "Remove ${meta.label} from the drawer") { ShellEditPrefs.toggleRailView(context, id) },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_x), null, tint = c.textTertiary, modifier = Modifier.size(15.dp)) }
            }
        }
    }
    Chips(AciViews.ids.filter { it !in added }, tagPrefix = "editRailAdd_") { ShellEditPrefs.toggleRailView(context, it) }
    Note("A view added here is its own row. Sections hold folders.")

    SectionHead("Drawer icons")
    Group {
        AciViews.ids.forEachIndexed { i, id ->
            SwitchRow(AciViews.meta(id).label, id in ShellEditPrefs.railIcons(context), "editDrawerIcon_$id", first = i == 0) {
                ShellEditPrefs.toggleRailIcon(context, id)
            }
        }
    }
    Note("Round shortcuts like Search. Each icon opens its view, in the order added.")

    SectionHead("Sections · Home and Code")
    Box(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp))
            .clickable(role = Role.Button, onClick = onArrange).testTag("editArrange"),
        contentAlignment = Alignment.Center,
    ) { Text("Put chats into sections in the drawer", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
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
private fun WidgetsTab(views: AciViewsState) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    SectionHead("Widgets · ${views.big.size.coerceAtMost(2)} of 2")
    Chips(views.visible, tagPrefix = "editWidget_", selected = { it in views.big }) { id ->
        AciViewsStore.update(context) { s ->
            if (id in s.big) s.toggleBig(id) else s.copy(big = (s.big + id).takeLast(2))
        }
    }
    Note("A widget is a big card at the top of the ACI list. A third pick replaces the older one.")

    SectionHead("Layout")
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(2.dp).selectableGroup()) {
        AciHomeLayout.entries.forEach { l ->
            val on = views.layout == l
            Row(
                Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp))
                    .background(if (on) c.bgPrimary else c.fillNeutral)
                    .selectable(selected = on, role = Role.RadioButton) { AciViewsStore.update(context) { it.withLayout(l) } }
                    .testTag("editLayout_${l.raw}"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
            ) {
                Icon(painterResource(l.icon), null, tint = if (on) c.textPrimary else c.textSecondary, modifier = Modifier.size(14.dp))
                Text(l.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
        }
    }

    SectionHead("ACI home widgets")
    Group {
        AciViews.widgetLabels.forEachIndexed { i, (id, label) ->
            SwitchRow(label, id in views.widgets, "editHomeWidget_$id", first = i == 0) { AciViewsStore.update(context) { it.toggleWidget(id) } }
        }
    }
}

@Composable
private fun ModesTab() {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val modes = ShellEditPrefs.modes(context)
    SectionHead("Modes")
    Group {
        modes.order.forEachIndexed { i, id ->
            val hidden = id in modes.hidden
            val label = when (id) { "chat" -> "Home"; "code" -> "Code"; "bot" -> "Bots"; else -> "ACI" }
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).then(if (i > 0) Modifier.topBorder() else Modifier)
                    .padding(start = 12.dp, end = 4.dp).testTag("editMode_$id"),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(label, color = if (hidden) c.textTertiary else c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                if (i > 0) Box(
                    Modifier.size(40.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClickLabel = "Move $label up") {
                        ShellEditPrefs.setModes(context) { m -> m.copy(order = m.order.toMutableList().also { it.removeAt(i); it.add(i - 1, id) }) }
                    },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_arrow_up), null, tint = c.textSecondary, modifier = Modifier.size(15.dp)) }
                Box(
                    Modifier.size(40.dp).clip(RoundedCornerShape(8.dp))
                        .clickable(role = Role.Button, enabled = hidden || modes.shown.size > 1, onClickLabel = if (hidden) "Show $label" else "Hide $label") {
                            ShellEditPrefs.setModes(context) { m -> m.copy(hidden = if (id in m.hidden) m.hidden - id else m.hidden + id) }
                        }
                        .semantics { stateDescription = if (hidden) "Hidden" else "Shown" },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(painterResource(DesignR.drawable.ph_eye), null, tint = if (hidden) c.textTertiary else c.textSecondary, modifier = Modifier.size(17.dp))
                        if (hidden) Box(Modifier.size(width = 20.dp, height = 1.5.dp).graphicsLayer { rotationZ = -40f }.background(c.textTertiary))
                    }
                }
            }
        }
    }
    Note("ACI and Bots have their own rows in the drawer.")
    SectionHead("Show the mode switcher")
    Group {
        SwitchRow("In the drawer", modes.inRail, "editModesInRail", first = true) { ShellEditPrefs.setModes(context) { it.copy(inRail = !it.inRail) } }
        SwitchRow("Above the composer", modes.inComposer, "editModesInComposer", first = false) { ShellEditPrefs.setModes(context) { it.copy(inComposer = !it.inComposer) } }
    }
    Note("One stays on, so you can always change mode.")
}

@Composable
private fun RecentsTab() {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val n = ShellEditPrefs.recentsCount(context)
    SectionHead("Recents shown")
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(2.dp).selectableGroup()) {
        ShellEditPrefs.recentsOptions.forEach { k ->
            val on = k == n
            Box(
                Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp)).background(if (on) c.bgPrimary else c.fillNeutral)
                    .selectable(selected = on, role = Role.RadioButton) { ShellEditPrefs.setRecentsCount(context, k) }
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

/** The views, each with show / hide and a grip; dragging the grip moves the row one place per half a row. */
@Composable
private fun ViewsList(views: AciViewsState) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val rowPx = with(LocalDensity.current) { RowHeight.toPx() }
    var dragId by remember { mutableStateOf<String?>(null) }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    fun move(id: String, by: Int): Boolean {
        val order = AciViewsStore.current(context).order
        val from = order.indexOf(id)
        val to = from + by
        if (from < 0 || to !in order.indices) return false
        AciViewsStore.update(context) { it.move(from, to) }
        return true
    }
    Group {
        views.order.forEachIndexed { index, id ->
            key(id) {
                val meta = AciViews.meta(id)
                val hidden = id in views.hidden
                val dragging = dragId == id
                Row(
                    Modifier.fillMaxWidth().height(RowHeight)
                        .zIndex(if (dragging) 1f else 0f)
                        .graphicsLayer { translationY = if (dragging) dragOffset else 0f; shadowElevation = if (dragging) 8f else 0f }
                        .background(c.bgPrimary)
                        .then(if (index > 0 && !dragging) Modifier.topBorder() else Modifier)
                        .semantics {
                            customActions = listOfNotNull(
                                if (index > 0) CustomAccessibilityAction("Move up") { move(id, -1) } else null,
                                if (index < views.order.lastIndex) CustomAccessibilityAction("Move down") { move(id, 1) } else null,
                            )
                        }
                        .padding(start = 12.dp, end = 4.dp)
                        .testTag("aciEditView_$id"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(Modifier.weight(1f).alpha(if (hidden) 0.45f else 1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
                        Text(meta.label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1)
                    }
                    Box(
                        Modifier.size(40.dp).clip(RoundedCornerShape(8.dp))
                            .clickable(role = Role.Button, onClickLabel = if (hidden) "Show ${meta.label}" else "Hide ${meta.label}") {
                                AciViewsStore.update(context) { it.toggleHidden(id) }
                            }
                            .semantics { stateDescription = if (hidden) "Hidden" else "Shown" }
                            .testTag("aciEditHide_$id"),
                        contentAlignment = Alignment.Center,
                    ) {
                        // No eye-slash glyph in core/design: a hidden view shows the eye dimmed with a strike.
                        Box(contentAlignment = Alignment.Center) {
                            Icon(painterResource(DesignR.drawable.ph_eye), null, tint = if (hidden) c.textTertiary else c.textSecondary, modifier = Modifier.size(17.dp))
                            if (hidden) Box(Modifier.size(width = 20.dp, height = 1.5.dp).graphicsLayer { rotationZ = -40f }.background(c.textTertiary))
                        }
                    }
                    // Grip: drag to reorder (a drag of half a row moves it one place).
                    Box(
                        Modifier.size(40.dp)
                            .pointerInput(id) {
                                detectDragGestures(
                                    onDragStart = { dragId = id; dragOffset = 0f },
                                    onDragEnd = { dragId = null; dragOffset = 0f },
                                    onDragCancel = { dragId = null; dragOffset = 0f },
                                ) { change, amount ->
                                    change.consume()
                                    dragOffset += amount.y
                                    while (dragOffset > rowPx / 2 && move(id, 1)) dragOffset -= rowPx
                                    while (dragOffset < -rowPx / 2 && move(id, -1)) dragOffset += rowPx
                                }
                            }
                            .testTag("aciEditGrip_$id"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_dots_three_vertical), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
                    }
                }
            }
        }
    }
}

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
