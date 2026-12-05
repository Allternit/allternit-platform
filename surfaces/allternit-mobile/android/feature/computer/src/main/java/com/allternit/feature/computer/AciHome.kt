package com.allternit.feature.computer

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.OverviewCardSizes
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.delay

/*
 * ACI home (Shell IA 12-04, step A5; DECISIONS "ACI = More", "ACI home cards = live view previews"; web
 * src/views/aci/AciHomeView.tsx on feat/shell-ia-w5). The default screen of ACI:
 *   header   ☰ · dot-word ACI · capsule [List·Grid·Deck cycle, ✎ Edit]   (no +)
 *   status   "2 of 3 computers online · 4 need you · 12 views" in mono caps
 *   widgets  Computers x/y online · Needs you · Next task (each can be turned off in ✎)
 *   views    every view in the user's order, List · Grid · Deck at the shared overview sizes; Big spans both columns
 *   bottom   the floating mode orb + "Search or enter URL" (opens the browser)
 * On the ACI Browser view's background (dot grid on the page colour).
 */

/** What the shell supplies to ACI home: the screens, data and navigation that live outside feature:computer. */
class AciHomeHost(
    /** Opens a view whose screen is a shell page (Projects, Artifacts, Automation Tasks, Catalog, Freeweights, Meetings, Phones). */
    val openView: (viewId: String) -> Unit,
    /**
     * The real screen for a view whose screen lives outside this module, for its live preview; null when Android has
     * no native screen for it (the card is then a text card). Called inside [AciPreviewScope].
     */
    val previewOf: (viewId: String) -> (@Composable () -> Unit)?,
    /** The inbox's waiting items (read in composition, so the widget follows the shell's inbox store). */
    val needsYou: @Composable () -> AciNeedsYou,
    val openInbox: () -> Unit,
    /** The soonest scheduled runs (automation routines). */
    val nextTask: suspend () -> AciNextTask,
    /** The shell's mode orb (tap: Home · Code · ACI, hold: the hub). */
    val modeOrb: @Composable () -> Unit,
)

data class AciNeedsYou(val loaded: Boolean, val available: Boolean, val count: Int, val top: String?)

sealed interface AciNextTask {
    data object Loading : AciNextTask
    /** [upcoming]: "name · when" of the next few runs, soonest first; empty when nothing is scheduled. */
    data class Ready(val nextName: String?, val nextWhen: String?, val upcoming: List<String>) : AciNextTask
    data object SignedOut : AciNextTask
    data class Unavailable(val message: String) : AciNextTask
}

/** The Computers console summary, shared by ACI home and the drawer's Computers card. */
sealed interface AciComputers {
    data object Loading : AciComputers
    data class Failed(val message: String) : AciComputers
    data class Ready(val total: Int, val online: Int, val attention: List<String>, val rows: List<String>) : AciComputers

    /** "2 of 3 online", "No computers yet", or the loading / error words. */
    val keyLine: String
        get() = when (this) {
            Loading -> "Loading…"
            is Failed -> message.substringBefore('.').ifEmpty { message }
            is Ready -> if (total == 0) "No computers yet" else "$online of $total online"
        }
}

/** One read of the console list per ACI home visit; the last answer paints at once on the next visit. */
object AciComputersStore {
    var state: AciComputers by mutableStateOf(AciComputers.Loading)
        private set

    suspend fun refresh(signedIn: Boolean) {
        if (!signedIn) { state = AciComputers.Failed("Sign in to see your computers."); return }
        state = when (val r = AciApi.console()) {
            is AciApi.Result.Ok -> {
                val list = r.value.sortedByDescending { it.isOnline }
                AciComputers.Ready(
                    total = list.size,
                    online = list.count { it.isOnline },
                    attention = list.filter { it.attention.isNotEmpty() }.map { "${it.name}: ${it.attention.joinToString(", ")}" },
                    rows = list.map { "${it.name} · ${if (it.isAsleep) "Asleep" else if (it.isOnline) "Online" else "Offline"}" },
                )
            }
            is AciApi.Result.Failed -> if (r.message == CONSOLE_UNAVAILABLE) AciComputers.Failed("Computers unavailable.") else AciComputers.Failed(r.message)
        }
    }
}

/** "3 of 4 computers online · 2 need you" (web aciStatusLine). */
internal fun aciStatusLine(s: AciComputers, needsYou: Int): String {
    val needs = if (needsYou > 0) " · $needsYou need${if (needsYou == 1) "s" else ""} you" else ""
    return when (s) {
        AciComputers.Loading -> "Checking your computers…"
        is AciComputers.Failed -> if (s.message.startsWith("Sign in")) "Sign in to see your computers$needs" else "Computers unavailable$needs"
        is AciComputers.Ready -> if (s.total == 0) "No computers yet$needs" else "${s.online} of ${s.total} computer${if (s.total == 1) "" else "s"} online$needs"
    }
}

