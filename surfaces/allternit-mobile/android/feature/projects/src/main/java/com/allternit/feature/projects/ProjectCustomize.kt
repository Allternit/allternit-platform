package com.allternit.feature.projects

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.CustomizeChips
import com.allternit.core.design.CustomizeField
import com.allternit.core.design.CustomizeFold
import com.allternit.core.design.CustomizeHint
import com.allternit.core.design.CustomizeLabel
import com.allternit.core.design.CustomizeRequest
import com.allternit.core.design.CustomizeSeg
import com.allternit.core.design.CustomizeSwatches
import com.allternit.core.design.CustomizeSwitchRow
import com.allternit.core.design.CustomizeTab
import com.allternit.core.design.CustomizeTarget
import com.allternit.core.design.CustomizeTextAction
import com.allternit.core.design.HoldDeleteButton
import com.allternit.core.design.LocalLookChrome
import com.allternit.feature.artifacts.WorkspaceRuntime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** A colour is typed or tapped many times in a row; the cover is saved once it rests. */
private const val COVER_SAVE_DELAY_MS = 400L

/** The banner and cover colours (allternit-ai BANNER_SWATCHES). */
val bannerSwatches: List<Pair<String?, String>> = listOf(
    "#0EA5E9" to "Sky", "#6366F1" to "Indigo", "#A855F7" to "Purple", "#D946EF" to "Fuchsia", "#EC4899" to "Pink",
    "#EF4444" to "Red", "#F97316" to "Orange", "#EAB308" to "Gold", "#84CC16" to "Lime", "#10B981" to "Emerald",
    "#06B6D4" to "Cyan", "#78716C" to "Stone", "#64748B" to "Slate", "#3B82F6" to "Blue", "#14B8A6" to "Teal",
    "#22A06B" to "Green", "#D97706" to "Amber", "#D97757" to "Coral", "#E11D48" to "Rose", "#7C3AED" to "Violet",
)

/**
 * One project as the Customize sheet edits it. The project's page makes it and draws from the same [pad], so a change
 * shows behind the sheet at once. It outlives the page: Customize opened from Settings is still about the last project.
 *
 * The runtime only takes whole covers, so changes are kept as steps and put on top of the newest cover read; a cover
 * changed elsewhere meanwhile keeps its other settings. Writes go one at a time; one that fails is taken back.
 */
@Stable
class ProjectCustomizing(project: LibraryProject, val pad: ProjectPadStore, private val initial: Appearance?, private val onCover: (Appearance?) -> Unit) {
    private class Saved(val cover: Appearance?)

    var project: LibraryProject by mutableStateOf(project)
        internal set
    private val account = WorkspaceRuntime.accountKey
    private val computer = WorkspaceRuntime.selection
    internal val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** Its key in the Look document. */
    val lookScope: String get() = ProjectPadStore.scope(project.mode, project.nativeId)
    val target: CustomizeTarget.Project get() = CustomizeTarget.Project(project.mode.appearanceMode, project.nativeId, project.title)
    /** The account and computer it was read from are still the ones in use. */
    val usable: Boolean get() = WorkspaceRuntime.accountKey == account && WorkspaceRuntime.selection == computer

    private var saved: Saved? by mutableStateOf(null)
    private val edits = mutableStateListOf<(Appearance?) -> Appearance?>()
    private var timer: Job? = null
    private var sending by mutableStateOf(false)
    var loading by mutableStateOf(false); private set
    var problem by mutableStateOf<String?>(null); private set

    /** The saved cover has been read, so it can be changed. */
    val ready: Boolean get() = saved != null
    val saving: Boolean get() = sending || edits.isNotEmpty()
    /** As it is shown: what is saved, with the changes on their way. Null is a project without a cover of its own. */
    val cover: Appearance? get() = edits.fold(saved.let { if (it != null) it.cover else initial }) { shown, step -> step(shown) }

    suspend fun load() {
        if (saving || loading) return
        loading = true
        AppearanceClient.read(project.mode, project.nativeId)
            .onSuccess { if (!saving) { saved = Saved(it); problem = null; onCover(it) } }
            .onFailure { if (saved == null) problem = it.message }
        loading = false
    }

