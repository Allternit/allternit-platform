package com.allternit.feature.projects

import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.InlineEmpty
import com.allternit.core.design.AllternitSerif
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.ArtifactLiveWebView
import com.allternit.feature.artifacts.ArtifactWeb
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibraryRowButton
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.LibrarySpinner
import com.allternit.feature.artifacts.LiveRoute
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/** A file attached to a chat project (`GET cowork/projects/:id/files`). */
data class ProjectFile(val id: String, val name: String)

/** Creates a session tied to a project and returns its id (iOS: the composer's first send does this). */
internal suspend fun createProjectSession(name: String, surface: String, metadata: Map<String, String>): Result<String> {
    val r = ProjectRuntime.send("POST", "agent-sessions", buildJsonObject {
        put("name", name); put("origin_surface", surface); put("session_mode", "regular")
        putJsonObject("metadata") { metadata.forEach { (k, v) -> put(k, v) } }
    })
    val o = (r as? ApiResult.Ok)?.value.obj
    val id = o.str("id") ?: (o?.get("session")).obj.str("id")
    return if (id != null) Result.success(id) else Result.failure(IllegalStateException("Couldn't open chat: ${r.friendly("start a chat")}"))
}

/** "‹ Projects / <title>" (iOS breadcrumb, 44dp). */
@Composable
internal fun Breadcrumb(title: String, onBack: () -> Unit) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.clip(RoundedCornerShape(10.dp)).testTag("projectBack").clickable(role = Role.Button, onClick = onBack)
                .semantics { contentDescription = "Back to Projects" }.padding(horizontal = 6.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            Text("Projects", color = c.textSecondary, fontSize = 15.sp)
        }
        Text(" / ", color = c.textTertiary, fontSize = 15.sp)
        Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
    }
}

private enum class DetailTab(val label: String) { Overview("Overview"), Delegate("Delegate"), Board("Board"), Details("Details") }

/** Views that "+ Add view" can add (iOS ProjectPaneScreen.addable; Android has no Flow pane). */
private val AddableViews = listOf(DetailTab.Delegate, DetailTab.Board)

private fun viewsKey(projectId: String) = "project.views.$projectId"

/** The added views saved for a project; Delegate and Board are hidden until "+ Add view" saves them. */
private fun loadAddedViews(context: android.content.Context, projectId: String): List<DetailTab> {
    val raw = try { context.getSharedPreferences("allternit_projects", android.content.Context.MODE_PRIVATE).getString(viewsKey(projectId), null) } catch (_: Exception) { null }
        ?: return emptyList()
    return raw.split(",").mapNotNull { n -> AddableViews.firstOrNull { it.name == n } }.distinct()
}

private fun saveAddedViews(context: android.content.Context, projectId: String, views: List<DetailTab>) {
    try { context.getSharedPreferences("allternit_projects", android.content.Context.MODE_PRIVATE).edit().putString(viewsKey(projectId), views.joinToString(",") { it.name }).apply() } catch (_: Exception) { }
}

/**
 * The 14-day activity line (iOS ProjectActivitySparkline, web ActivitySparkline): fetched here,
 * hidden on error, with fewer than two days, or when every day is zero.
 */
@Composable
fun ProjectActivitySparkline(projectId: String, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    var counts by remember(projectId) { mutableStateOf<List<Int>>(emptyList()) }
    LaunchedEffect(projectId) {
        counts = try { ProjectGapsClient.activity(projectId).days.map { it.count } }
        catch (e: kotlinx.coroutines.CancellationException) { throw e }
        catch (_: Exception) { emptyList() }
    }
    if (counts.size < 2 || counts.none { it > 0 }) return
    val total = counts.sum()
    val ink = c.textTertiary
    androidx.compose.foundation.Canvas(
        modifier.size(width = 72.dp, height = 20.dp).semantics { contentDescription = "$total updates in the last 14 days" }.testTag("projectActivitySparkline"),
    ) {
        val peak = maxOf(counts.max(), 1).toFloat()
        val path = androidx.compose.ui.graphics.Path()
        counts.forEachIndexed { i, n ->
            val x = size.width * i / maxOf(counts.size - 1, 1)
            val y = size.height * (1f - n / peak)
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        drawPath(path, ink, style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx(), cap = androidx.compose.ui.graphics.StrokeCap.Round, join = androidx.compose.ui.graphics.StrokeJoin.Round))
    }
}

/**
 * The chat project detail (iOS ProjectDetailView): the StageBackdrop behind everything, the
 * breadcrumb, the hero (cover, serif title that opens the details sheet, description, pin and
 * Customize) and the tabs. Overview: the pad, the coordinator conversation, the threads (with New
 * chat) and the project's server threads, over the coordinator composer. Delegate and Board open
 * full-screen panes, as on iOS. Details: status, Memory, Add files / Add instructions,
 * Instructions, Files and Folder. The coordinator, threads and status refresh every 5 s.
 */