/** True when [id] gets a live miniature of its real screen (only views with a native Android screen). */
internal fun aciHasLivePreview(id: String, home: AciHomeHost?): Boolean = when (id) {
    "browser" -> false // drawn as a browser window instead
    in ACI_TEXT_ONLY_VIEWS -> false
    "computers", "extensions" -> true
    else -> home?.previewOf(id) != null
}

/** True when the card has a preview area at all (a live screen or the Browser window); false = text card. */
internal fun aciHasCardArt(id: String, home: AciHomeHost?): Boolean = id == "browser" || aciHasLivePreview(id, home)

@Composable
internal fun AciHome(host: AciHost, devices: List<AciDevice>?, onRefreshDevices: suspend () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val home = host.home
    val views = AciViewsStore.current(context)
    var editing by remember { mutableStateOf(false) }
    val computers = AciComputersStore.state
    val needsYou = home?.needsYou?.invoke()
    var nextTask by remember { mutableStateOf<AciNextTask>(AciNextTask.Loading) }
    LaunchedEffect(host.signedIn) { AciComputersStore.refresh(host.signedIn) }
    // The shell makes a new host on each of its recompositions: read the latest, load once per sign-in change.
    val loadNext by androidx.compose.runtime.rememberUpdatedState(home?.nextTask)
    LaunchedEffect(host.signedIn) {
        val load = loadNext
        nextTask = when {
            !host.signedIn -> AciNextTask.SignedOut
            load == null -> AciNextTask.Unavailable("Open Automation Tasks to see your schedule.")
            else -> runCatching { load() }.getOrElse { AciNextTask.Unavailable("Couldn’t load tasks.") }
        }
    }
    val extensions = remember { AciExtensionsStore(context) }
    val browserPage = AciBrowserRecent.current(context)

    fun open(id: String) {
        when (id) {
            "browser" -> AciNav.open(AciTab.Agent)
            "teach" -> AciNav.openTeach()
            "computers", "files" -> AciNav.open(AciTab.Computers)
            "extensions" -> AciNav.open(AciTab.Extensions)
            else -> home?.openView?.invoke(id)
        }
    }
    fun keyLine(id: String): String = when (id) {
        "browser" -> browserPage?.let { "Recent: ${it.host.ifEmpty { it.url }}" } ?: "Start page"
        "computers" -> computers.keyLine
        "automation" -> when (val t = nextTask) {
            AciNextTask.Loading -> "Loading…"
            is AciNextTask.Ready -> t.nextWhen?.let { "Next: $it" } ?: "Nothing scheduled"
            AciNextTask.SignedOut -> "Sign in to see tasks"
            is AciNextTask.Unavailable -> "Couldn’t load tasks"
        }
        "extensions" -> extensions.items.count { it.installed && it.enabled }.let { if (it == 0) "None on" else "$it on" }
        else -> AciViews.meta(id).blurb.substringBefore('.')
    }
    // A card's live lines (List rows and text cards): the view's own data where Android has it here.
    fun lines(id: String): Pair<List<String>, String?> = when (id) {
        "computers" -> when (computers) {
            is AciComputers.Ready -> computers.rows to "Add a computer for your agents to use."
            else -> emptyList<String>() to computers.keyLine
        }
        "automation" -> when (val t = nextTask) {
            is AciNextTask.Ready -> t.upcoming to "Nothing scheduled. Make a recurring task in Automation Tasks."
            else -> emptyList<String>() to keyLine(id)
        }
        "files" -> emptyList<String>() to "Browse the files on any of your computers. Open one in Computers."
        else -> emptyList<String>() to null
    }

    val shown = views.visible
    val needsCount = if (needsYou?.loaded == true && needsYou.available) needsYou.count else 0
    val status = aciStatusLine(computers, needsCount) + " · ${shown.size} view${if (shown.size == 1) "" else "s"}"

    // Live slots: only cards on screen, at most MAX_LIVE_PREVIEWS, mounted one after another (not all in one frame).
    val listState = rememberLazyListState()
    val gridState = rememberLazyGridState()
    val livable = shown.filter { aciHasLivePreview(it, home) }.toSet()
    val wanted by remember(views.layout, livable) {
        derivedStateOf {
            val keys = when (views.layout) {
                AciHomeLayout.List -> emptyList()
                AciHomeLayout.Grid -> gridState.layoutInfo.visibleItemsInfo.map { it.key }
                AciHomeLayout.Deck -> listState.layoutInfo.visibleItemsInfo.map { it.key }
            }
            keys.mapNotNull { k -> (k as? String)?.takeIf { it.startsWith(VIEW_KEY) }?.removePrefix(VIEW_KEY) }
                .filter { it in livable }.take(MAX_LIVE_PREVIEWS)
        }
    }
    val granted = remember { mutableStateListOf<String>() }
    LaunchedEffect(wanted) {
        granted.retainAll(wanted)
        for (id in wanted) if (id !in granted) {
            if (granted.isNotEmpty()) delay(120)
            granted.add(id)
        }
    }

    @Composable
    fun art(id: String) {
        when {
            id == "browser" -> AciBrowserCardPreview()
            else -> AciLivePreview(id, keyLine(id), live = id in granted, content = {
                when (id) {
                    "computers" -> AciComputersPane(host, devices, onRefresh = onRefreshDevices)
                    "extensions" -> AciExtensionsView()
                    else -> home?.previewOf(id)?.invoke()
                }
            })
        }
    }

    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("aciHome")) {
        AciDotGrid()
        Column(Modifier.fillMaxSize().statusBarsPadding()) {
            // Header: ☰ · ACI dot-word · capsule (layout cycle, ✎). No + (Computers has its own).
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                host.menuButton()
                Box(Modifier.padding(start = 10.dp).semantics(mergeDescendants = true) { heading() }) {
                    PixelWordmark(height = 16.dp, suffix = "ACI", wordOnly = true)
                }
                Spacer(Modifier.weight(1f))
                com.allternit.feature.artifacts.HeaderCapsule {
                    val all = AciHomeLayout.entries
                    val next = all[(all.indexOf(views.layout) + 1) % all.size]
                    com.allternit.feature.artifacts.LibraryIconButton(next.icon, "Layout: ${views.layout.label}. Show as ${next.label.lowercase()}", "aciHomeLayout", iconSize = 20) {
                        AciViewsStore.update(context) { it.withLayout(next) }
                    }
                    com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_pencil_simple, "Edit ACI home", "aciHomeEdit", iconSize = 20) { editing = true }
                }
            }
            Box(Modifier.weight(1f).fillMaxWidth()) {
                val statusItem: @Composable () -> Unit = {
                    Text(
                        status.uppercase(), color = c.textTertiary, fontSize = 10.5.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
                        maxLines = 2, modifier = Modifier.padding(horizontal = 4.dp, vertical = 6.dp).testTag("aciHomeStatus"),
                    )
                }
                val widgetsItem: @Composable () -> Unit = {
                    if (views.widgets.isNotEmpty()) AciWidgets(
                        widgets = views.widgets, computers = computers, needsYou = needsYou, nextTask = nextTask,
                        onComputers = { open("computers") }, onInbox = { home?.openInbox?.invoke() }, onAutomation = { open("automation") },
                    )
                }
                val bottomRoom = 112.dp
                if (shown.isEmpty()) {
                    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
                        statusItem(); widgetsItem()
                        Text(
                            "Every view is hidden. Use ✎ Edit to show them again.", color = c.textSecondary, fontSize = 14.sp,
                            modifier = Modifier.padding(top = 32.dp).align(Alignment.CenterHorizontally).testTag("aciHomeEmpty"),
                        )
                    }
                } else when (views.layout) {
                    AciHomeLayout.List -> LazyColumn(Modifier.fillMaxSize().testTag("aciHomeList"), state = listState, contentPadding = PaddingValues(bottom = bottomRoom)) {
                        item(key = "status") { Box(Modifier.padding(horizontal = 16.dp)) { statusItem() } }
                        item(key = "widgets") { Box(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) { widgetsItem() } }
                        items(shown, key = { VIEW_KEY + it }) { id ->
                            AciListRow(id, keyLine(id), onClick = { open(id) })
                        }
                    }
                    AciHomeLayout.Grid -> LazyVerticalGrid(
                        columns = GridCells.Fixed(OverviewCardSizes.GRID_COLUMNS),
                        state = gridState,
                        modifier = Modifier.fillMaxSize().testTag("aciHomeGrid"),
                        contentPadding = PaddingValues(start = OverviewCardSizes.GridMargin, end = OverviewCardSizes.GridMargin, bottom = bottomRoom),
                        horizontalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap),
                        verticalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap),
                    ) {
                        item(key = "status", span = { GridItemSpan(maxLineSpan) }) { statusItem() }
                        item(key = "widgets", span = { GridItemSpan(maxLineSpan) }) { widgetsItem() }
                        items(shown, key = { VIEW_KEY + it }, span = { GridItemSpan(if (it in views.big) maxLineSpan else 1) }) { id ->
                            val big = id in views.big
                            AciViewCard(
                                id, keyLine(id), lines(id), art = if (aciHasCardArt(id, home)) ({ art(id) }) else null,
                                onClick = { open(id) },
                                modifier = Modifier.fillMaxWidth().height(if (big) BigCardHeight else OverviewCardSizes.GridCardHeight),
                            )
                        }
                    }
                    AciHomeLayout.Deck -> {
                        val cardW = OverviewCardSizes.deckWidth(LocalConfiguration.current.screenWidthDp)
                        LazyColumn(
                            Modifier.fillMaxSize().testTag("aciHomeDeck"), state = listState,
                            contentPadding = PaddingValues(bottom = bottomRoom),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap),
                        ) {
                            item(key = "status") { Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) { statusItem() } }
                            item(key = "widgets") { Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) { widgetsItem() } }
                            items(shown, key = { VIEW_KEY + it }) { id ->
                                AciViewCard(
                                    id, keyLine(id), lines(id), art = if (aciHasCardArt(id, home)) ({ art(id) }) else null,
                                    onClick = { open(id) },
                                    modifier = Modifier.width(cardW.dp).height(OverviewCardSizes.deckHeight(cardW).dp),
                                )
                            }
                        }
                    }
                }
            }
        }
        // The app's own bottom bar, floating: the mode orb, then the address bar (opens the browser). No shortcut dock.
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, bottom = 12.dp)
                .testTag("aciHomeBottomBar"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (home != null) home.modeOrb() else host.composerControls(false) {}
            val pill = CircleShape
            Row(
                Modifier.weight(1f).height(41.dp)
                    .shadow(6.dp, pill, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.10f))
                    .clip(pill).background(c.bgPrimary).border(1.dp, c.borderSubtle, pill)
                    .clickable(role = Role.Button, onClickLabel = "Open the browser") { AciNav.open(AciTab.Agent) }
                    .padding(horizontal = 14.dp)
                    .testTag("aciHomeAddress"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_magnifying_glass), null, tint = c.textTertiary, modifier = Modifier.size(15.dp))
                Text("Search or enter URL", color = c.textTertiary, fontSize = 14.sp, maxLines = 1)
            }
        }
    }
    if (editing) AciHomeEditSheet(onDismiss = { editing = false })
}

