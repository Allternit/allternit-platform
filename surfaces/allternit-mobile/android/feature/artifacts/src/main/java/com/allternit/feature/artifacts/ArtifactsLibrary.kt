package com.allternit.feature.artifacts

import com.allternit.core.api.gen.AgentModes
import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.unit.Dp
import com.allternit.core.design.DockSpec
import com.allternit.core.design.rememberDockOffset
import com.allternit.core.design.DockingBlockTitle
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.GlassPill
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.PolishHaptic
import com.allternit.core.design.TabPage
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import com.allternit.core.api.launchDeleteBound as launch
import androidx.compose.runtime.CompositionLocalProvider
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.LocalDockLeadState

// MARK: - Layout (iOS OverviewLayout: List, Grid, Deck), shared with Projects

enum class LibraryLayout(val raw: String, val label: String) {
    List("list", "List"), Grid("grid", "Grid"), Deck("deck", "Deck");

    companion object {
        fun load(context: Context, key: String, default: LibraryLayout = Grid): LibraryLayout {
            val raw = context.getSharedPreferences("allternit_library", Context.MODE_PRIVATE).getString(key, null)
            return entries.firstOrNull { it.raw == raw } ?: default
        }

        fun save(context: Context, key: String, layout: LibraryLayout) {
            context.getSharedPreferences("allternit_library", Context.MODE_PRIVATE).edit().putString(key, layout.raw).apply()
        }
    }
}

/**
 * iOS OverviewLayoutSwitch: ONE icon button that shows the NEXT view (List -> Grid -> Deck -> List)
 * and cycles on tap with a haptic tick. Tag `overviewLayoutCycle`; contentDescription "Show as grid".
 */
@Composable
fun <T> LayoutCycleButton(options: List<T>, selected: T, label: (T) -> String, onPick: (T) -> Unit, modifier: Modifier = Modifier, tag: String = "overviewLayoutCycle") {
    val haptic = androidx.compose.ui.platform.LocalHapticFeedback.current
    val i = options.indexOf(selected)
    val next = options[(i + 1) % options.size]
    val icon = when (label(next).lowercase()) {
        "grid" -> DesignR.drawable.ph_squares_four
        "deck" -> DesignR.drawable.ph_square_split_horizontal
        else -> DesignR.drawable.ph_list_bullets
    }
    Box(
        modifier.size(44.dp).testTag(tag)
            .clickable(role = Role.Button) {
                haptic.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.TextHandleMove)
                onPick(next)
            }
            .semantics { contentDescription = "Show as ${label(next).lowercase()}" },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(icon), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp))
    }
}

/**
 * The two-layout View button of the list pages without a Deck (Catalog, MCP Apps, Extensions, Computers): List <-> Grid.
 * Same one-button behaviour as [LibraryLayoutButton]; the icon shows the NEXT layout.
 */
@Composable
fun LibraryListGridButton(selected: LibraryLayout, modifier: Modifier = Modifier, onPick: (LibraryLayout) -> Unit) {
    LayoutCycleButton(listOf(LibraryLayout.List, LibraryLayout.Grid), selected, { it.label }, onPick, modifier)
}

/** The saved List / Grid pick for a page without a Deck; a stored Deck reads as List, and the default is List. */
fun LibraryLayout.Companion.loadListGrid(context: Context, key: String): LibraryLayout =
    load(context, key, LibraryLayout.List).let { if (it == LibraryLayout.Deck) LibraryLayout.List else it }

/**
 * The 2-column Grid for pages that already scroll in a verticalScroll column (a LazyVerticalGrid cannot nest there):
 * items in rows of two with equal-height cells, each cell drawn by [cell] (the page's existing card).
 */
@Composable
fun <T> LibraryTwoColumnGrid(items: List<T>, modifier: Modifier = Modifier, cell: @Composable (T) -> Unit) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                pair.forEach { Box(Modifier.weight(1f).fillMaxHeight()) { cell(it) } }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

/** The shared overview layout button for the three LibraryLayout views. */
@Composable
fun LibraryLayoutButton(selected: LibraryLayout, modifier: Modifier = Modifier, onPick: (LibraryLayout) -> Unit) {
    LayoutCycleButton(LibraryLayout.entries, selected, { it.label }, onPick, modifier)
}

/** A section label in a filter sheet. */
@Composable
fun FilterLabel(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 14.dp, bottom = 8.dp))
}

// MARK: - Studio kinds (iOS ArtifactStudioKind, gallery order)

enum class StudioKind(val raw: String, private val fallbackLabel: String, val description: String, val emptyTitle: String, val studioHint: String, val modeId: String?, val studioKind: String, val filterKind: String?, val deck: Int) {
    Docs("docs", "Docs", "A document you write and edit in place, with Allternit drafting alongside.", "Draft a plan, memo or brief with Allternit", "The document appears here as Allternit writes it, and opens in the editor.", "docs", "doc", "doc", DesignR.drawable.deck_docs),
    Sheets("sheets", "Sheets", "A spreadsheet for data, formulas, and charts.", "Paste your data and turn it into a sheet", "The sheet appears here as Allternit builds it, and opens in the editor.", "data", "sheet", "sheet", DesignR.drawable.deck_sheets),
    Slides("slides", "Slides", "A deck you can present, restyle, and export to PowerPoint.", "Paste your ideas and turn them into slides", "The deck appears here as Allternit builds it, and opens in the editor.", "slides", "slides", "slides", DesignR.drawable.deck_slides),
    Dashboard("dashboard", "Dashboards", "Live charts and tiles that query your connected tools.", "Describe the numbers you want to watch", "Live charts and tiles that query your connected tools appear here.", null, "dashboard", "dashboard", DesignR.drawable.deck_dashboard),
    Ops("ops", "Ops sheets", "Live status, logs and actions for a deploy, site, app or server.", "Describe the deploy, site, app or server to watch", "Live status, logs and actions appear here.", null, "ops", null, DesignR.drawable.deck_ops),
    Motion("motion", "Motion", "An animated explainer you can export as video.", "Describe a short animated explainer", "Scenes play here, and you can export the result as an MP4 on the web or Desktop.", null, "motion", "motion", DesignR.drawable.deck_motion),
    Design("design", "Design", "Screens, flows, and graphics laid out on a canvas in Allternit Design.", "Describe an idea and turn it into a design", "The design appears here when it's saved.", "website", "design", "design", DesignR.drawable.deck_design),
    Page("page", "Page", "A single web page you can share.", "Describe a page you want to share", "The page renders here as a live preview you can share.", "website", "page", "page", DesignR.drawable.deck_page),
    Research("research", "Deep Research", "A cited research report built from many sources.", "Ask a question and get a cited report", "The report fills in here as sources are read, with citations you can open.", "research", "doc", null, DesignR.drawable.deck_research),
    Build("build", "Build", "A website or app, built and previewed live.", "Describe a site or app and watch it build", "The site appears here as it builds, with a live preview you can click through.", "website", "page", null, DesignR.drawable.deck_build),
    Image("image", "Image", "Generate or edit an image from a prompt.", "Describe an image and Allternit will make it", "Each image renders here, and you can refine it or ask for variations.", "image", "image", "image", DesignR.drawable.deck_image),
    Video("video", "Video", "A generated video clip, with the length and format you ask for.", "Describe a clip, its length and format", "The clip renders here when it's ready.", "video", "video", null, DesignR.drawable.deck_video);