@Composable
fun ProjectDetailScreen(
    initial: LibraryProject,
    store: ProjectsLibraryStore,
    look: Appearance?,
    nav: ProjectsNav,
    onLookSaved: (Appearance?) -> Unit,
    onClose: () -> Unit,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val project = store.projects.firstOrNull { it.id == initial.id } ?: initial
    val padScope = remember(project.id) { ProjectPadStore.scope(project.mode, project.nativeId) }
    val pad = remember(project.id, com.allternit.feature.artifacts.WorkspaceRuntime.accountKey, com.allternit.feature.artifacts.WorkspaceRuntime.selection) { ProjectPadStore(context, padScope, project.mode) }
    var tab by remember { mutableStateOf(DetailTab.Overview) }
    var threadsTab by remember(project.id) { mutableStateOf(false) }
    var pane by remember { mutableStateOf<DetailTab?>(null) }
    var added by remember(project.id) { mutableStateOf(loadAddedViews(context, project.id)) }
    var viewMenu by remember { mutableStateOf(false) }
    val openCustomize = rememberProjectCustomize(project, look, pad, onLookSaved)
    var detailsOpen by remember { mutableStateOf(false) }
    var padEditOpen by remember { mutableStateOf(false) }
    var memoryOpen by remember { mutableStateOf(false) }
    var statusOpen by remember { mutableStateOf(false) }
    var folderOpen by remember { mutableStateOf(false) }
    var addFilesOpen by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var files by remember { mutableStateOf<List<ProjectFile>?>(null) }
    var filesFailed by remember { mutableStateOf(false) }
    var filesReload by remember { mutableIntStateOf(0) }
    var instructions by remember(project.instructions) { mutableStateOf(project.instructions ?: "") }
    var editingInstructions by remember { mutableStateOf(false) }
    var savingInstructions by remember { mutableStateOf(false) }
    var starting by remember { mutableStateOf(false) }
    var coordinatorId by remember { mutableStateOf<String?>(null) }
    var messages by remember { mutableStateOf<List<ProjectMessage>>(emptyList()) }
    var serverThreads by remember { mutableStateOf<List<ProjectThread>>(emptyList()) }
    var status by remember { mutableStateOf<ProjectStatus?>(null) }
    var sending by remember { mutableStateOf(false) }
    var pending by remember(project.id) { mutableStateOf<List<ProjectMessage>>(emptyList()) }
    var reloadTick by remember { mutableIntStateOf(0) }
    val alWorking = messages.any { it.kind == "working" || it.gap?.working != null }
    var folder by remember(project.id) { mutableStateOf(ProjectDeviceFolder.get(context, project.nativeId)) }
    var folderRemoving by remember(project.id) { mutableStateOf(false) }
    BackHandler(enabled = pane == null, onBack = onClose)

    LaunchedEffect(pad) { pad.load() }
    LaunchedEffect(project.id, reloadTick) {
        if (coordinatorId == null) coordinatorId = CoordinatorClient.existing(project)
        while (true) {
            coordinatorId?.let { id ->
                CoordinatorClient.messages(id)?.let { messages = it; pending = emptyList() }
                serverThreads = CoordinatorClient.threads(id)
            }
            CoordinatorClient.status(coordinatorId ?: project.nativeId)?.let { status = it }
            // iOS: 2 s while Al has a working message, else 5 s.
            kotlinx.coroutines.delay(if (alWorking) 2_000 else 5_000)
        }
    }
    LaunchedEffect(project.id, filesReload) {
        when (val r = ProjectRuntime.get("cowork/projects/${LibraryNet.escape(project.canonicalProjectId)}/files")) {
            is ApiResult.Ok -> { files = r.value.listUnder("files").mapNotNull { o -> o.str("id")?.let { ProjectFile(it, o.str("name") ?: "File") } }; filesFailed = false }
            else -> filesFailed = true
        }
    }
    val threads = store.sessions.filter { it.projectId == project.canonicalProjectId }.sortedByDescending { it.updatedAt }
    val color = hexColor(look?.color)
    val board = ProjectBoardData(
        status = status,
        work = threads.map { BoardWork(it.id, it.name.ifEmpty { "Untitled" }, "queued", it.updatedAt) } +
            serverThreads.map { BoardWork(it.id, it.title, if (it.needsApproval) "needsYou" else ProjectBoardData.column(it.group), it.at) },
        made = files.orEmpty().map { it.name },
    )
    val padData = PadBoardData(threads, files.orEmpty().map { it.name }, board.needsYou, board, onOpenStatus = { statusOpen = true })
    val sessionIds = (threads.map { it.id } + serverThreads.mapNotNull { it.sessionId }).toSet()

    val pickPhotos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(5)) { uris ->
        uris.forEachIndexed { i, u -> scope.launch { attachProjectFile(context, project.canonicalProjectId, u, "photo-${i + 1}.jpg")?.let { error = it }; filesReload += 1 } }
    }
    val pickFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        uris.forEach { u -> scope.launch { attachProjectFile(context, project.canonicalProjectId, u, "file")?.let { error = it }; filesReload += 1 } }
    }

    fun newChat() {
        if (starting) return
        starting = true
        scope.launch {
            createProjectSession("New chat", "chat", emptyMap())
                .onSuccess { id ->
                    ProjectMembershipClient.attach(project.canonicalProjectId, ProjectSession(id, "New chat", 0, null, null))
                        .onSuccess { nav.openSession(id, "chat") }
                        .onFailure { error = "Session created but not attached. ${it.message}" }
                }
                .onFailure { error = it.message }
            starting = false
        }
    }
    fun openPane(t: DetailTab) {
        scope.launch {
            if (coordinatorId == null) coordinatorId = CoordinatorClient.ensure(project, folder)
            pane = t
        }
    }

    when (pane) {
        DetailTab.Delegate -> {
            val id = coordinatorId
            if (id != null) { DelegatePane(id, onClose = { pane = null }, onOpenThread = { tid -> nav.openSession(tid, threads.firstOrNull { s -> s.id == tid }?.originSurface ?: "chat") }); return }
            pane = null
        }
        DetailTab.Board -> {
            BackHandler { pane = null }
            Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().navigationBarsPadding().testTag("projectBoard")) {
                com.allternit.feature.artifacts.LibraryHeader("Board", subtitle = project.title, onBack = { pane = null })
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp)) {
                    ProjectPadCard(project.title, project.mode, pad, color, padData, onEdit = { padEditOpen = true }, onOpenThread = { nav.openSession(it, threads.firstOrNull { s -> s.id == it }?.originSurface ?: "chat") })
                }
            }
            if (padEditOpen) PadEditSheet(pad, onDismiss = { padEditOpen = false })
            return
        }
        else -> Unit
    }

    // One band in the folder's look colour (web project banner): breadcrumb, cover, title, pin, Customize and the
    // tabs, with text in the scheme that reads on it, and a solid band with a crisp 1dp bottom edge (no fade into the page).
    val band = color
    val bandScheme = if (band.luminance() > 0.45f) com.allternit.core.design.AllternitColors.Light else com.allternit.core.design.AllternitColors.Dark
    Box(Modifier.fillMaxSize().background(com.allternit.core.design.LocalLookChrome.current.pageFill(c.bgPrimary))) {
        nav.backdrop(padScope)
        Box(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).background(band))
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding().testTag("projectDetail")) {
            androidx.compose.runtime.CompositionLocalProvider(com.allternit.core.design.LocalAllternitColors provides bandScheme) {
                Box(Modifier.fillMaxWidth().background(band)) { Breadcrumb(project.title, onClose) }
            }
            Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                androidx.compose.runtime.CompositionLocalProvider(com.allternit.core.design.LocalAllternitColors provides bandScheme) {
                    Column(
                        Modifier.bleed(16.dp).testTag("projectBand")
                            .background(band)
                            .drawBehind { drawRect(Color.Black.copy(alpha = 0.10f), topLeft = Offset(0f, size.height - 1.dp.toPx()), size = Size(size.width, 1.dp.toPx())) }
                            .padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 4.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        val c = AllternitTheme.colors
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            FolderCover(look, project.title, project.mode, width = 46.dp, flat = true)
                            Column(Modifier.weight(1f)) {
                                Text(
                                    project.title, color = c.textPrimary, fontSize = 28.sp, fontFamily = AllternitSerif, maxLines = 2, overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.testTag("projectTitle").clickable(onClickLabel = "Rename project") { detailsOpen = true },
                                )
                                project.description?.takeIf { it.isNotBlank() }?.let { Text(it, color = c.textSecondary, fontSize = 14.sp) }
                            }
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            LibraryIconButton(DesignR.drawable.ph_seal_check, if (project.isFavorite) "Unpin project" else "Pin project", "projectPin", tint = if (project.isFavorite) androidx.compose.ui.graphics.Color(0xFFEAB308) else null) {
                                scope.launch { store.setFavorite(project, !project.isFavorite) }
                            }
                            Text(
                                "Customize", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium,
                                modifier = Modifier.clip(CircleShape).background(c.fillNeutral).testTag("projectCustomize").clickable(role = Role.Button, onClick = openCustomize).padding(horizontal = 14.dp, vertical = 12.dp),
                            )
                            ProjectMenu(project, store, onDetails = { detailsOpen = true }, onDelete = { confirmDelete = true })
                        }
                        // Overview and Details always; Delegate and Board are views added with "+ Add view" (saved per project).
                        PillRow(listOf(DetailTab.Overview, DetailTab.Details) + added, tab, { it.label }, { "projectTab${it.name}" }) { t ->
                            if (t == DetailTab.Delegate || t == DetailTab.Board) openPane(t) else tab = t
                        }
                        Box {
                            Text(
                                "+ Add view", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                                modifier = Modifier.testTag("projectAddView").clickable(role = Role.Button) { viewMenu = true }.padding(vertical = 12.dp),
                            )
                            androidx.compose.material3.DropdownMenu(expanded = viewMenu, onDismissRequest = { viewMenu = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
                                AddableViews.filter { it !in added }.forEach { v ->
                                    androidx.compose.material3.DropdownMenuItem(text = { Text("Add ${v.label}", color = c.textPrimary) }, onClick = {
                                        added = added + v; saveAddedViews(context, project.id, added); viewMenu = false; openPane(v)
                                    })
                                }
                                added.forEach { v ->
                                    androidx.compose.material3.DropdownMenuItem(text = { Text("Remove ${v.label}", color = AllternitStatic.StatusError) }, onClick = {
                                        added = added - v; saveAddedViews(context, project.id, added); viewMenu = false
                                        if (tab == v) tab = DetailTab.Overview
                                    })
                                }
                            }
                        }
                    }
                }
                error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.clickable { error = null }) }
                if (tab == DetailTab.Overview) {
                    PillRow(listOf("al", "pad", "threads"), if (threadsTab) "threads" else if (pad.pad.view == "al") "al" else "pad",
                        { if (it == "threads") "Threads · ${serverThreads.count { t -> t.waitingOnYou }}" else if (it == "al") "Al" else "Pad" }, { "projectH2$it" }) { selected ->
                        threadsTab = selected == "threads"
                        if (!threadsTab) pad.save(pad.pad.copy(view = if (selected == "pad" && pad.pad.view == "list") "list" else selected), scope)
                    }
                    if (!threadsTab && pad.pad.view != "al") ProjectPadCard(project.title, project.mode, pad, color, padData, onEdit = { padEditOpen = true }, onOpenThread = { nav.openSession(it, threads.firstOrNull { s -> s.id == it }?.originSurface ?: "chat") })
                    if (!threadsTab && pad.pad.view == "al") {
                    LibraryRowButton("Status · ${status?.stateLabel ?: "Open project status"}", DesignR.drawable.ph_list_checks, "projectAlStatus") { statusOpen = true }
                    if (threads.isEmpty() && messages.isEmpty()) {
                        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text("Keep goals, decisions, and updates here with your project coordinator. Open a thread alongside this conversation for a specific task.", color = c.textSecondary, fontSize = 14.sp)
                            LibraryRowButton(if (starting) "Starting…" else "Start a thread", DesignR.drawable.ph_plus, "projectStartThread", enabled = !starting, onClick = ::newChat)
                        }
                    }
                    if (project.mode == ProjectMode.Bot && nav.openBotProject != null) {
                        LibraryRowButton("Open team and bot threads", DesignR.drawable.ph_plus, "projectOpenTeam") { nav.openBotProject.invoke(project.nativeId) }
                    }
                    if (messages.isNotEmpty() || pending.isNotEmpty()) ProjectConversation(
                        messages + pending, serverThreads,
                        projectId = coordinatorId ?: project.canonicalProjectId,
                        onStarter = { id ->
                            when (id) {
                                "start_thread" -> newChat()
                                "add_repo" -> folderOpen = true
                                "weekly_update" -> nav.openRoutines?.invoke() ?: run { detailsOpen = true }
                                else -> detailsOpen = true
                            }
                        },
                        onChanged = { reloadTick += 1 },
                        onConnectGithub = { nav.openConnections?.invoke() ?: run { detailsOpen = true } },
                        onOpenRoutines = { nav.openRoutines?.invoke() ?: run { detailsOpen = true } },
                    ) { t -> t.sessionId?.let { nav.openSession(it, "chat") } }
                    }
                    if (threadsTab) {
                    ProjectThreadsControls(project.canonicalProjectId, threads, serverThreads, files.orEmpty(), nav)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Threads (${threads.size + serverThreads.size})", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                        ProjectActivitySparkline(project.canonicalProjectId, Modifier.padding(end = 10.dp))
                        Text(
                            "New chat", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clip(CircleShape).background(c.fillNeutral).testTag("projectNewChat").clickable(enabled = !starting, onClick = ::newChat).padding(horizontal = 12.dp, vertical = 9.dp),
                        )
                    }
                    if (threads.isEmpty() && serverThreads.isEmpty()) {
                        FriendlyState(FriendlyStyle.Empty, "No threads yet", "Start one with New chat.", art = EmptyArtKind.Envelope, panel = true, icon = {})
                    }
                    ProjectMembershipPanel(project.canonicalProjectId, nav)
                    }
                } else {
                    // Details.
                    val st = status
                    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).testTag("projectStatusCard").clickable { statusOpen = true }.padding(14.dp)) {
                        Text("Status · ${st?.stateLabel ?: "On track"}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Text(st?.nextAction ?: st?.sections?.get("status") ?: "Goals, decisions and blockers live on the status page.", color = c.textSecondary, fontSize = 13.sp)
                    }
                    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Memory", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                            TextButton(onClick = { memoryOpen = true }, modifier = Modifier.testTag("projectViewMemory")) { Text("View memory") }
                        }
                        Text("Project memory will show here after a few chats.", color = c.textSecondary, fontSize = 13.sp)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Tile76("Add files", DesignR.drawable.ph_upload_simple, "projectAddFiles", Modifier.weight(1f)) { addFilesOpen = true }
                        Tile76("Add instructions", DesignR.drawable.ph_sliders_horizontal, "projectAddInstructions", Modifier.weight(1f)) { editingInstructions = true }
                    }
                    Text("Instructions", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    if (editingInstructions || instructions != (project.instructions ?: "")) {
                        LibraryField("", instructions, "Tell every chat in this project how to work", "projectInstructions", singleLine = false, minHeight = 120) { instructions = it }
                        Row {
                            TextButton(onClick = { instructions = project.instructions ?: ""; editingInstructions = false }) { Text("Cancel") }
                            TextButton(enabled = !savingInstructions, modifier = Modifier.testTag("projectInstructionsSave"), onClick = {
                                savingInstructions = true
                                scope.launch { store.saveInstructions(project, instructions).onSuccess { editingInstructions = false }.onFailure { error = it.message }; savingInstructions = false }
                            }) { Text(if (savingInstructions) "Saving…" else "Save", fontWeight = FontWeight.SemiBold) }
                        }
                    } else {
                        Text(project.instructions?.takeIf { it.isNotBlank() } ?: "No instructions yet.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.clickable { editingInstructions = true })
                    }
                    com.allternit.feature.artifacts.DriveMountEntry("project", project.canonicalProjectId)
                    Text("Files", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    when {
                        filesFailed -> Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Couldn't load files", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                            TextButton(onClick = { filesReload += 1 }) { Text("Retry") }
                        }
                        files == null -> LibrarySpinner("Loading files")
                        files!!.isEmpty() -> Column {
                            FriendlyState(FriendlyStyle.Empty, "No files yet", "Add files to give every chat in this project the same context.", art = EmptyArtKind.Sheets, panel = true, icon = {})
                        }
                        else -> files!!.forEach { f ->
                            Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text(f.name, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                                com.allternit.core.design.HoldButton("Hold to remove ${f.name}", "projectFileDelete${f.id}", Modifier.weight(1f), danger = true) {
                                    scope.launch {
                                        val r = ProjectRuntime.send("DELETE", "cowork/projects/${LibraryNet.escape(project.canonicalProjectId)}/files/${LibraryNet.escape(f.id)}")
                                        if (r is ApiResult.Ok) filesReload += 1 else error = "Couldn't remove ${f.name}: ${r.friendly("remove it")}"
                                    }
                                }
                            }
                        }
                    }
                    // iOS ProjectFolderCard.
                    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row { Text("Folder", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f)); Text("Only you", color = c.textTertiary, fontSize = 12.sp) }
                        Text(folder ?: "Add a folder on your computer for Allternit to work in.", color = if (folder != null) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontFamily = if (folder != null) FontFamily.Monospace else FontFamily.Default)
                        Row {
                            TextButton(onClick = { folderOpen = true }, modifier = Modifier.testTag("projectChooseFolder")) { Text("Choose folder") }
                            if (folder != null) com.allternit.core.design.HoldDeleteButton(enabled = !folderRemoving, localCancellationKey = "${pad.localDeleteScope}:folder:$folder", localTitle = "Remove folder", onClick = {
                                folderRemoving = true
                                scope.launch {
                                    try {
                                        if (coordinatorId != null && !CoordinatorClient.setDirectory(project, null)) error = "Couldn't save the folder: try again."
                                        else { folder = null; ProjectDeviceFolder.set(context, project.nativeId, null) }
                                    } finally { folderRemoving = false }
                                }
                            }) { Text("Remove folder", color = AllternitStatic.StatusError) }
                        }
                    }
                }
                Box(Modifier.heightIn(min = 12.dp))
            }
            if (tab == DetailTab.Overview && !threadsTab && pad.pad.view == "al") {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    // Stays enabled while Al works: only the send call itself holds it (a send without files is batched).
                    CoordinatorComposer(sending, nav.runtimes(), nav.onSendToRuntime?.let { cb -> { rid, t -> cb(project.canonicalProjectId, rid, t) } }) { text, files ->
                        sending = true
                        pending = pending + ProjectMessage("pending-${System.nanoTime()}", "user", text, null, 0, emptyList(), System.currentTimeMillis())
                        val id = coordinatorId ?: CoordinatorClient.ensure(project, folder).also { coordinatorId = it }
                        val ok = id != null && CoordinatorClient.send(context, id, text, files)
                        if (!ok) { pending = emptyList(); error = "Your coordinator didn't get that. Nothing was cleared: try sending it again." }
                        else CoordinatorClient.messages(id!!)?.let { messages = it; pending = emptyList() }
                        sending = false
                        ok
                    }
                }
            }
        }
    }


    if (detailsOpen) ProjectDetailsSheet(project, look, store, onDismiss = { detailsOpen = false })
    if (padEditOpen) PadEditSheet(pad, onDismiss = { padEditOpen = false })
    if (memoryOpen) ProjectMemorySheet(sessionIds, onDismiss = { memoryOpen = false })
    if (statusOpen) ProjectStatusSheet(status, onDismiss = { statusOpen = false })
    if (folderOpen) ProjectFolderPickerSheet(project.title, nav.runtimeGet, onPick = { picked ->
        folderOpen = false
        folder = picked.path
        ProjectDeviceFolder.set(context, project.nativeId, picked.path)
        scope.launch { if (coordinatorId != null && !CoordinatorClient.setDirectory(project, picked.path)) error = "Couldn't save the folder: try again." }
    }, onDismiss = { folderOpen = false })
    if (addFilesOpen) {
        LibrarySheet("Add files", "projectAddFilesSheet", onDismiss = { addFilesOpen = false }, leading = LibrarySheetAction("Cancel") { addFilesOpen = false }) {
            Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                LibraryRowButton("Photos", DesignR.drawable.ph_upload_simple, "projectAddPhotos") {
                    addFilesOpen = false
                    pickPhotos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }
                LibraryRowButton("Files", DesignR.drawable.ph_upload_simple, "projectAddFilesFiles") { addFilesOpen = false; pickFiles.launch(arrayOf("*/*")) }
            }
        }
    }
    if (confirmDelete) AlertDialog(
        onDismissRequest = { confirmDelete = false },
        title = { Text("Delete this project?") },
        text = { Text("Supported runtimes keep this project in Recently deleted for 30 days. Undo appears only when the runtime returns a receipt.") },
        confirmButton = {
            com.allternit.core.design.HoldDeleteButton(onClick = {
                confirmDelete = false
                scope.launch { store.delete(project).onSuccess { onClose() }.onFailure { error = "Couldn't delete the project: ${it.message}" } }
            }, modifier = Modifier.testTag("projectDeleteConfirm")) { Text("Delete", color = AllternitStatic.StatusError) }
        },
        dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
    )
}