    fun change(step: (Appearance?) -> Appearance?) {
        if (saved == null) return
        edits.add(step)
        problem = null
        onCover(cover)
        timer?.cancel()
        // The save runs in its own coroutine, so a newer change cannot cut it off half way.
        timer = scope.launch { delay(COVER_SAVE_DELAY_MS); scope.launch { send() } }
    }

    fun edit(step: (Appearance) -> Appearance) = change { step(it ?: Appearance.Default) }

    /** The project goes back to having no cover of its own. */
    fun resetCover() { if (cover != null) change { null } }

    private suspend fun send() {
        if (sending) return
        sending = true
        while (edits.isNotEmpty()) {
            val before = saved?.cover
            val count = edits.size
            val next = edits.fold(before) { shown, step -> step(shown) }
            val failure = when {
                !usable -> "The account or selected computer changed. Reopen the project."
                next == before -> null
                else -> (AppearanceClient.put(project.mode, project.nativeId, next) as? AppearanceSave.Failed)?.message
            }
            if (failure == null) saved = Saved(next)
            repeat(count) { edits.removeAt(0) }
            if (failure != null) {
                problem = "$failure The cover is back to how it was."
                onCover(cover)
            }
        }
        sending = false
    }

    /** A dashboard change that replaces the tiles, held until the person says yes. */
    internal class Replacement(val title: String, val done: () -> Unit = {}, val change: (ProjectPad) -> ProjectPad)

    internal var replacement: Replacement? by mutableStateOf(null)
    /** What a new project of this kind starts with; the dashboard part keeps it up to date. */
    internal var startsWith: PadTemplate by mutableStateOf(builtInDefault(project.mode))

    /** Asks, then puts back the arrangement a new project has. Notes, links, the checklist and quick actions stay. */
    fun resetDashboard() {
        val d = defaultPad(project.mode, startsWith)
        replacement = Replacement("Back to the first dashboard?") {
            it.copy(layout = d.layout, colors = d.colors, template = d.template, tiles = d.tiles, extra = JsonObject(it.extra - "hidden"))
        }
    }

    companion object {
        /** The project on screen, or the last one that was. */
        var latest: ProjectCustomizing? by mutableStateOf(null)
            private set

        internal fun show(it: ProjectCustomizing) { latest = it }
    }
}

/** Makes this project the one Customize is about; the result opens the sheet on it. */
@Composable
internal fun rememberProjectCustomize(project: LibraryProject, look: Appearance?, pad: ProjectPadStore, onLook: (Appearance?) -> Unit): () -> Unit {
    val customizing = remember(pad) { ProjectCustomizing(project, pad, look, onLook) }
    if (customizing.project != project) customizing.project = project
    DisposableEffect(customizing) {
        ProjectCustomizing.show(customizing)
        onDispose {}
    }
    val chrome = LocalLookChrome.current
    return { chrome.openCustomize(CustomizeRequest(CustomizeTab.This, target = customizing.target)) }
}