    /** Label and Beta badge come from the generated registry (AgentModes.gen.kt), the same text iOS and web show. */
    val label: String get() = AgentModes.mode(raw)?.label ?: fallbackLabel
    val isBeta: Boolean get() = AgentModes.mode(raw)?.beta ?: false

    companion object {
        /** Registry order (the mode list order), kinds the registry lacks last. */
        /** The studio kind a registry mode id starts. App has no kind of its own: it runs as a Build session (site or app). */
        fun forMode(id: String): StudioKind? = entries.firstOrNull { it.raw == id } ?: if (id == "app") Build else null

        val ordered: List<StudioKind> by lazy {
            val order = AgentModes.all.map { it.id }
            entries.sortedBy { k -> order.indexOf(k.raw).let { if (it < 0) Int.MAX_VALUE else it } }
        }
    }

    /** "Untitled <noun>" (Deep Research: "Untitled research"). */
    val newTitle: String get() = if (this == Research) "Untitled research" else "Untitled ${ArtifactKinds.noun(studioKind).lowercase()}"

    /** v2 template kind the org can turn off. */
    val templateKind: String? get() = when (this) { Research, Build, Image, Video -> null; else -> studioKind }
}

// MARK: - Store (iOS ArtifactLibraryStore)

class ArtifactLibraryStore {
    enum class Show { Saved, Archive }
    enum class Owner(val scope: String, val label: String) { All("all", "Everything"), Mine("mine", "Mine"), Shared("shared", "Shared with me") }

    var items by mutableStateOf<List<ArtifactSummary>>(emptyList()); private set
    var loading by mutableStateOf(false); private set
    var loaded by mutableStateOf(false); private set
    var loadingMore by mutableStateOf(false); private set
    var failure by mutableStateOf<ApiResult<*>?>(null); private set
    var notice by mutableStateOf<String?>(null)
    var show by mutableStateOf(Show.Saved)
    var owner by mutableStateOf(Owner.All)
    var kind by mutableStateOf<String?>(null)
    /** Who = Pinned: the artifacts pinned to the deck (a device-side filter, no reload). */
    var pinnedOnly by mutableStateOf(false)
    var query by mutableStateOf("")
    var counts by mutableStateOf<ArtifactCounts?>(null); private set
    var allows by mutableStateOf<(String) -> Boolean>({ true }); private set
    private var cursor: String? = null

    val filtered: Boolean get() = kind != null || pinnedOnly || owner != Owner.All || show != Show.Saved || query.isNotBlank()

    suspend fun load() {
        loading = true
        val r = ArtifactsV2Client.list(owner.scope, kind, query, null, show == Show.Archive)
        loading = false
        loaded = true
        when (r) {
            is ApiResult.Ok -> { items = r.value.items; cursor = r.value.nextCursor; failure = null }
            else -> failure = r
        }
    }

    suspend fun loadCounts() { counts = ArtifactsV2Client.counts("all") }
    suspend fun loadOrgSettings() { allows = ArtifactsV2Client.allowedKinds() }

    suspend fun loadMore() {
        val c = cursor ?: return
        if (loadingMore) return
        loadingMore = true
        val r = ArtifactsV2Client.list(owner.scope, kind, query, c, show == Show.Archive)
        loadingMore = false
        if (r is ApiResult.Ok) { items = items + r.value.items.filter { n -> items.none { it.id == n.id } }; cursor = r.value.nextCursor }
    }

    val hasMore: Boolean get() = cursor != null

    suspend fun setArchived(a: ArtifactSummary, archived: Boolean) {
        val r = ArtifactsV2Client.setArchived(a.id, archived)
        if (r is ApiResult.Ok) {
            items = items.filterNot { it.id == a.id }
            notice = if (archived) "Archived. You can restore it from Archive." else "Restored to saved work."
        } else {
            notice = "Couldn’t update your archive. Try again."
        }
    }

    suspend fun delete(a: ArtifactSummary): Boolean {
        val r = ArtifactsV2Client.delete(a.id)
        if (r is ApiResult.Ok || (r is ApiResult.HttpError && r.status == 404)) {
            items = items.filterNot { it.id == a.id }
            return true
        }
        notice = artifactError(r)
        return false
    }

    fun clearFilters() { kind = null; pinnedOnly = false; owner = Owner.All; show = Show.Saved; query = "" }
}

// MARK: - Library screen