/** What is done to the project itself: its settings, archive and delete. How it looks is in Customize. */
@Composable
private fun ProjectMenu(project: LibraryProject, store: ProjectsLibraryStore, onDetails: () -> Unit, onDelete: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    Box {
        LibraryIconButton(DesignR.drawable.ph_dots_three, "Project menu", "projectMenu") { open = true }
        androidx.compose.material3.DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
            androidx.compose.material3.DropdownMenuItem(text = { Text("Project settings", color = c.textPrimary) }, onClick = { open = false; onDetails() }, modifier = Modifier.testTag("projectMenuDetails"))
            androidx.compose.material3.DropdownMenuItem(
                text = { Text(if (project.isArchived) "Unarchive" else "Archive", color = c.textPrimary) },
                onClick = { open = false; scope.launch { store.setArchived(project, !project.isArchived) } }, modifier = Modifier.testTag("projectMenuArchive"),
            )
            androidx.compose.material3.DropdownMenuItem(text = { Text("Delete project", color = AllternitStatic.StatusError) }, onClick = { open = false; onDelete() }, modifier = Modifier.testTag("projectMenuDelete"))
        }
    }
}

@Composable
private fun ThreadRow(title: String, meta: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).testTag(tag).clickable(onClick = onClick).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_identification_card), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Text(meta, color = c.textTertiary, fontSize = 12.sp, maxLines = 1)
    }
}