private const val VIEW_KEY = "view:"

/** A Big card spans both grid columns and gets a taller preview. */
private val BigCardHeight = 260.dp

/** The ACI Browser view's background (AciBrowserLanding): the page colour with the 22 dp dot grid. */
@Composable
internal fun AciDotGrid(modifier: Modifier = Modifier) {
    val dot = AllternitTheme.colors.textPrimary.copy(alpha = 0.18f)
    Canvas(modifier.fillMaxSize()) {
        val step = 22.dp.toPx()
        var y = 11.dp.toPx()
        while (y < size.height) {
            var x = 11.dp.toPx()
            while (x < size.width) {
                drawCircle(dot, radius = 1.dp.toPx(), center = Offset(x, y))
                x += step
            }
            y += step
        }
    }
}

private val CardShape = RoundedCornerShape(16.dp)

/** Grid and Deck card: the preview (or Browser window) on top, then icon + name and one status line; text cards show the blurb and lines. */
@Composable
private fun AciViewCard(
    id: String,
    keyLine: String,
    lines: Pair<List<String>, String?>,
    art: (@Composable () -> Unit)?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val meta = AciViews.meta(id)
    Column(
        modifier
            .clip(CardShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CardShape)
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = "${meta.label}, $keyLine" }
            .padding(10.dp)
            .testTag("aciHomeCard_$id"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (art != null) {
            Box(Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(11.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(11.dp))) { art() }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                Text(meta.label, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Text(
                if (id == "browser") keyLine else meta.blurb, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
        } else {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                Text(meta.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            AciCardText(id, lines.first, lines.second, Modifier.weight(1f))
        }
    }
}

/** A List row (the overview's List: one row per view, at least 60 dp). */
@Composable
private fun AciListRow(id: String, keyLine: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val meta = AciViews.meta(id)
    Row(
        Modifier.fillMaxWidth()
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = "${meta.label}, $keyLine" }
            .heightIn(min = OverviewCardSizes.ListRowMin)
            .padding(horizontal = 20.dp, vertical = 6.dp)
            .testTag("aciHomeRow_$id"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            Icon(painterResource(meta.icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(meta.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(keyLine, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Console widgets: Computers online (with what needs attention), Needs you, Next task. Off-switches are in ✎ Edit. */
@Composable
private fun AciWidgets(
    widgets: List<String>,
    computers: AciComputers,
    needsYou: AciNeedsYou?,
    nextTask: AciNextTask,
    onComputers: () -> Unit,
    onInbox: () -> Unit,
    onAutomation: () -> Unit,
) {
    val computersOn = AciViews.WIDGET_COMPUTERS in widgets
    val side = AciViews.defaultWidgets.filter { it != AciViews.WIDGET_COMPUTERS && it in widgets }
    @Composable
    fun sideWidget(id: String, modifier: Modifier) = when (id) {
        AciViews.WIDGET_NEEDS_YOU -> NeedsYouWidget(needsYou, onInbox, modifier)
        else -> NextTaskWidget(nextTask, onAutomation, modifier)
    }
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap)) {
        if (computersOn) ComputersWidget(computers, onComputers, Modifier.weight(1f).fillMaxHeight())
        if (side.isNotEmpty()) {
            if (computersOn) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(OverviewCardSizes.GridGap)) {
                    side.forEach { sideWidget(it, Modifier.fillMaxWidth()) }
                }
            } else side.forEach { sideWidget(it, Modifier.weight(1f).fillMaxHeight()) }
        }
    }
}

@Composable
private fun WidgetCard(label: String, onClick: () -> Unit, testTag: String, modifier: Modifier, content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        modifier.clip(CardShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CardShape)
            .clickable(role = Role.Button, onClickLabel = "Open $label", onClick = onClick)
            .semantics(mergeDescendants = true) {}
            .padding(12.dp).testTag(testTag),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Text(label.uppercase(), color = c.textTertiary, fontSize = 10.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace, maxLines = 1)
        content()
    }
}

@Composable
private fun ComputersWidget(s: AciComputers, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    WidgetCard("Computers", onClick, "aciWidgetComputers", modifier) {
        when (s) {
            AciComputers.Loading -> Text("Loading…", color = c.textTertiary, fontSize = 13.sp)
            is AciComputers.Failed -> Text(s.message, color = c.textSecondary, fontSize = 13.sp, maxLines = 3)
            is AciComputers.Ready -> {
                Row(verticalAlignment = Alignment.Bottom) {
                    Text("${s.online}", color = c.textPrimary, fontSize = 28.sp, fontWeight = FontWeight.Medium)
                    Text(" /${s.total} ", color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.padding(bottom = 4.dp))
                    Text("ONLINE", color = c.textTertiary, fontSize = 10.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace, modifier = Modifier.padding(bottom = 6.dp))
                }
                when {
                    s.total == 0 -> Text("Add a computer for your agents to use.", color = c.textSecondary, fontSize = 12.sp, maxLines = 2)
                    s.attention.isEmpty() -> Text("All computers healthy.", color = c.textSecondary, fontSize = 12.sp, maxLines = 2)
                    else -> s.attention.take(2).forEach { line ->
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Box(Modifier.size(6.dp).clip(CircleShape).background(com.allternit.core.design.PixelCoral))
                            Text(line, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun NeedsYouWidget(n: AciNeedsYou?, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    WidgetCard("Needs you", onClick, "aciWidgetNeedsYou", modifier) {
        when {
            n == null || !n.loaded -> Text("Loading…", color = c.textTertiary, fontSize = 13.sp)
            !n.available -> Text("Inbox unavailable", color = c.textSecondary, fontSize = 13.sp, maxLines = 2)
            n.count == 0 -> Text("Nothing needs you", color = c.textSecondary, fontSize = 13.sp, maxLines = 2)
            else -> {
                Text("${n.count}", color = c.textPrimary, fontSize = 24.sp, fontWeight = FontWeight.Medium)
                n.top?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
        }
    }
}

@Composable
private fun NextTaskWidget(t: AciNextTask, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    WidgetCard("Next task", onClick, "aciWidgetNextTask", modifier) {
        when (t) {
            AciNextTask.Loading -> Text("Loading…", color = c.textTertiary, fontSize = 13.sp)
            AciNextTask.SignedOut -> Text("Sign in to see your scheduled tasks.", color = c.textSecondary, fontSize = 13.sp, maxLines = 2)
            is AciNextTask.Unavailable -> Text(t.message, color = c.textSecondary, fontSize = 13.sp, maxLines = 2)
            is AciNextTask.Ready -> if (t.nextWhen == null) Text("No tasks scheduled", color = c.textSecondary, fontSize = 13.sp) else {
                Text(t.nextWhen, color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                t.nextName?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
        }
    }
}