/**
 * The Artifacts section (iOS ArtifactsLibraryView): the round ☰ header with the search and filter
 * pill, "Artifacts" with "+ New" (the mode list sheet), Your artifacts in List / Grid / Deck,
 * and every empty, offline, signed-out and error state with the iOS copy. A card opens the V2
 * artifact view; its ⋯ (and a long press, like the iOS context menu) opens Archive / Delete.
 * [studioChat] is the chat pane the studio shows for its session (the shell's chat screen).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ArtifactsLibraryScreen(
    signedIn: Boolean,
    leading: @Composable () -> Unit,
    studioChat: @Composable (sessionId: String) -> Unit,
    onOpenChat: (sessionId: String) -> Unit,
    onConnectors: () -> Unit,
    onSignIn: () -> Unit,
    initialArtifactId: String? = null,
    /** A studio session the composer just started (Artifacts redesign 6.2): the library opens straight into it. */
    initialStudio: StudioSession? = null,
    appPane: (@Composable (String) -> Unit)? = null,
    appChat: (@Composable (Boolean) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val store = remember(WorkspaceRuntime.accountKey) { ArtifactLibraryStore() }
    var layout by remember { mutableStateOf(LibraryLayout.load(context, LAYOUT_KEY)) }
    var searching by remember { mutableStateOf(false) }
    var filterOpen by remember { mutableStateOf(false) }
    var openId by remember(WorkspaceRuntime.accountKey) { mutableStateOf(initialArtifactId) }
    var tabs by remember(WorkspaceRuntime.accountKey) { mutableStateOf(emptyList<String>()) }
    LaunchedEffect(openId) { openId?.let { if (it !in tabs) tabs = tabs + it } }
    // The older version openId shows (null = the latest), and the stack whose versions are listed.
    var openVersion by remember(WorkspaceRuntime.accountKey) { mutableStateOf<Int?>(null) }
    var stackFor by remember(WorkspaceRuntime.accountKey) { mutableStateOf<ArtifactSummary?>(null) }
    var officeOpen by remember { mutableStateOf(false) }
    var trashOpen by remember { mutableStateOf(false) }
    if (trashOpen) { RecentlyDeletedScreen(onBack = { trashOpen = false }); return }
    val deletionRevision by com.allternit.core.api.DeletionReceipts.revision.collectAsState()
    LaunchedEffect(deletionRevision) { if (signedIn && deletionRevision > 0) store.load() }
    var actionsFor by remember { mutableStateOf<ArtifactSummary?>(null) }
    var studio by remember { mutableStateOf(initialStudio) }
    var launching by remember { mutableStateOf<StudioKind?>(null) }
    var searchJob by remember { mutableStateOf<Job?>(null) }
    // Recent searches (iOS recentSearches): newest first, 8 kept, one SharedPreferences string split on newlines.
    val prefs = remember { context.getSharedPreferences("allternit_artifacts", Context.MODE_PRIVATE) }
    var recents by remember { mutableStateOf(prefs.getString("artifacts.recentSearches", "").orEmpty().split("\n").filter { it.isNotBlank() }) }
    fun saveRecents(list: List<String>) { prefs.edit().putString("artifacts.recentSearches", list.joinToString("\n")).apply() }
    fun rememberSearch(text: String) {
        val t = text.trim(); if (t.isEmpty()) return
        recents = (listOf(t) + recents.filter { !it.equals(t, ignoreCase = true) }).take(8).also(::saveRecents)
    }
    var newOpen by remember { mutableStateOf(false) }
    var chip by remember { mutableStateOf(ShowChip.Everything) }
    var appRows by remember { mutableStateOf<List<AppShelfRow>>(emptyList()) }
    var appsReload by remember { mutableStateOf(0) }
    var installFor by remember { mutableStateOf<InstallRequest?>(null) }
    var makeAppFor by remember { mutableStateOf<ArtifactSummary?>(null) }
    var reachFor by remember { mutableStateOf<ArtifactSummary?>(null) }
    var makeAppPage by remember { mutableStateOf(false) }
    var appPage by remember { mutableStateOf<Pair<String, String>?>(null) }
    val appIds = remember(appRows) { appRows.mapNotNull { it.artifactId }.toSet() }
    val pins = DeckPins.pins

    fun reload() { scope.launch { store.load() } }
    /** An app opens as the app; any other file with older versions lists them. */
    fun openCard(a: ArtifactSummary) { if (a.id !in appIds && a.isStack) stackFor = a else openId = a.id }
    val pdfPicker = rememberPdfPicker(
        scope, onUploading = { store.notice = it },
        onUploaded = { r -> r.onSuccess { id -> store.notice = null; reload(); openId = id }.onFailure { store.notice = it.message } },
    )

    fun clearAll() { store.clearFilters(); chip = ShowChip.Everything; reload() }
    fun pickChip(next: ShowChip) {
        chip = next
        val owner = if (next == ShowChip.Shared) ArtifactLibraryStore.Owner.Shared else ArtifactLibraryStore.Owner.All
        if (owner != store.owner) { store.owner = owner; reload() }
    }

    LaunchedEffect(store, signedIn) {
        if (signedIn) {
            DeckPins.load(context)
            store.load()
            store.loadOrgSettings()
            store.loadCounts()
        }
    }

    // Full-screen covers, like iOS fullScreenCover.
    ArtifactOfficeHooks.documents?.let { office ->
        if (officeOpen) { office({ officeOpen = false; reload() }); return }
    }
    openId?.let { id ->
        androidx.compose.runtime.key(id) {
            AppWorkspaceHost(id, signedIn && id in appIds, appPane, appChat) {
                V2ArtifactScreen(artifactId = id, onClose = { openId = null; openVersion = null; reload() }, onOpenChat = onOpenChat, onSignIn = onSignIn, version = openVersion)
            }
        }
        return
    }
    fun startSession(kind: StudioKind, sessionKind: String? = null) {
        if (launching != null) return
        launching = kind
        scope.launch {
            val r = ArtifactStudioLauncher.launch(context, kind, sessionKind = sessionKind)
            launching = null
            r.onSuccess { studio = it }.onFailure { store.notice = "Couldn't start a ${ArtifactKinds.noun(kind.studioKind).lowercase()} session. ${it.message ?: ""}".trim() }
        }
    }

    // Build on the Make an app page: the same App-mode session, with the idea kept in its metadata.
    fun buildApp(idea: String) {
        val kind = StudioKind.forMode("app") ?: return
        if (launching != null) return
        launching = kind
        scope.launch {
            val r = ArtifactStudioLauncher.launch(context, kind, sessionKind = "app")
            launching = null
            makeAppPage = false
            r.onSuccess { s ->
                if (idea.isNotBlank()) LibraryNet.send("PATCH", "agent-sessions/${LibraryNet.escape(s.sessionId)}", kotlinx.serialization.json.buildJsonObject {
                    put("metadata", kotlinx.serialization.json.buildJsonObject {
                        put("artifactSession", kotlinx.serialization.json.buildJsonObject {
                            put("kind", kotlinx.serialization.json.JsonPrimitive("app")); put("title", kotlinx.serialization.json.JsonPrimitive(s.title)); put("brief", kotlinx.serialization.json.JsonPrimitive(idea))
                        })
                    })
                })
                studio = s
            }.onFailure { store.notice = "Couldn't start an app session. ${it.message ?: ""}".trim() }
        }
    }

    // One list for "+ New" and the empty library: the deck's modes. PDF picks a file; the rest start a session.
    fun launchMode(e: com.allternit.core.api.gen.AgentModeEntry) {
        if (e.launchType == com.allternit.core.api.gen.AgentModeLaunchType.PICK) { pdfPicker(); return }
        StudioKind.forMode(e.id)?.let { startSession(it, sessionKind = e.id.takeIf { m -> m == "app" }) }
    }

    // Declared after the local functions above: Kotlin local functions must be defined before use.
    if (makeAppPage) { MakeAnApp(onBuild = ::buildApp, onClose = { makeAppPage = false }, busy = launching != null); return }
    studio?.let { s ->
        ArtifactStudioScreen(session = s, chatPane = studioChat, onClose = { studio = null; reload() }, onOpenArtifact = { openId = it })
        return
    }

    Box(Modifier.fillMaxSize()) {
    Box(Modifier.fillMaxSize().statusBarsPadding().testTag("artifactsLibrary")) {
    val gridState = rememberLazyGridState()
    // A short grid still docks at its bottom; one that does not overflow never docks.
    val dockOffset = rememberDockOffset(gridState)
    Column(Modifier.fillMaxSize()) {
        Spacer(Modifier.height(52.dp))
        if (searching) {
            if (store.query.isBlank() && recents.isNotEmpty()) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Recent", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    Text("Clear", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.clickable(role = Role.Button) { recents = emptyList(); saveRecents(emptyList()) }.padding(8.dp))
                }
                recents.forEach { term ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) {
                            store.query = term; searchJob?.cancel(); searchJob = scope.launch { store.load() }
                        }.padding(horizontal = 16.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_clock), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
                        Text(term, color = c.textPrimary, fontSize = 15.sp)
                    }
                }
            }
        }
        val modes = newArtifactModes(store.allows)
        val base = if (chip == ShowChip.Apps) store.items.filter { it.id in appIds } else store.items
        val shown = if (store.pinnedOnly) base.filter { DeckPins.isPinned(it.id) } else base
        val columns = if (layout == LibraryLayout.Grid) 2 else 1
        LazyVerticalGrid(
            columns = GridCells.Fixed(columns),
            state = gridState,
            modifier = Modifier.weight(1f).fillMaxWidth(),
            contentPadding = PaddingValues(start = 14.dp, end = 14.dp, bottom = LibraryOrbClearance),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val full: androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope.() -> GridItemSpan = { GridItemSpan(maxLineSpan) }
            val visibleTabs = tabs.mapNotNull { id -> store.items.firstOrNull { it.id == id } }
            if (signedIn && visibleTabs.isNotEmpty()) item(key = "open-artifacts", span = full) {
                LazyRow {
                    items(visibleTabs.size, key = { visibleTabs[it].id }) { index ->
                        val tab = visibleTabs[index]
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            TextButton(onClick = { openId = tab.id }) {
                                Text(tab.title, maxLines = 1, modifier = Modifier.width(144.dp), color = c.textPrimary)
                            }
                            LibraryIconButton(DesignR.drawable.ph_x, "Close ${tab.title}", iconSize = 14) {
                                tabs = tabs - tab.id
                            }
                        }
                    }
                }
            }

            if (signedIn) item(key = "workspace-data", span = full) {
                Column { TextButton(onClick = { trashOpen = true }) { Text("Recently deleted") }; DriveMountEntry() }
            }
            item(key = "title", span = full) {
                Box(Modifier.fillMaxWidth()) {
                    TabPage(
                        description = "Docs, sheets, slides and pages you can edit, share and export.",
                        modifier = Modifier.bleed(14.dp),
                        title = { Box(Modifier.padding(top = 4.dp).height(DockSpec.BH.dp).semantics { heading(); contentDescription = "Artifacts" }) },
                    ) {}
                }
            }
            if (ArtifactOfficeHooks.documents != null) item(key = "office", span = full) {
                GlassPill(onClick = { officeOpen = true }, modifier = Modifier.testTag("artifactsOfficeDocuments"), height = 38.dp) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                        Icon(painterResource(DesignR.drawable.deck_docs), null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
                        Text("Allternit Office", color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
            item(key = "yours", span = full) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (signedIn) {
                        ArtifactsShowChips(chip, ::pickChip, Modifier.padding(top = 4.dp))
                        if (chip == ShowChip.Everything || chip == ShowChip.Apps) {
                            ArtifactAppsRow(
                                artifacts = store.items, onMakeApp = { makeAppPage = true }, onRows = { appRows = it }, reloadKey = appsReload,
                                onOpen = { app ->
                                    val id = app.artifactId
                                    if (id != null) openId = id else app.link?.let { appPage = it to app.name }
                                },
                            )
                        }
                    }
                    Text("Your artifacts", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
                    store.notice?.let { n ->
                        Row(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(start = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(n, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                            LibraryIconButton(DesignR.drawable.ph_x, "Dismiss", iconSize = 14) { store.notice = null }
                        }
                    }
                    if (store.filtered) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Showing " + filterSummary(store), color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text("Clear", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clip(CircleShape).testTag("artifactsClearFilters").clickable { clearAll() }.padding(8.dp))
                        }
                    }
                }
            }
            when {
                !signedIn -> item(key = "signedout", span = full) {
                    DashedEmpty("Sign in to see your artifacts", "Artifacts are saved to your Allternit account, so they follow you to every device.", actionTitle = "Sign in", onAction = onSignIn)
                }
                store.loading && store.items.isEmpty() -> {
                    val (count, h) = when (layout) { LibraryLayout.Grid -> 6 to 190; LibraryLayout.Deck -> 2 to 260; LibraryLayout.List -> 5 to 90 }
                    items(count, key = { "sk$it" }) { i ->
                        Box(Modifier.fillMaxWidth().height(h.dp).clip(RoundedCornerShape(16.dp)).background(c.fillNeutral).then(if (i == 0) Modifier.semantics { contentDescription = "Loading artifacts" } else Modifier))
                    }
                }
                store.failure != null && store.items.isEmpty() -> item(key = "error", span = full) {
                    val f = store.failure!!
                    if (f is ApiResult.Network) {
                        FriendlyState(FriendlyStyle.Offline, "You’re offline", "Your artifacts will show here when you’re back online.", actionTitle = "Try again", onAction = ::reload) {
                            Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary)
                        }
                    } else if (f is ApiResult.HttpError && f.status == 401) {
                        FriendlyState(FriendlyStyle.Empty, "Sign in to see your artifacts", "Artifacts are saved to your Allternit account, so they follow you to every device.", actionTitle = "Sign in", onAction = onSignIn) {
                            Icon(painterResource(DesignR.drawable.deck_artifact), null, tint = c.textSecondary)
                        }
                    } else {
                        FriendlyState(FriendlyStyle.Error, "Couldn’t load your artifacts", artifactError(f), actionTitle = "Try again", onAction = ::reload, modifier = Modifier.testTag("artifactsError")) {
                            Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary)
                        }
                    }
                }
                chip == ShowChip.Plans -> item(key = "plans", span = full) {
                    PlansList(onOpen = { openId = it }, reloadKey = store.items.size)
                }
                chip == ShowChip.Pages -> item(key = "pages", span = full) {
                    PagesList()
                }
                chip == ShowChip.Apps && shown.isEmpty() && appRows.isNotEmpty() -> Unit
                chip == ShowChip.Apps && store.loaded && shown.isEmpty() -> item(key = "noapps", span = full) {
                    FriendlyState(FriendlyStyle.Empty, "No apps yet", "Make an artifact into an app from its menu, or start one with Make an app.", actionTitle = "Make an app", onAction = { makeAppPage = true }) {
                        Icon(painterResource(DesignR.drawable.deck_page), null, tint = c.textSecondary)
                    }
                }
                store.loaded && shown.isEmpty() -> item(key = "empty", span = full) {
                    when {
                        store.show == ArtifactLibraryStore.Show.Archive && !store.filteredBeyondArchive() ->
                            FriendlyState(FriendlyStyle.Empty, "No archived artifacts", "Archived work stays available here. Restore an artifact to return it to Saved work.", art = com.allternit.core.design.EmptyArtKind.Sheets) {
                                Icon(painterResource(DesignR.drawable.deck_artifact), null, tint = c.textSecondary)
                            }
                        store.filtered ->
                            FriendlyState(FriendlyStyle.Empty, "No matching artifacts", "Try a different filter", actionTitle = "Clear filters", onAction = { clearAll() }) {
                                Icon(painterResource(DesignR.drawable.deck_artifact), null, tint = c.textSecondary)
                            }
                        else -> Column(Modifier.testTag("artifactsEmpty"), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                            Text("Nothing here yet", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.fillMaxWidth(), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                            Text("Pick what you want to make. It opens in the composer.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.fillMaxWidth(), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                            modes.chunked(2).forEach { pair ->
                                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                    pair.forEach { e -> ModeTile(e, busy = launching == StudioKind.forMode(e.id), modifier = Modifier.weight(1f)) { launchMode(e) } }
                                    if (pair.size == 1) Spacer(Modifier.weight(1f))
                                }
                            }
                        }
                    }
                }
                layout == LibraryLayout.Deck -> item(key = "deck", span = full) {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(horizontal = 8.dp)) {
                        items(shown, key = { it.id }) { a ->
                            ArtifactCard(a, LibraryLayout.Deck, Modifier.width(280.dp), isApp = a.id in appIds, onOpen = { openCard(a) }, onMore = { actionsFor = a })
                        }
                    }
                }
                else -> {
                    store.kind?.let { k ->
                        StudioKind.entries.firstOrNull { it.filterKind == k }?.let { tile ->
                            item(key = "newrow", span = full) {
                                LibraryRowButton("New ${tile.label}", DesignR.drawable.ph_plus, "artifactsNewRow") { startSession(tile) }
                            }
                        }
                    }
                    items(shown, key = { it.id }) { a ->
                        ArtifactCard(a, layout, Modifier, isApp = a.id in appIds, onOpen = { openCard(a) }, onMore = { actionsFor = a })
                    }
                    if (store.hasMore) item(key = "more", span = full) {
                        LaunchedEffect(store.items.size) { store.loadMore() }
                        Text("Loading…", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.padding(16.dp))
                    }
                }
            }
        }
    }
    // A1: the title docks 12 dp after the glass menu, which LibraryHeader marks with dockLeadAnchor in this scope.
    // Lead state only (no LocalDockOffset): the header's blank title must not dock a second time.
    CompositionLocalProvider(LocalDockLeadState provides remember { DockLeadState() }) {
    DockingBlockTitle("Artifacts", dockOffset, barCenter = 26.dp, modifier = Modifier.fillMaxSize(), top = 56.dp)
    // The top search drops in under the status bar in place of the bar (the shared top-field pattern).
    if (searching) LibraryTopSearch(
        true, store.query, "Search artifacts", "artifactsSearchField",
        onCancel = { searching = false; searchJob?.cancel(); store.query = ""; searchJob = scope.launch { store.load() } },
        onSubmit = { rememberSearch(it) },
    ) { q ->
        store.query = q
        searchJob?.cancel()
        searchJob = scope.launch { delay(300); store.load() }
    } else LibraryHeader(
        title = "",
        onBack = null,
        leading = leading,
        glass = true,
        trailing = {
            LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search artifacts", "artifactsSearch") { searching = true }
            LibraryFilterMenu(
                open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter artifacts", testTag = "artifactsFilter",
                maxMenuHeight = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp - 96).dp,
                activeIcon = store.kind?.let(ArtifactKinds::icon),
                dot = store.owner != ArtifactLibraryStore.Owner.All || store.pinnedOnly || store.show == ArtifactLibraryStore.Show.Archive,
            ) {
                val who = if (store.pinnedOnly) "pinned" else when (store.owner) { ArtifactLibraryStore.Owner.All -> "all"; ArtifactLibraryStore.Owner.Mine -> "yours"; else -> "shared" }
                fun setWho(pinned: Boolean, o: ArtifactLibraryStore.Owner) {
                    val changed = store.owner != o
                    store.pinnedOnly = pinned; store.owner = o
                    if (changed) reload()
                }
                fun pickKind(k: String?) { if (store.kind != k) { store.kind = k; reload() } }
                fun count(t: String, n: Int?) = n?.let { "$t · $it" } ?: t
                LibraryFilterTitle("Who")
                LibraryFilterRow("All", DesignR.drawable.ph_tray, who == "all", "artifactsWhoAll") { setWho(false, ArtifactLibraryStore.Owner.All) }
                LibraryFilterRow("Pinned", DesignR.drawable.ph_push_pin, who == "pinned", "artifactsWhoPinned") { setWho(true, ArtifactLibraryStore.Owner.All) }
                LibraryFilterRow("Yours", DesignR.drawable.ph_user, who == "yours", "artifactsWhoYours") { setWho(false, ArtifactLibraryStore.Owner.Mine) }
                LibraryFilterRow("Shared with you", DesignR.drawable.ph_users_three, who == "shared", "artifactsWhoShared") { setWho(false, ArtifactLibraryStore.Owner.Shared) }
                LibraryFilterTitle("Type")
                LibraryFilterRow(count("All types", store.counts?.total), DesignR.drawable.ph_squares_four, store.kind == null, "artifactsTypeAll") { pickKind(null) }
                ArtifactKinds.filterKinds.forEach { k ->
                    LibraryFilterRow(count(ArtifactKinds.label(k), store.counts?.byKind?.get(k)), ArtifactKinds.icon(k), store.kind == k, "artifactsType_$k", tinted = false) { pickKind(k) }
                }
                val archived = store.show == ArtifactLibraryStore.Show.Archive
                LibraryFilterRow("Archive", DesignR.drawable.ph_archive, archived, "artifactsShowArchive") {
                    store.show = if (archived) ArtifactLibraryStore.Show.Saved else ArtifactLibraryStore.Show.Archive; reload()
                }
            }
            // SPEC batch 2: Search · Filter · View; View is the one button that cycles List -> Grid -> Deck.
            LibraryLayoutButton(layout) { layout = it; LibraryLayout.save(context, LAYOUT_KEY, it) }
        },
    )
    }
    // G1: no New in the header. The dark pill bottom-right opens the mode list sheet; it hides while scrolling down.
    LibraryNewPill("New artifact", "artifactsNew", hidden = rememberScrollHidden(gridState)) { newOpen = true }
    }
    }

    ArtifactsIntroHost(signedIn)

    if (newOpen) {
        NewArtifactSheet(
            modes = newArtifactModes(store.allows),
            signedIn = signedIn,
            onMode = { launchMode(it) },
            onUploading = { store.notice = it },
            onUploaded = { r -> r.onSuccess { id -> store.notice = null; reload(); openId = id }.onFailure { store.notice = it.message } },
            onDismiss = { newOpen = false },
            scope = scope,
        )
    }

    actionsFor?.let { a ->
        val isApp = a.id in appIds
        val pinned = DeckPins.isPinned(a.id)
        val archive = store.show == ArtifactLibraryStore.Show.Archive
        // Docs, sheets and slides cannot become apps (web canBecomeApp); only the owner shares or makes apps.
        val appRowsShown = a.isMine && (isApp || canBecomeApp(a.kind))
        LibrarySheet(a.title, "artifactActions", onDismiss = { actionsFor = null }) {
            Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                LibraryRowButton("Open", DesignR.drawable.ph_arrow_square_out, "artifactActionOpen") { actionsFor = null; openCard(a) }
                if (a.isMine) LibraryRowButton("Share", DesignR.drawable.ph_upload_simple, "artifactActionShare") {
                    actionsFor = null
                    val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain")
                        .putExtra(android.content.Intent.EXTRA_TEXT, ArtifactWeb.shareLink(a.id))
                    context.startActivity(android.content.Intent.createChooser(send, "Share").addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
                }
                if (appRowsShown) {
                    if (isApp) {
                        LibraryRowButton("Install app", DesignR.drawable.ph_download_simple, "artifactActionInstallApp") { actionsFor = null; installFor = InstallRequest(a, InstallTier.App) }
                        LibraryRowButton("Copy app link", DesignR.drawable.ph_link_simple, "artifactActionCopyAppLink") {
                            actionsFor = null
                            val link = appRows.firstOrNull { it.artifactId == a.id }?.link ?: ArtifactWeb.shareLink(a.id)
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                            cm.setPrimaryClip(android.content.ClipData.newPlainText("App link", link))
                            store.notice = "App link copied."
                        }
                    } else {
                        LibraryRowButton("Make it an app", DesignR.drawable.ph_plus_circle, "artifactActionMakeApp") { actionsFor = null; makeAppFor = a }
                    }
                    LibraryRowButton("Who can reach this", DesignR.drawable.ph_shield_check, "artifactActionWhoCanReach") { actionsFor = null; reachFor = a }
                }
                LibraryRowButton(if (pinned) "Unpin" else "Pin", if (pinned) DesignR.drawable.ph_push_pin_slash else DesignR.drawable.ph_push_pin, "artifactActionPin") {
                    actionsFor = null
                    scope.launch {
                        DeckPins.toggle(context, DeckPin(a.id, a.kind, a.title)).onFailure { store.notice = it.message }
                    }
                }
                LibraryRowButton(if (archive) "Restore to saved work" else "Archive", DesignR.drawable.ph_archive, "artifactActionArchive") {
                    actionsFor = null
                    scope.launch { store.setArchived(a, !archive) }
                }
                if (a.isMine) com.allternit.core.design.HoldButton("Hold to delete", "artifactActionDelete", danger = true) {
                    actionsFor = null
                    scope.launch { store.delete(a) }
                }
            }
        }
    }

    stackFor?.let { a ->
        ArtifactVersionsSheet(a, onPick = { number -> stackFor = null; openVersion = number; openId = a.id }, onDismiss = { stackFor = null })
    }

    makeAppFor?.let { a ->
        MakeAppSheet(a, onDismiss = { makeAppFor = null }, onChanged = { appsReload++ }, onNotice = { store.notice = it })
    }

    reachFor?.let { a -> WhoCanReachSheet(a.id, a.title) { reachFor = null } }

    // An app opens inside Allternit, never in Chrome (Artifacts redesign 6.8).
    appPage?.let { (link, name) ->
        ShelfAppDialog(link, name) { appPage = null }
    }

    installFor?.let { req ->
        LibrarySheet("Install ${req.artifact.title}?", "artifactInstallConsent", onDismiss = { installFor = null }) {
            InstallConsent(
                request = req,
                onTier = { installFor = req.copy(tier = it) },
                onCancel = { installFor = null },
                onInstall = {
                    installFor = null
                    scope.launch {
                        val body = kotlinx.serialization.json.buildJsonObject {
                            put("granted_tier", kotlinx.serialization.json.JsonPrimitive(req.tier.wire)); put("consent", kotlinx.serialization.json.JsonPrimitive(true))
                        }
                        // The slug of an artifact app is the artifact id (same id web `useInstallApp` sends).
                        val res = LibraryNet.send("POST", "apps/artifact/${LibraryNet.escape(req.artifact.id)}/install", body)
                        if (res is ApiResult.Ok) {
                            val o = res.value.obj
                            if (o.bool("needs_consent") == true) {
                                // The tier grew since the last yes: ask again with what is new.
                                val added = o.list("added").mapNotNull { it.str("label") ?: it.str("name") } +
                                    ((o?.get("added") as? kotlinx.serialization.json.JsonArray)?.mapNotNull { (it as? kotlinx.serialization.json.JsonPrimitive)?.takeIf { p -> p.isString }?.content }.orEmpty())
                                installFor = InstallRequest(req.artifact, InstallTier.from(o.str("requested_tier") ?: req.tier.wire), added, true)
                            } else { appsReload++; store.notice = "${req.artifact.title} installed." }
                        } else store.notice = res.friendly("install this app")
                    }
                },
            )
        }
    }
}