/** The 76dp Add files / Add instructions tiles. */
@Composable
private fun Tile76(title: String, icon: Int, tag: String, modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        modifier.heightIn(min = 76.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).testTag(tag).clickable(onClick = onClick).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    }
}

/** iOS status sheet: the state, next action and the status page's sections in order. */
@Composable
private fun ProjectStatusSheet(status: ProjectStatus?, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    LibrarySheet("Status", "projectStatusSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(status?.stateLabel ?: "On track", color = c.textPrimary, fontSize = 20.sp, fontFamily = AllternitSerif)
            status?.nextAction?.let { Text("Next: $it", color = c.textSecondary, fontSize = 14.sp) }
            val labels = mapOf("goal" to "Goal", "status" to "Status", "next_actions" to "Next actions", "owners" to "Owners", "deadlines" to "Deadlines", "decisions" to "Decisions", "blockers" to "Blockers", "outcome" to "Outcome", "lessons" to "Lessons")
            ProjectStatus.sectionOrder.forEach { k ->
                status?.sections?.get(k)?.takeIf { it.isNotBlank() }?.let { text ->
                    Text(labels[k] ?: k, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    Text(text, color = c.textSecondary, fontSize = 14.sp)
                }
            }
            if (status == null || status.sections.isEmpty()) InlineEmpty("Nothing on the status page yet.", art = EmptyArtKind.Sheets)
        }
    }
}

