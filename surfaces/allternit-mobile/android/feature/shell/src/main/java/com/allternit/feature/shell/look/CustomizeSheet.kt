package com.allternit.feature.shell.look

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.CustomizeHint
import com.allternit.core.design.CustomizeLabel
import com.allternit.core.design.CustomizeRequest
import com.allternit.core.design.CustomizeSeg
import com.allternit.core.design.CustomizeSwitchRow
import com.allternit.core.design.CustomizeTab
import com.allternit.core.design.CustomizeTarget
import com.allternit.core.design.CustomizeTextAction
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.core.design.R as DesignR
import com.allternit.feature.bots.BotEditorLink
import com.allternit.feature.bots.BotIdentityControls
import com.allternit.feature.bots.BotIdentitySaver
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.computer.AciViews
import com.allternit.feature.computer.AciViewsStore
import com.allternit.feature.computer.DrawerEditMode
import com.allternit.feature.computer.ShellEditPrefs
import com.allternit.feature.computer.SidebarEditor
import com.allternit.feature.computer.SidebarSection
import com.allternit.feature.computer.SidebarSections
import com.allternit.feature.projects.ProjectCoverControls
import com.allternit.feature.projects.ProjectCustomizing
import com.allternit.feature.projects.ProjectDashboardControls
import com.allternit.feature.shell.RailDeleteSectionDialog
import com.allternit.feature.shell.RailSection
import com.allternit.feature.shell.RailSectionsPrefs
import com.allternit.feature.shell.RailSectionsStore
import com.allternit.feature.shell.ShellMode
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** What Reset in the header does: every part of the open tab puts its own action here. */
private val LocalCustomizeResets = staticCompositionLocalOf<SnapshotStateList<() -> Unit>> { mutableStateListOf() }

/** Makes [action] part of Reset while this is on show. */
@Composable
internal fun CustomizeResetAction(action: () -> Unit) {
    val resets = LocalCustomizeResets.current
    val now by rememberUpdatedState(action)
    DisposableEffect(resets) {
        val run: () -> Unit = { now() }
        resets.add(run)
        onDispose { resets.remove(run) }
    }
}

/**
 * Customize (allternit-ai CustomizePanel on a phone): Look for every screen, the drawers, and the thing on screen.
 * Every change applies at once. [signedIn] false leaves Look and Sidebar working; a bot or project needs the account.
 * [onArrange] closes nothing itself: the shell opens the drawer to put chats into sections.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun CustomizeSheet(
    request: CustomizeRequest,
    runtime: LookRuntime,
    bots: BotModeStore,
    backend: ChatBackend?,
    signedIn: Boolean,
    mode: ShellMode,
    onArrange: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = false)
    // It opens at its full height; half is a drag away.
    LaunchedEffect(state) {
        if (snapshotFlow { state.targetValue }.first { it != SheetValue.Hidden } == SheetValue.PartiallyExpanded) state.expand()
    }
    val front = remember(request) { runtime.screens.front }
    var target by remember(request) { mutableStateOf(request.target ?: targetOf(front)) }
    var tab by remember(request) { mutableStateOf(if (request.tab == CustomizeTab.This && target == null) CustomizeTab.Look else request.tab) }
    var section by remember(request) { mutableStateOf(request.section) }
    var drawer by remember(request) { mutableStateOf(DrawerEditMode.of(mode.raw)) }
    val session = remember { LookSession() }
    val resets = remember { mutableStateListOf<() -> Unit>() }
    val close: () -> Unit = { scope.launch { state.hide() }.invokeOnCompletion { onDismiss() } }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        containerColor = LocalLookChrome.current.fill(LookPart.Menus, c.bgPrimary),
        shape = RoundedCornerShape(topStart = 26.dp, topEnd = 26.dp),
    ) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.92f).testTag("customizeSheet")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    CustomizeTextAction("Reset", "customizeReset", icon = DesignR.drawable.ph_arrow_counter_clockwise, enabled = resets.isNotEmpty()) { resets.toList().forEach { it() } }
                }
                Text("Customize", color = c.textPrimary, fontSize = 19.sp, fontWeight = FontWeight.Bold, modifier = Modifier.semantics { heading() })
                Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                    TextButton(onClick = close, modifier = Modifier.heightIn(min = 48.dp).testTag("customizeDone")) {
                        Text("Done", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp).selectableGroup()) {
                TabButton("Look", tab == CustomizeTab.Look, "customizeTabLook", Modifier.weight(1f)) { tab = CustomizeTab.Look }
                TabButton("Sidebar", tab == CustomizeTab.Sidebar, "customizeTabSidebar", Modifier.weight(1f)) { tab = CustomizeTab.Sidebar }
                target?.let { t -> TabButton(titleOf(t, bots), tab == CustomizeTab.This, "customizeTabThis", Modifier.weight(1f)) { tab = CustomizeTab.This } }
            }
            HorizontalDivider(color = c.borderSubtle)
            LookUndoBar(session, Modifier.padding(horizontal = 16.dp))
            CompositionLocalProvider(LocalCustomizeResets provides resets) {
                key(tab, target) {
                    Column(
                        Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).imePadding().navigationBarsPadding()
                            .padding(horizontal = 16.dp).padding(top = 14.dp, bottom = 28.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        when (tab) {
                            CustomizeTab.Look -> LookTab(session, section) { section = it }
                            CustomizeTab.Sidebar -> SidebarTab(
                                drawer, onDrawer = { drawer = it },
                                onArrange = if (drawer == DrawerEditMode.of(mode.raw) && (mode == ShellMode.Home || mode == ShellMode.Code)) onArrange else null,
                                onDockAndWidgets = { target = CustomizeTarget.Aci; tab = CustomizeTab.This },
                            )
                            CustomizeTab.This -> when (val t = target) {
                                is CustomizeTarget.Bot -> BotTab(session, t, front.screen, bots, backend, signedIn)
                                is CustomizeTarget.Group -> ScreenLook(session, groupScreen(t, front.screen, bots))
                                is CustomizeTarget.Project -> ProjectTab(session, t, signedIn)
                                CustomizeTarget.Aci -> AciTab(session)
                                is CustomizeTarget.Screen -> {
                                    ScreenLook(session, t.screen)
                                    if (t.scope == HOME) LookGreeting(session, t.screen)
                                }
                                null -> Unit
                            }
                        }
                    }
                }
            }
        }
    }
}

private const val HOME = "view:home"

/** The thing in front. Null when it has no look of its own, or stays as it is (a meeting, an artifact). */
private fun targetOf(front: NamedScreen): CustomizeTarget? {
    val screen = front.screen
    val scope = screen.scope ?: return null
    if (screen.opaque) return null
    val id = scope.substringAfter(':')
    return when {
        scope == CustomizeTarget.Aci.scope -> CustomizeTarget.Aci
        scope.startsWith("bot:") -> CustomizeTarget.Bot(id)
        scope.startsWith("group:") -> CustomizeTarget.Group(id)
        scope.startsWith("project:") -> CustomizeTarget.Project(id.substringBefore(':'), id.substringAfter(':'), projectOf(scope)?.project?.title ?: "Project")
        else -> CustomizeTarget.Screen(screen, scope, front.title)
    }
}