private const val LAYOUT_KEY = "allternit-overview-layout:phone:artifacts"

private fun ArtifactLibraryStore.filteredBeyondArchive() = kind != null || pinnedOnly || owner != ArtifactLibraryStore.Owner.All || query.isNotBlank()

private fun filterSummary(s: ArtifactLibraryStore): String = listOfNotNull(
    if (s.show == ArtifactLibraryStore.Show.Archive) "Archive" else null,
    s.kind?.let(ArtifactKinds::label),
    if (s.pinnedOnly) "Pinned" else null,
    if (s.owner != ArtifactLibraryStore.Owner.All) s.owner.label else null,
    s.query.takeIf { it.isNotBlank() }?.let { "“$it”" },
).joinToString(" · ")

/** A mode tile for the empty library (R2-C-empty): the deck art on the neutral fill, the label under it, Beta in the corner. */
@Composable
private fun ModeTile(e: com.allternit.core.api.gen.AgentModeEntry, busy: Boolean, modifier: Modifier = Modifier, onTap: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val s by animateFloatAsState(if (pressed) 0.94f else 1f, spring(dampingRatio = 0.49f, stiffness = 600f), label = "tilePress")
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier.graphicsLayer { scaleX = s; scaleY = s }.clip(shape)
            .testTag("artifactsTile${e.id}")
            .clickable(interactionSource = source, indication = null, role = Role.Button, onClickLabel = "New ${e.label}") {
                PolishHaptic.perform(view, PolishHaptic.Kind.Light); onTap()
            }
            .semantics { contentDescription = "New ${e.label}" },
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier.fillMaxWidth().height(95.dp).clip(shape).background(PolishGlass.track()).border(BorderStroke(1.dp, PolishGlass.border()), shape),
            contentAlignment = Alignment.Center,
        ) {
            androidx.compose.foundation.Image(painterResource(modeDeckArt(e.id)), null, Modifier.fillMaxSize().padding(3.dp))
            if (e.beta) Text("Beta", color = c.textSecondary, fontSize = 10.sp, modifier = Modifier.align(Alignment.TopEnd).padding(6.dp))
            if (busy) Text("Starting…", color = c.textSecondary, fontSize = 11.sp, modifier = Modifier.align(Alignment.BottomCenter).padding(6.dp))
        }
        Text(e.label, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

/** Widens a child by [by] on each side so a component with its own gutter lines up with the grid's. */
private fun Modifier.bleed(by: Dp): Modifier = layout { measurable, constraints ->
    val px = by.roundToPx() * 2
    val w = constraints.maxWidth + px
    val p = measurable.measure(constraints.copy(minWidth = w, maxWidth = w))
    layout(constraints.maxWidth, p.height) { p.place(-px / 2, 0) }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ArtifactCard(a: ArtifactSummary, layout: LibraryLayout, modifier: Modifier, isApp: Boolean = false, onOpen: () -> Unit, onMore: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val thumbH = when (layout) { LibraryLayout.List -> 58; LibraryLayout.Grid -> 110; LibraryLayout.Deck -> 180 }
    val shape = RoundedCornerShape(16.dp)
    val stack = !isApp && a.isStack
    val subtitle = "${ArtifactKinds.noun(a.kind)} · ${if (stack) "${a.versionCount} · " else ""}Edited ${relativeTime(parseTime(a.updatedAt)).lowercase().ifEmpty { "recently" }}"
    val body: @Composable (Modifier) -> Unit = { m ->
        ArtifactCardPreview(a, m.clip(RoundedCornerShape(10.dp)).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(10.dp)))
    }
    val click = Modifier.combinedClickable(
        role = Role.Button,
        onLongClick = { Haptics.perform(view, Haptics.Kind.Tap); onMore() },
        onClick = { Haptics.perform(view, Haptics.Kind.Tap); onOpen() },
    )
    if (layout == LibraryLayout.List) {
        Row(
            modifier.fillMaxWidth().heightIn(min = 76.dp).clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape)
                .testTag("artifactCard${a.id}").then(click).padding(9.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (stack) ArtifactStackSheets(a, 84.dp, (thumbH - 8).dp, Modifier.width(96.dp).height(thumbH.dp), radius = 8.dp, angle = 5f, spread = 0f)
            else body(Modifier.width(96.dp).height(thumbH.dp))
            Column(Modifier.weight(1f)) {
                Text(a.title, color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(subtitle, color = c.textTertiary, fontSize = 12.sp, maxLines = 1)
            }
            LibraryIconButton(DesignR.drawable.ph_dots_three_vertical, "More for ${a.title}", "artifactMore${a.id}", iconSize = 18, onClick = onMore)
        }
    } else if (stack) {
        // The pile of sheets, with the name and the count under it.
        Box(modifier.fillMaxWidth().clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape).testTag("artifactCard${a.id}").then(click)) {
            Column(Modifier.fillMaxWidth().padding(10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                ArtifactStackSheets(a, (thumbH * 0.68f).dp, (thumbH * 0.88f).dp, Modifier.fillMaxWidth().height(thumbH.dp))
                Text(a.title, color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 8.dp))
                Text(a.versionCount, color = c.textTertiary, fontSize = 12.sp)
            }
            if (!a.isMine) Box(Modifier.padding(8.dp).size(22.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                Text((a.owner.name ?: "?").take(1).uppercase(), color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            }
            Box(Modifier.align(Alignment.TopEnd)) {
                LibraryIconButton(DesignR.drawable.ph_dots_three_vertical, "More for ${a.title}", "artifactMore${a.id}", iconSize = 18, onClick = onMore)
            }
        }
    } else {
        Column(
            modifier.fillMaxWidth().clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape)
                .testTag("artifactCard${a.id}").then(click).padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box {
                body(Modifier.fillMaxWidth().height(thumbH.dp))
                Text(
                    if (isApp) "App" else ArtifactKinds.noun(a.kind), color = c.textPrimary, fontSize = 10.5.sp, fontWeight = FontWeight.Medium,
                    modifier = Modifier.padding(6.dp).clip(CircleShape).background(c.bgPanel).padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
            Row(verticalAlignment = Alignment.Top) {
                Column(Modifier.weight(1f)) {
                    Text(a.title, color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(subtitle, color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                if (!a.isMine) {
                    Box(Modifier.size(22.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                        Text((a.owner.name ?: "?").take(1).uppercase(), color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                Spacer(Modifier.weight(1f))
                LibraryIconButton(DesignR.drawable.ph_dots_three_vertical, "More for ${a.title}", "artifactMore${a.id}", iconSize = 18, onClick = onMore)
            }
        }
    }
}

/** Empty state in the soft neutral box (no dashes), with an optional action pill. */
@Composable
private fun DashedEmpty(title: String, message: String, modifier: Modifier = Modifier, actionTitle: String? = null, onAction: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    Column(
        modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(PolishGlass.track()).padding(horizontal = 18.dp, vertical = 22.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
        Text(message, color = c.textSecondary, fontSize = 12.sp, lineHeight = 17.sp, textAlign = TextAlign.Center)
        if (actionTitle != null && onAction != null) {
            Text(actionTitle, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                modifier = Modifier.padding(top = 4.dp).clip(CircleShape).background(Color.White).clickable(role = Role.Button, onClick = onAction).padding(horizontal = 14.dp, vertical = 8.dp))
        }
    }
}

@Composable
internal fun ShelfAppDialog(link: String, name: String, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    androidx.compose.ui.window.Dialog(onDismissRequest = { onClose() }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Column(Modifier.fillMaxSize().background(c.bgPrimary).testTag("artifactAppPage")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(name, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                Text("Done", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium,
                    modifier = Modifier.heightIn(min = 48.dp).clickable { onClose() }.padding(8.dp).testTag("artifactAppPageDone"))
            }
            val pageUrl = if (link.startsWith("/")) ArtifactWeb.ORIGIN + link else link
            ArtifactPageWebView(PageSource.Url(pageUrl), Modifier.fillMaxSize(), appHost = android.net.Uri.parse(pageUrl).host)
        }
    }
}

@Composable
private fun AppWorkspaceHost(id: String, enabled: Boolean, pane: (@Composable (String) -> Unit)?, chat: (@Composable (Boolean) -> Unit)?, app: @Composable () -> Unit) {
    var available by remember { mutableStateOf(emptyList<String>()) }
    var selected by remember { mutableStateOf("app") }
    var failed by remember { mutableStateOf(false) }
    var attempt by remember { mutableStateOf(0) }
    LaunchedEffect(enabled, attempt) {
        failed = false
        available = emptyList()
        selected = "app"
        if (!enabled || pane == null || chat == null) return@LaunchedEffect
        when (val result = ArtifactsV2Client.workspace(id)) {
            is ApiResult.Ok -> {
                val snapshot = result.value.obj
                val defaults = snapshot?.get("defaults").obj?.get("settings").obj
                val start = snapshot?.get("preferences").obj?.get("settings").obj.str("start")
                available = listOf("chat", "browser", "computer").filter { defaults.bool(it) == true }
                selected = start?.takeIf { it in available } ?: "app"
                failed = snapshot == null
            }
            else -> failed = true
        }
    }
    Column(Modifier.fillMaxSize()) {
        if (failed) TextButton(onClick = { attempt++ }, modifier = Modifier.statusBarsPadding()) { Text("Retry workspace settings") }
        if (available.isNotEmpty()) Row(Modifier.fillMaxWidth().statusBarsPadding()) {
            for (name in listOf("app") + available) {
                TextButton(onClick = { selected = name }, enabled = selected != name, modifier = Modifier.weight(1f),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(0.dp)) {
                    Text(name.replaceFirstChar { it.uppercase() })
                }
            }
        }
        Box(Modifier.weight(1f)) {
            Box(if (selected == "app") Modifier.fillMaxSize() else Modifier.size(0.dp)) { app() }
            if (selected != "app" && enabled && pane != null) {
                androidx.activity.compose.BackHandler { selected = "app" }
            }
            if (enabled && "chat" in available && chat != null) chat(selected == "chat")
            if (enabled && selected in available && selected != "chat" && pane != null) {
                androidx.compose.runtime.key(selected) { pane(selected) }
            }
        }
    }
}