// MARK: - Code project (iOS CodeProjectDetailView)

@Composable
fun CodeProjectDetailScreen(initial: LibraryProject, store: ProjectsLibraryStore, asksForFolder: Boolean, nav: ProjectsNav, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val project = store.projects.firstOrNull { it.id == initial.id } ?: initial
    val context = LocalContext.current
    val pad = remember(project.id, com.allternit.feature.artifacts.WorkspaceRuntime.accountKey, com.allternit.feature.artifacts.WorkspaceRuntime.selection) { ProjectPadStore(context, ProjectPadStore.scope(project.mode, project.nativeId), project.mode) }
    var look by remember(project.id) { mutableStateOf<Appearance?>(null) }
    var threadsTab by remember(project.id) { mutableStateOf(false) }
    var detailsOpen by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(pad) { pad.load(); look = AppearanceClient.get(project.mode, project.nativeId) }
    val openCustomize = rememberProjectCustomize(project, look, pad) { look = it }
    var padEditOpen by remember { mutableStateOf(false) }
    var folderOpen by remember { mutableStateOf(asksForFolder && project.directory == null) }
    var starting by remember { mutableStateOf(false) }
    var statusOpen by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<ProjectStatus?>(null) }
    var canonicalSessions by remember(project.id) { mutableStateOf<List<ProjectSession>?>(null) }
    var messages by remember(project.id) { mutableStateOf<List<ProjectMessage>>(emptyList()) }
    var sending by remember { mutableStateOf(false) }
    var serverThreads by remember(project.id) { mutableStateOf<List<ProjectThread>>(emptyList()) }
    // The project's own sessions answer the Sessions list first, inside 10 s; past that a clear error and Refresh
    // (web ProjectSessions LOAD_TIMEOUT_MS), never an endless spinner.
    var ownTried by remember(project.id) { mutableStateOf(false) }
    var sessionsError by remember(project.id) { mutableStateOf<String?>(null) }
    var sessionsRetry by remember(project.id) { mutableStateOf(0) }
    LaunchedEffect(project.id, sessionsRetry) {
        while (true) {
            val own = kotlinx.coroutines.withTimeoutOrNull(10_000L) { ProjectMembershipClient.list(project.canonicalProjectId) }
            when {
                own == null -> if (canonicalSessions == null) sessionsError = "Loading sessions took too long. Check your connection, then refresh."
                else -> own.onSuccess { canonicalSessions = it; sessionsError = null }
            }
            ownTried = true
            CoordinatorClient.messages(project.canonicalProjectId)?.let { messages = it }
            serverThreads = CoordinatorClient.threads(project.canonicalProjectId)
            status = CoordinatorClient.status(project.canonicalProjectId)
            kotlinx.coroutines.delay(5_000)
        }
    }
    BackHandler(onBack = onClose)
    val sessions = canonicalSessions ?: store.sessions.filter {
        if (it.projectId != null) it.projectId == project.canonicalProjectId || it.projectId == project.nativeId
        else it.workspaceId != null && (it.workspaceId == project.workspaceRowId || it.workspaceId == project.nativeId)
    }.sortedByDescending { it.updatedAt }
    val scopeId = ProjectPadStore.scope(project.mode, project.nativeId)

    Box(Modifier.fillMaxSize().background(com.allternit.core.design.LocalLookChrome.current.pageFill(c.bgPrimary))) {
        nav.backdrop(scopeId)
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().testTag("codeProjectDetail")) {
            Breadcrumb(project.title, onClose)
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                FolderCover(look, project.title, project.mode, width = 100.dp, flat = true)
                Text(project.title, color = c.textPrimary, fontSize = 24.sp, fontWeight = FontWeight.SemiBold)
                project.description?.takeIf { it.isNotBlank() }?.let { Text(it, color = c.textSecondary, fontSize = 14.sp) }
                val dir = project.directory
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).testTag("codeProjectFolder")
                        .clickable { folderOpen = true }.semantics { contentDescription = if (dir != null) "Folder $dir. Change" else "Choose a folder" }.padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_terminal), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                    Text(dir ?: "Choose a folder", color = if (dir != null) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontFamily = if (dir != null) FontFamily.Monospace else FontFamily.Default, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                }
                error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                LibraryRowButton(if (starting) "Starting…" else "New session", DesignR.drawable.ph_plus, "codeProjectNewSession", enabled = !starting) {
                    starting = true
                    scope.launch {
                        val meta = buildMap { put("workspaceId", project.workspaceRowId ?: project.nativeId); put("projectMode", "code"); project.directory?.let { put("directory", it) } }
                        createProjectSession("New session", "code", meta)
                            .onSuccess { id ->
                                val membership = ProjectSession(id, "New session", 0, null, project.nativeId, "code")
                                ProjectMembershipClient.attach(project.canonicalProjectId, membership)
                                    .onSuccess { nav.openSession(id, "code") }
                                    .onFailure { error = "Session created but not attached. ${it.message}" }
                            }
                            .onFailure { error = "Couldn't add the session to this project. ${it.message ?: ""}".trim() }
                        starting = false
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = openCustomize, modifier = Modifier.testTag("projectCustomize")) { Text("Customize") }
                    ProjectMenu(project, store, onDetails = { detailsOpen = true }, onDelete = { confirmDelete = true })
                }
                PillRow(listOf("al", "pad", "threads"), if (threadsTab) "threads" else if (pad.pad.view == "al") "al" else "pad",
                    { if (it == "threads") "Threads · ${serverThreads.count { t -> t.waitingOnYou }}" else if (it == "al") "Al" else "Pad" }, { "codeProjectH2$it" }) { selected ->
                    threadsTab = selected == "threads"
                    if (!threadsTab) pad.save(pad.pad.copy(view = if (selected == "pad" && pad.pad.view == "list") "list" else selected), scope)
                }
                com.allternit.feature.artifacts.DriveMountEntry("project", project.canonicalProjectId)
                if (!threadsTab && pad.pad.view != "al") ProjectPadCard(project.title, project.mode, pad, hexColor(look?.color),
                    PadBoardData(sessions, emptyList(), 0, ProjectBoardData(status, sessions.map { BoardWork(it.id, it.name, "queued", it.updatedAt) }, emptyList()), onOpenStatus = { statusOpen = true }),
                    onEdit = { padEditOpen = true }, onOpenThread = { id -> nav.openSession(id, sessions.firstOrNull { it.id == id }?.originSurface ?: "code") })
                if (!threadsTab && pad.pad.view == "al") {
                LibraryRowButton("Status · ${status?.stateLabel ?: "Open project status"}", DesignR.drawable.ph_list_checks, "codeProjectAlStatus") { statusOpen = true }
                ProjectConversation(messages, serverThreads) { thread ->
                    thread.sessionId?.let { nav.openSession(it, sessions.firstOrNull { session -> session.id == it }?.originSurface ?: "code") }
                }
                CoordinatorComposer(sending = sending, runtimes = nav.runtimes(), onSendToRuntime = nav.onSendToRuntime?.let { cb -> { rid, t -> cb(project.canonicalProjectId, rid, t) } }, onSend = { text, files ->
                    if (sending) false else {
                        sending = true
                        val ok = CoordinatorClient.send(context, project.canonicalProjectId, text, files)
                        if (!ok) error = "Al did not receive this message. Try again."
                        else CoordinatorClient.messages(project.canonicalProjectId)?.let { messages = it }
                        sending = false
                        ok
                    }
                })
                }
                if (threadsTab) {
                ProjectMembershipPanel(project.canonicalProjectId, nav)
                ProjectThreadsControls(project.canonicalProjectId, sessions, serverThreads, emptyList(), nav)
                Text("Sessions", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                val sessionsLoading = sessions.isEmpty() && sessionsError == null && (!ownTried || (canonicalSessions == null && store.loading))
                if (sessionsLoading) LibrarySpinner("Loading sessions")
                else if (sessions.isEmpty() && sessionsError != null) Column(Modifier.fillMaxWidth().testTag("codeProjectSessionsError"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(sessionsError.orEmpty(), color = AllternitStatic.StatusError, fontSize = 13.sp)
                    TextButton(onClick = {
                        sessionsError = null; ownTried = false; sessionsRetry += 1
                        scope.launch { store.load() }
                    }) { Text("Refresh sessions") }
                }
                else if (sessions.isEmpty()) Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                    com.allternit.core.design.EmptyArt(com.allternit.core.design.EmptyArtKind.Sheets, size = 72.dp)
                    Text("No sessions yet. Start one to work on this project.", color = c.textSecondary, fontSize = 14.sp)
                }
                }
            }
        }
    }
    if (statusOpen) ProjectStatusSheet(status, onDismiss = { statusOpen = false })
    if (detailsOpen) ProjectDetailsSheet(project, look, store, onDismiss = { detailsOpen = false })
    if (padEditOpen) PadEditSheet(pad, onDismiss = { padEditOpen = false })
    if (confirmDelete) AlertDialog(onDismissRequest = { confirmDelete = false }, title = { Text("Delete project?") }, text = { Text(error ?: "Supported runtimes retain deleted projects for 30 days. Older runtimes may delete permanently.") },
        confirmButton = { com.allternit.core.design.HoldDeleteButton(onClick = { scope.launch { store.delete(project).onSuccess { onClose() }.onFailure { error = it.message ?: "Could not delete the project. Try again." } } }) { Text("Delete") } },
        dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } })
    if (folderOpen) {
        // iOS ProjectFolderPickerSheet: browse the computer's folders (or type a full path).
        ProjectFolderPickerSheet(project.title, nav.runtimeGet, onPick = { picked ->
            folderOpen = false
            scope.launch { store.setDirectory(project, picked.path).onFailure { error = it.message } }
        }, onDismiss = { folderOpen = false })
    }
}