@Composable
private fun Problem(text: String) {
    Text(text, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
}

private val ARTS = listOf("title" to "Title", "symbol" to "Symbol", "text" to "Text", "image" to "Image", "none" to "None")
private fun named(vararg ids: String) = ids.map { it to it.replaceFirstChar { ch -> ch.uppercase() } }

/** Customize > a project > Cover (allternit-ai ProjectCover): every change saves by itself. */
@Composable
fun ProjectCoverControls(state: ProjectCustomizing, locked: Boolean) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val project = state.project
    val cover = state.cover ?: Appearance.Default
    val enabled = !locked && state.ready
    var imageProblem by remember { mutableStateOf<String?>(null) }
    // Looking through these changes nothing until there is something to show for it.
    var browse by remember(project.id, cover.art) { mutableStateOf<String?>(null) }
    val art = browse ?: cover.art
    LaunchedEffect(state) { if (!locked) state.load() }

    fun field(key: String, value: String) = state.edit { it.withField(key, JsonPrimitive(value)) }
    fun style(key: String, value: String) = state.edit { it.withCover(key, JsonPrimitive(value)) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) scope.launch {
            val url = withContext(Dispatchers.IO) { encodeCoverImage(context, uri) }
            imageProblem = if (url == null) "That image could not be used. Try another one." else null
            if (url != null) state.edit { it.withField("image", JsonPrimitive(url)).withCover("art", JsonPrimitive("image")) }
        }
    }

    if (!locked && !state.ready) {
        if (state.loading) CustomizeHint("Loading the cover…")
        else Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.weight(1f)) { state.problem?.let { Problem(it) } }
            CustomizeTextAction("Try again", "customizeCoverRetry") { scope.launch { state.load() } }
        }
    } else state.problem?.let { Problem(it) }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        FolderCover(state.cover, project.title, project.mode, width = 92.dp)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            CustomizeLabel("Presets")
            val on = if (state.cover == null) "classic" else cover.cover.str("preset")
            CustomizeChips(coverPresets.map { it to it.name }, { it.id == on }, "folderPreset", single = true, enabled = enabled) { p ->
                state.edit { now ->
                    var next = now
                    p.color?.let { next = next.withField("color", JsonPrimitive(it)).withField("bannerColor", JsonPrimitive(it)) }
                    listOf("art" to p.art, "font" to p.font, "place" to p.place, "pattern" to p.pattern, "frame" to p.frame, "edge" to p.edge, "preset" to p.id)
                        .forEach { (key, value) -> next = next.withCover(key, JsonPrimitive(value)) }
                    next
                }
            }
        }
    }
    CustomizeSeg("Cover art", ARTS, art, "folderArt", enabled = enabled) { next ->
        browse = next
        if (!(next == "text" && cover.text.isEmpty()) && !(next == "image" && cover.image == null)) style("art", next)
    }
    when (art) {
        "symbol" -> CustomizeChips(folderSymbols.map { (id, glyph) -> id to "$glyph  $id" }, { it == cover.symbol }, "folderSymbol", single = true, enabled = enabled) { symbol ->
            state.edit { it.withField("symbol", JsonPrimitive(symbol)).withCover("art", JsonPrimitive("symbol")) }
        }
        "text" -> CustomizeField(cover.text, "Cover text or emoji", "Text or emoji (12 characters)", "folderCoverText", 12, enabled = enabled) { typed ->
            state.edit { it.withField("text", JsonPrimitive(typed)).withCover("art", JsonPrimitive(if (typed.isEmpty()) "title" else "text")) }
        }
        "image" -> {
            if (cover.image == null) CustomizeHint("Choose an image to use it as cover art.")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CustomizeTextAction(if (cover.image != null) "Change image" else "Choose image", "folderChooseImage", enabled = enabled) {
                    pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }
                val image = cover.image
                if (image != null && enabled) HoldDeleteButton(
                    localCancellationKey = "cover:${WorkspaceRuntime.accountKey}:$image", localTitle = "Remove cover image",
                    onClick = {
                        state.edit { now ->
                            if (now.image != image) now
                            else Appearance(JsonObject(now.raw - "image")).let { if (it.art == "image") it.withCover("art", JsonPrimitive("title")) else it }
                        }
                    },
                ) { Text("Remove image", color = AllternitStatic.StatusError) }
            }
            imageProblem?.let { Problem(it) }
        }
    }
    CustomizeLabel("Colour")
    CustomizeSwatches("Colour", cover.color, bannerSwatches, "folderColor", enabled = enabled) { hex ->
        if (hex != null) state.edit { it.withField("color", JsonPrimitive(hex)).withField("bannerColor", JsonPrimitive(hex)) }
    }
    CustomizeFold("Cover style", "10 settings", "folderStyle") {
        CustomizeLabel("Font")
        CustomizeSeg("Font", named("mono", "serif", "sans", "typewriter"), cover.font, "folderFont", enabled = enabled) { style("font", it) }
        CustomizeLabel("Position")
        CustomizeSeg("Position", named("top", "center", "bottom"), cover.place, "folderPlace", enabled = enabled) { style("place", it) }
        CustomizeLabel("Pattern")
        CustomizeSeg("Pattern", named("plain", "grain", "linen", "grid", "dots", "stripes", "blueprint", "circuit"), cover.pattern, "folderPattern", enabled = enabled) { style("pattern", it) }
        CustomizeLabel("Frame")
        CustomizeSeg("Frame", named("none", "dotted", "double"), cover.frame, "folderFrame", enabled = enabled) { style("frame", it) }
        CustomizeLabel("Edge")
        CustomizeSeg("Edge", named("ink", "soft", "shadow"), cover.edge, "folderEdge", enabled = enabled) { style("edge", it) }
        CustomizeLabel("Sheets of paper")
        CustomizeSeg("Sheets of paper", (0..3).map { it to "$it" }, cover.sheets, "folderSheets", enabled = enabled) { n -> state.edit { it.withCover("sheets", JsonPrimitive(n)) } }
        if (enabled) {
            ColorWellRow("Paper colour", cover.paperColor, "folderPaper") { field("paperColor", it) }
            ColorWellRow("Tab colour", cover.tabColor, "folderTab") { style("tabColor", it) }
        }
        CustomizeField(cover.tabLabel, "Tab label", "Tab label (up to 8 characters)", "folderTabLabel", 8, enabled = enabled) { style("tabLabel", it) }
        CustomizeSwitchRow("Show mode label", cover.showMode, "folderShowMode", enabled = enabled) { on -> state.edit { it.withCover("showMode", JsonPrimitive(on)) } }
    }
    if (enabled) CustomizeHint(if (state.saving) "Saving…" else "Saved")
}