/** The project's own state, kept by its page. */
private fun projectOf(scope: String): ProjectCustomizing? = ProjectCustomizing.latest?.takeIf { it.lookScope == scope }

private fun titleOf(target: CustomizeTarget, bots: BotModeStore): String = when (target) {
    is CustomizeTarget.Screen -> target.title
    is CustomizeTarget.Bot -> bots.bot(target.botId)?.displayName ?: "Bot"
    is CustomizeTarget.Group -> bots.groups.firstOrNull { it.id == target.groupId }?.name?.ifBlank { null } ?: "Group chat"
    is CustomizeTarget.Project -> projectOf(target.scope)?.project?.title ?: target.title
    CustomizeTarget.Aci -> "ACI"
}

@Composable
private fun TabButton(text: String, on: Boolean, testTag: String, modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(modifier.selectable(selected = on, role = Role.Tab, onClick = onClick).testTag(testTag), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.heightIn(min = 46.dp).padding(horizontal = 6.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
            Text(
                text, color = if (on) c.textPrimary else c.textSecondary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
            )
        }
        Box(Modifier.fillMaxWidth().height(2.dp).then(if (on) Modifier.background(c.textPrimary) else Modifier))
    }
}

/** Customize > Sidebar: one drawer at a time; its sections are kept by the shell. */
@Composable
private fun SidebarTab(drawer: DrawerEditMode, onDrawer: (DrawerEditMode) -> Unit, onArrange: (() -> Unit)?, onDockAndWidgets: () -> Unit) {
    val context = LocalContext.current
    var removing by remember { mutableStateOf<RailSection?>(null) }
    val sections = RailSectionsStore.current(context)
    fun save(change: (List<RailSection>) -> List<RailSection>) = RailSectionsStore.save(context, change(RailSectionsStore.current(context)))
    CustomizeResetAction { ShellEditPrefs.resetDrawer(context, drawer.id) }
    SidebarEditor(
        drawer, onDrawer,
        SidebarSections(
            sections.map { SidebarSection(it.id, it.name) },
            onAdd = {
                save { RailSectionsPrefs.add(it, RailSectionsPrefs.DEFAULT_NAME) }
                RailSectionsStore.current(context).last().id
            },
            onRename = { id, name -> save { RailSectionsPrefs.rename(it, id, name) } },
            onRemove = { id -> removing = sections.firstOrNull { it.id == id } },
            onMove = { from, to -> save { RailSectionsPrefs.move(it, from, to) } },
        ),
        onArrange, onDockAndWidgets,
    )
    removing?.let { section ->
        RailDeleteSectionDialog(
            section,
            onConfirm = { save { RailSectionsPrefs.remove(it, section.id) }; removing = null },
            onDismiss = { removing = null },
        )
    }
}