// MARK: - Design project (iOS DesignProjectCanvasView)

@Composable
fun DesignProjectCanvasScreen(project: LibraryProject, store: ProjectsLibraryStore, nav: ProjectsNav, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val dark = c.bgPrimary.luminance() < 0.5f
    var editor by remember { mutableStateOf(false) }
    var look by remember(project.id) { mutableStateOf<Appearance?>(null) }
    LaunchedEffect(project.id) { look = AppearanceClient.get(project.mode, project.nativeId) }
    if (!editor) {
        Column(Modifier.fillMaxSize()) {
            TextButton(onClick = { editor = true }) { Text("Open design canvas") }
            Box(Modifier.weight(1f)) { ProjectDetailScreen(project, store, look, nav, onLookSaved = { look = it }, onClose = onClose) }
        }
        return
    }
    BackHandler { editor = false }
    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("designProjectCanvas")) {
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onClose, modifier = Modifier.testTag("designCanvasClose")) { Text("Close", color = c.textPrimary) }
            Text(project.title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(end = 60.dp))
        }
        // The canvas saves itself in the web app; the editor's own close message also closes it.
        ArtifactLiveWebView(
            LiveRoute(ArtifactWeb.designUrl(project.nativeId, project.title, fromProject = true, dark = dark), "design", editor = true),
            Modifier.weight(1f).fillMaxWidth(),
            onClose = onClose,
        )
    }
}

/** Full-bleed past a parent's horizontal padding of [by] on each side (the project band reaches the screen edges). */
private fun Modifier.bleed(by: androidx.compose.ui.unit.Dp): Modifier = layout { m, cs ->
    val extra = by.roundToPx() * 2
    val p = m.measure(cs.copy(minWidth = cs.maxWidth + extra, maxWidth = cs.maxWidth + extra))
    layout(cs.maxWidth, p.height) { p.place(-extra / 2, 0) }
}