private val ProjectPad.hidden: List<String> get() = (extra["hidden"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.content }
private fun ProjectPad.withHidden(ids: List<String>) = copy(extra = JsonObject(extra + ("hidden" to JsonArray(ids.map { JsonPrimitive(it) as JsonElement }))))

/** Shows or hides a tile: a style keeps a list of hidden tiles, the free pad a list of tiles. */
internal fun ProjectPad.toggled(id: PadTileId): ProjectPad = when {
    isStyle -> withHidden(if (id.raw in hidden) hidden - id.raw else hidden + id.raw)
    // No longer the template it came from, so that one can be picked again.
    tiles.any { it.id == id } -> copy(template = null, tiles = tiles.filter { it.id != id })
    tiles.size < 24 -> copy(template = null, tiles = tiles + PadTile(id, id.defaultSize))
    else -> this
}

/** Customize > a project > Dashboard (allternit-ai ProjectDashboard). Tile order and sizes stay on the dashboard's own Edit. */
@Composable
fun ProjectDashboardControls(state: ProjectCustomizing, locked: Boolean) {
    val scope = rememberCoroutineScope()
    val store = state.pad
    val pad = store.pad
    val enabled = !locked && store.canEdit
    var words by remember { mutableStateOf("") }
    var naming by remember { mutableStateOf(false) }
    var templateName by remember { mutableStateOf("") }
    // The account's saved templates (cloud-api account/pad-templates).
    val yours = remember { PadTemplatesClient() }
    LaunchedEffect(locked) { if (!locked && !yours.loaded) yours.load() }
    val startsWith = yours.defaultTemplate(state.project.mode)
    LaunchedEffect(startsWith) { state.startsWith = startsWith }
    // A question left open does not come back with the next visit.
    DisposableEffect(state) { onDispose { state.replacement = null } }

    fun save(next: ProjectPad) = store.save(next, state.scope)
    fun apply(tpl: PadTemplate) {
        state.replacement = ProjectCustomizing.Replacement("Use ${tpl.name}?") {
            it.copy(layout = "pad", template = tpl.id, tiles = tpl.tiles, actions = tpl.actions.ifEmpty { it.actions }, extra = JsonObject(it.extra - "hidden"))
        }
    }

    if (!locked) (store.error ?: store.status)?.let { note ->
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            CustomizeHint(note, Modifier.weight(1f))
            CustomizeTextAction("Try again", "customizePadRetry") { scope.launch { store.load() } }
        }
    }
    CustomizeLabel("Templates")
    TemplateGrid(builtInPadTemplates, pad, enabled, ::apply)
    CustomizeLabel("Your templates")
    when {
        locked -> CustomizeHint("Templates you save show here.")
        yours.loading -> CustomizeHint("Loading your templates…")
        yours.error != null -> Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            CustomizeHint(yours.error.orEmpty(), Modifier.weight(1f))
            CustomizeTextAction("Retry", "padYourTemplatesRetry") { scope.launch { yours.load() } }
        }
        yours.templates.isEmpty() -> CustomizeHint("Templates you save show here.")
        else -> TemplateGrid(yours.templates, pad, enabled, ::apply)
    }
    CustomizeTextAction(if (yours.saving) "Saving…" else "Save this one as a template", "padSaveTemplate", enabled = enabled && yours.loaded && !yours.saving && pad.tiles.isNotEmpty()) {
        templateName = ""
        naming = true
    }
    yours.message?.let { CustomizeHint(it) }

    CustomizeLabel("Colours")
    val own = pad.colors.split(",").takeIf { it.size == 2 && it.all { h -> h.startsWith("#") } }
    ColourChips(pad.colors, own != null, enabled) { save(pad.copy(colors = it)) }
    if (own != null && enabled) {
        ColorWellRow("Main", own[0], "padColorMain") { hex -> save(store.pad.copy(colors = "$hex,${own[1]}")) }
        ColorWellRow("Accent", own[1], "padColorAccent") { hex -> save(store.pad.copy(colors = "${own[0]},$hex")) }
    }

    CustomizeLabel("Tiles")
    CustomizeChips(
        PadTileId.entries.filter { it.style || !pad.isStyle }.map { it to it.title },
        { id -> if (pad.isStyle) id.raw !in pad.hidden else pad.tiles.any { it.id == id } }, "padTile", enabled = enabled,
    ) { save(pad.toggled(it)) }
    CustomizeHint("Change their order and size with Edit on the dashboard.")

    CustomizeLabel("Full page styles")
    CustomizeChips(listOf("pad" to "Free pad") + projectStyles.map { it.id to it.name }, { it == pad.layout }, "padStyle", single = true, enabled = enabled) { save(pad.copy(layout = it)) }

    CustomizeFold("Describe one", "Built for you", "padDescribe") {
        OutlinedTextField(
            words, { words = it.take(400) }, enabled = enabled, minLines = 2, maxLines = 5,
            placeholder = { Text("Just decisions, notes and links") },
            modifier = Modifier.fillMaxWidth().testTag("padDescribeWords").semantics { contentDescription = "Describe your dashboard" },
        )
        CustomizeTextAction("Build it", "padDescribeBuild", enabled = enabled && words.isNotBlank()) {
            val tiles = tilesForPrompt(words).map { PadTile(it, it.defaultSize) }
            // The words stay until then, so Cancel leaves them to change.
            state.replacement = ProjectCustomizing.Replacement("Use this dashboard?", done = { words = "" }) { it.copy(layout = "pad", template = null, tiles = tiles) }
        }
    }
    CustomizeFold("New projects start with", "By kind", "padDefaults") {
        ProjectMode.entries.forEach { mode ->
            DefaultRow(mode, yours.defaultTemplate(mode), builtInPadTemplates + yours.templates, enabled && yours.loaded && !yours.saving) { id ->
                scope.launch { yours.setDefault(mode, id) }
            }
        }
        yours.defaultsProblem?.let { CustomizeHint(it) }
    }

    if (naming) AlertDialog(
        onDismissRequest = { naming = false },
        title = { Text("Save as template") },
        text = { OutlinedTextField(templateName, { templateName = it.take(40) }, singleLine = true, placeholder = { Text("Template name") }, modifier = Modifier.testTag("padTemplateName")) },
        confirmButton = {
            TextButton(enabled = templateName.isNotBlank(), onClick = {
                naming = false
                scope.launch { yours.save(templateName.trim(), store.pad.tiles, store.pad.actions) }
            }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = { naming = false }) { Text("Cancel") } },
    )
    state.replacement?.let { next ->
        AlertDialog(
            onDismissRequest = { state.replacement = null },
            title = { Text(next.title) },
            text = { Text("This replaces the tiles. Your notes, links and checklist stay.") },
            confirmButton = {
                TextButton(onClick = {
                    if (enabled) {
                        save(next.change(store.pad))
                        next.done()
                    }
                    state.replacement = null
                }) { Text("Replace tiles") }
            },
            dismissButton = { TextButton(onClick = { state.replacement = null }) { Text("Cancel") } },
        )
    }
}