/** Customize > a bot (allternit-ai BotTab): who it is, its look, and the way to the rest of it. */
@Composable
private fun BotTab(session: LookSession, target: CustomizeTarget.Bot, front: LookScreen, bots: BotModeStore, backend: ChatBackend?, signedIn: Boolean) {
    val scope = rememberCoroutineScope()
    val bot = bots.bot(target.botId)
    if (!signedIn) CustomizeHint("Sign in to change this bot.")
    if (bot == null) {
        if (signedIn) CustomizeHint("This bot is still loading. Try again in a moment.")
        return
    }
    BotIdentityControls(bot, bots, locked = !signedIn)
    if (signedIn) {
        CustomizeResetAction { BotIdentitySaver.resetColours(bots, bot) }
        ScreenLook(
            session, front.takeIf { it.scope == target.scope } ?: LookScreen(LookSurface.Bot, target.scope, listOf(bot.accentHex)),
            bot, onBotSaved = { scope.launch { bots.refreshAgents() } },
        )
    }
    BotEditorLink(bot, bots, backend, locked = !signedIn)
}

/** A group chat has a look and nothing else of its own here. */
private fun groupScreen(target: CustomizeTarget.Group, front: LookScreen, bots: BotModeStore): LookScreen =
    front.takeIf { it.scope == target.scope } ?: LookScreen(
        LookSurface.Group, target.scope,
        bots.groups.firstOrNull { it.id == target.groupId }?.memberIds.orEmpty().map { bots.bot(it)?.accentHex },
    )

private enum class ProjectPart { Cover, Dashboard, Wallpaper }

/** Customize > a project (allternit-ai ProjectTab). */
@Composable
private fun ProjectTab(session: LookSession, target: CustomizeTarget.Project, signedIn: Boolean) {
    var part by remember { mutableStateOf(ProjectPart.Cover) }
    val project = projectOf(target.scope)
    CustomizeSeg("Project settings", ProjectPart.entries.map { it to it.name }, part, "customizeProjectPart") { part = it }
    if (part == ProjectPart.Wallpaper) return ScreenLook(session, LookScreen(LookSurface.Project, target.scope))
    val usable = project?.usable == true
    if (!signedIn) CustomizeHint("Sign in to change this project.")
    else if (!usable) CustomizeHint("Open the project again to change its ${part.name.lowercase()}.")
    if (project == null) return
    val locked = !signedIn || !usable
    if (part == ProjectPart.Cover) {
        if (!locked) CustomizeResetAction { project.resetCover() }
        ProjectCoverControls(project, locked)
    } else {
        if (!locked) CustomizeResetAction { project.resetDashboard() }
        ProjectDashboardControls(project, locked)
    }
}

private val ACI_WIDGETS = listOf(AciViews.WIDGET_COMPUTERS, AciViews.WIDGET_NEEDS_YOU, AciViews.WIDGET_NEXT_TASK, AciViews.WIDGET_USAGE)

/** Customize > ACI (allternit-ai AciTab): the wallpaper, what is on ACI home, and its dock. */
@Composable
private fun AciTab(session: LookSession) {
    val context = LocalContext.current
    val state = AciViewsStore.current(context)
    ScreenLook(session, LookScreen(LookSurface.Other, CustomizeTarget.Aci.scope))
    CustomizeResetAction { AciViewsStore.update(context) { it.copy(widgets = AciViews.defaultWidgets, dock = AciViews.dockDefaultPins) } }
    CustomizeLabel("On ACI home")
    Column {
        ACI_WIDGETS.forEach { id ->
            CustomizeSwitchRow(AciViews.widgetLabels.first { it.first == id }.second, id in state.widgets, "customizeAciWidget$id") {
                AciViewsStore.update(context) { it.toggleWidget(id) }
            }
        }
    }
    CustomizeLabel("Dock")
    Column {
        state.visible.forEach { id ->
            val view = AciViews.meta(id)
            CustomizeSwitchRow(view.label, id in state.dock, "customizeAciDock$id", icon = view.icon) { AciViewsStore.update(context) { it.toggleDock(id) } }
        }
    }
    CustomizeHint("The dock follows the order of your ACI tabs. Hidden tabs leave it too.")
}