/** What new projects of one kind start with. */
@Composable
private fun DefaultRow(mode: ProjectMode, current: PadTemplate, options: List<PadTemplate>, enabled: Boolean, onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(enabled = enabled, role = Role.DropdownList) { open = true }.testTag("padDefault${mode.raw}"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(mode.label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        Box {
            Text(current.name, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                options.forEach { tpl ->
                    DropdownMenuItem(text = { Text(tpl.name) }, onClick = { open = false; if (tpl.id != current.id) onPick(tpl.id) }, modifier = Modifier.testTag("padDefault${mode.raw}_${tpl.id}"))
                }
            }
        }
    }
}

/** Templates two in a row, each drawn small in the project's colours. */
@Composable
private fun TemplateGrid(templates: List<PadTemplate>, pad: ProjectPad, enabled: Boolean, onPick: (PadTemplate) -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        templates.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                pair.forEach { tpl ->
                    val on = !pad.isStyle && pad.template == tpl.id
                    Column(
                        Modifier.weight(1f).clip(shape).background(c.fillNeutral)
                            .border(if (on) 2.dp else 0.dp, if (on) c.textPrimary else Color.Transparent, shape)
                            .clickable(enabled = enabled, onClickLabel = "Use ${tpl.name}", role = Role.Button) { if (!on) onPick(tpl) }
                            .semantics { selected = on }.testTag("padTemplate${tpl.id}").padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        MiniPad(tpl.tiles, padAccent(pad.colors))
                        Text(tpl.name, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        if (tpl.blurb.isNotEmpty()) Text(tpl.blurb, color = c.textSecondary, fontSize = 12.sp)
                    }
                }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

/** Up to three rows of a template's tiles, four small tiles wide. */
@Composable
private fun MiniPad(tiles: List<PadTile>, color: Color) {
    val rows = remember(tiles) {
        val out = mutableListOf<MutableList<Int>>()
        tiles.forEach { tile ->
            val span = when (tile.size) { PadSize.S -> 1; PadSize.M, PadSize.L -> 2; PadSize.W -> 4 }
            val last = out.lastOrNull()
            if (last != null && last.sum() + span <= 4) last.add(span) else out.add(mutableListOf(span))
        }
        out.take(3)
    }
    Column(Modifier.height(45.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        rows.forEachIndexed { i, row ->
            Row(Modifier.fillMaxWidth().height(13.dp), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                row.forEachIndexed { j, span ->
                    Box(Modifier.weight(span.toFloat()).height(13.dp).clip(RoundedCornerShape(3.dp)).background(color.copy(alpha = if (i == 0 && j == 0) 1f else 0.45f)))
                }
                val spare = 4 - row.sum()
                if (spare > 0) Spacer(Modifier.weight(spare.toFloat()))
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ColourChips(colors: String, own: Boolean, enabled: Boolean, onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    val rainbow = remember { Brush.sweepGradient(listOf(Color.Red, Color.Yellow, Color.Green, Color.Cyan, Color.Blue, Color.Magenta, Color.Red)) }
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        (padColorSets.map { (id, set) -> Triple(id, set.first, set.second as Color?) } + Triple("#C8451F,#2F54EB", "Your own", null)).forEach { (id, name, dot) ->
            val on = if (dot == null) own else colors == id
            Row(
                Modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (on) c.textPrimary else c.fillNeutral)
                    .selectable(selected = on, enabled = enabled, role = Role.RadioButton) { if (!on) onPick(id) }
                    .testTag("padColors${if (dot == null) "Own" else id}").padding(horizontal = 14.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(Modifier.size(14.dp).clip(CircleShape).then(if (dot != null) Modifier.background(dot) else Modifier.background(rainbow)))
                Text(name, color = if (on) c.bgPrimary else if (enabled) c.textPrimary else c.textTertiary, fontSize = 14.5.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}
