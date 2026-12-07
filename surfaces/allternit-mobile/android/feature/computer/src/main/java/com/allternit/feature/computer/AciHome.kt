package com.allternit.feature.computer

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import com.allternit.feature.artifacts.glassSurface
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.async
import kotlinx.coroutines.launch

/*
 * ACI home (Shell IA 12-04, step A5; DECISIONS "ACI = More", "ACI home cards = live view previews"; web
 * src/views/aci/AciHomeView.tsx on feat/shell-ia-w5). The default screen of ACI:
 * D2-10a (PLAN-D2 decisions 10/12, same as iOS ACIHomeView on #3774/#3776):
 *   header   ☰ · dot-word ACI · capsule [✎ Edit]   (no +, no layout cycle)
 *   status   "2 of 3 computers online · 4 need you · 12 views" in mono caps
 *   widgets  two 2x2 glass tiles: Computers x/y online · Needs you (Usage / Next task are switched on in ✎)
 *   views    icon grid, four to a row, every view in the user's order; a tap opens it full screen
 *   bottom   the floating mode orb + the glass dock of pinned views (replaces the address bar)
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
    val modeOrb: @Composable (onMenuOpenChange: (Boolean) -> Unit) -> Unit,
    /** Last 7 UTC days of usage for the Usage widget (settings' fetchUsageWeek); null = not wired, the tile says unavailable. */
    val usageWeek: (suspend () -> AciUsage)? = null,
    /** The Usage screen as a sheet (settings' UsageHybridSheet); a tap on the Usage tile opens it. */
    val usageSheet: (@Composable (onDismiss: () -> Unit) -> Unit)? = null,
    /**
     * The live key line of a view whose data lives outside feature:computer ([AciKeyLines.SHELL_VIEWS]: "15 projects",
     * "Nothing installed yet"), read from the same client its screen uses; null when the shell has none for [viewId].
     */
    val keyLineOf: (suspend (viewId: String) -> String?)? = null,
)

/**
 * Live key lines for the ACI home cards and the ACI rail's Big cards (A5 gap a; web aciKeyLine). Loaded once per ACI home
 * visit; the last answer paints at once on the next visit.
 */
object AciKeyLines {
    /** Views whose line comes from [AciHomeHost.keyLineOf]. */
    val SHELL_VIEWS = listOf("projects", "artifacts", "catalog", "freeweights", "meetings")
    val lines = androidx.compose.runtime.mutableStateMapOf<String, String>()

    fun of(id: String): String? = lines[id]

    /** "3 phones", "No phones yet", or why not (AciApi.phones, the Computers pane's own list). */
    internal suspend fun loadPhones(signedIn: Boolean) {
        lines["phones"] = if (!signedIn) "Sign in to see your phones" else when (val r = AciApi.phones()) {
            is AciApi.Result.Ok -> r.value.size.let { if (it == 0) "No phones yet" else "$it phone${if (it == 1) "" else "s"}" }
            is AciApi.Result.Failed -> "Couldn’t load phones"
        }
    }
}

/** The Usage widget's data: [requests] = the last 7 UTC days oldest first (missing days 0), [costUsd] = week cost. */
sealed interface AciUsage {
    data object Loading : AciUsage
    data class Ready(val requests: List<Long>, val costUsd: Double) : AciUsage
    data object SignedOut : AciUsage
    data class Unavailable(val message: String) : AciUsage
}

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
    /** The online computers' CPU over 24 h, bucketed oldest first (web AciWidgets + bucketCpu); null while loading. */
    var cpu: List<Double>? by mutableStateOf(null)
        private set

    suspend fun refresh(signedIn: Boolean) {
        if (!signedIn) { state = AciComputers.Failed("Sign in to see your computers."); cpu = emptyList(); return }
        val read = AciApi.console()
        state = when (val r = read) {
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
        // Then the online computers' 24 h CPU (the console's own metrics route), read in parallel. Asleep, unavailable or
        // failed reads add nothing; no samples at all = the chart's empty state.
        val online = (read as? AciApi.Result.Ok)?.value.orEmpty().filter { it.isOnline && !it.isAsleep }
        if (online.isEmpty()) { cpu = emptyList(); return }
        if (cpu == null || cpu!!.isEmpty()) cpu = null
        val series = kotlinx.coroutines.coroutineScope {
            online.map { row ->
                async {
                    (AciApi.consoleRead(row.id, "metrics", mapOf("window" to "24h")) as? HostRead.Ok)?.value?.let { body ->
                        body.rows("series").filter { it.str("metric") == "cpu" }.map { cpuPoints(it) }
                    }.orEmpty()
                }
            }.flatMap { it.await() }
        }
        cpu = aciBucketCpu(series, System.currentTimeMillis())
    }
}

/** `points: [[time, value], …]` of one metrics series as (epoch millis, value); bad points are skipped. */
internal fun cpuPoints(series: kotlinx.serialization.json.JsonObject): List<Pair<Long, Double>> =
    (series["points"] as? kotlinx.serialization.json.JsonArray).orEmpty().mapNotNull { p ->
        val pair = p as? kotlinx.serialization.json.JsonArray ?: return@mapNotNull null
        val t = (pair.getOrNull(0) as? kotlinx.serialization.json.JsonPrimitive)?.content?.let { com.allternit.feature.artifacts.parseTime(it) } ?: return@mapNotNull null
        val v = (pair.getOrNull(1) as? kotlinx.serialization.json.JsonPrimitive)?.content?.toDoubleOrNull() ?: return@mapNotNull null
        if (t <= 0) null else t to v
    }

/**
 * The 24 h CPU samples of every online computer averaged into [columns] equal time buckets, oldest first; empty buckets
 * are left out (web bucketCpu). Pure; exported for tests.
 */
internal fun aciBucketCpu(series: List<List<Pair<Long, Double>>>, now: Long, columns: Int = CPU_COLUMNS, spanMs: Long = 86_400_000L): List<Double> {
    val start = now - spanMs
    val sums = DoubleArray(columns)
    val counts = IntArray(columns)
    for (points in series) for ((t, v) in points) {
        if (t < start || t > now) continue
        val i = minOf(columns - 1, (((t - start).toDouble() / spanMs) * columns).toInt())
        sums[i] += v
        counts[i] += 1
    }
    return (0 until columns).filter { counts[it] > 0 }.map { sums[it] / counts[it] }
}

/** Fewer columns than web's 48: the widget is half a phone wide. */
internal const val CPU_COLUMNS = 24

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
    var usage by remember { mutableStateOf<AciUsage>(AciUsage.Loading) }
    var usageOpen by remember { mutableStateOf(false) }
    var orbMenuOpen by remember { mutableStateOf(false) }
    val usageOn = AciViews.WIDGET_USAGE in views.homeWidgets
    val loadUsage by androidx.compose.runtime.rememberUpdatedState(home?.usageWeek)
    // Only while the widget is on (off by default): no report call otherwise.
    LaunchedEffect(host.signedIn, usageOn) {
        if (!usageOn) return@LaunchedEffect
        val load = loadUsage
        usage = when {
            !host.signedIn -> AciUsage.SignedOut
            load == null -> AciUsage.Unavailable("Usage isn’t available right now.")
            else -> runCatching { load() }.getOrElse { AciUsage.Unavailable("Usage isn’t available right now.") }
        }
    }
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
    // A5 gap a: live key lines for the views whose data lives in other modules. The drawer's Big cards read them too.
    val loadKeyLine by androidx.compose.runtime.rememberUpdatedState(home?.keyLineOf)
    LaunchedEffect(host.signedIn) {
        kotlinx.coroutines.coroutineScope {
            launch { AciKeyLines.loadPhones(host.signedIn) }
            val load = loadKeyLine ?: return@coroutineScope
            AciKeyLines.SHELL_VIEWS.forEach { id ->
                launch {
                    val line = runCatching { load(id) }.getOrNull()
                    AciKeyLines.lines[id] = line ?: AciViews.meta(id).blurb.substringBefore('.')
                }
            }
        }
    }

    fun open(id: String) {
        when (id) {
            "browser" -> AciNav.open(AciTab.Agent)
            "teach" -> AciNav.openTeach()
            "computers", "files" -> AciNav.open(AciTab.Computers)
            "extensions" -> AciNav.open(AciTab.Extensions)
            else -> home?.openView?.invoke(id)
        }
    }

    val shown = views.visible
    val needsCount = if (needsYou?.loaded == true && needsYou.available) needsYou.count else 0
    val status = aciStatusLine(computers, needsCount) + " · ${shown.size} view${if (shown.size == 1) "" else "s"}"

    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("aciHome")) {
        AciDotGrid()
        Column(Modifier.fillMaxSize().statusBarsPadding()) {
            // Header: ☰ · ACI dot-word · capsule (✎ Edit). No layout cycle: the home is widgets and an icon grid (D2-10a).
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                host.menuButton()
                Box(Modifier.padding(start = 10.dp).semantics(mergeDescendants = true) { heading() }) {
                    PixelWordmark(height = 16.dp, suffix = "ACI", wordOnly = true)
                }
                Spacer(Modifier.weight(1f))
                com.allternit.feature.artifacts.HeaderCapsule {
                    com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_pencil_simple, "Edit ACI home", "aciHomeEdit", iconSize = 20) { editing = true }
                }
            }
            LazyVerticalGrid(
                columns = GridCells.Fixed(ICON_COLUMNS),
                modifier = Modifier.weight(1f).fillMaxWidth().testTag("aciHomeGrid"),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 112.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                item(key = "status", span = { GridItemSpan(maxLineSpan) }) {
                    Text(
                        status.uppercase(), color = c.textTertiary, fontSize = 10.5.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
                        maxLines = 2, modifier = Modifier.padding(horizontal = 4.dp, vertical = 2.dp).testTag("aciHomeStatus"),
                    )
                }
                if (views.homeWidgets.isNotEmpty()) item(key = "widgets", span = { GridItemSpan(maxLineSpan) }) {
                    AciHomeWidgets(
                        ids = views.homeWidgets, computers = computers, needsYou = needsYou, nextTask = nextTask, usage = usage,
                        onComputers = { open("computers") }, onInbox = { home?.openInbox?.invoke() }, onAutomation = { open("automation") }, onUsage = { usageOpen = true },
                    )
                }
                if (shown.isEmpty()) item(key = "empty", span = { GridItemSpan(maxLineSpan) }) {
                    Text(
                        "Every view is hidden. Use ✎ Edit to show them again.", color = c.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 32.dp).testTag("aciHomeEmpty"),
                    )
                } else items(shown, key = { VIEW_KEY + it }) { id -> AciHomeIcon(id) { open(id) } }
            }
        }
        // The app's own bottom bar, floating: the mode orb, then the glass dock of pinned views (replaces the address bar).
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, bottom = 12.dp)
                .testTag("aciHomeBottomBar"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (home != null) home.modeOrb { orbMenuOpen = it } else host.composerControls(false) {}
            // The orb's mode menu grows up from the orb over the dock: hide the dock while it is open (iOS does the same).
            if (!orbMenuOpen) AciHomeDock(views.dockPins, onOpen = ::open, modifier = Modifier.weight(1f))
        }
    }
    if (editing) AciHomeEditSheet(onDismiss = { editing = false })
    if (usageOpen) home?.usageSheet?.invoke { usageOpen = false }
}

private const val VIEW_KEY = "view:"
private const val ICON_COLUMNS = 4

/** One icon of the home grid: a rounded neutral tile with the view's icon and its name; a tap opens the view full screen. */
@Composable
private fun AciHomeIcon(id: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val meta = AciViews.meta(id)
    val tile = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxWidth()
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = meta.label }
            .testTag("aciIcon-$id"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier.size(60.dp).clip(tile).background(c.fillNeutral).border(1.dp, c.borderSubtle, tile),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(meta.icon), null, tint = c.textPrimary, modifier = Modifier.size(24.dp)) }
        Text(meta.label, color = c.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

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

/**
 * The two 2x2 glass widgets above the icon grid (iOS ACIHomeWidgets): Computers x/y online and Needs you by default;
 * the first two the user keeps on, in console order (Edit sheet; Usage and Next task are off by default). Each is a square, so one widget stays a square.
 */
@Composable
private fun AciHomeWidgets(
    ids: List<String>,
    computers: AciComputers,
    needsYou: AciNeedsYou?,
    nextTask: AciNextTask,
    usage: AciUsage,
    onComputers: () -> Unit,
    onInbox: () -> Unit,
    onAutomation: () -> Unit,
    onUsage: () -> Unit,
) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        ids.forEach { id ->
            val m = Modifier.weight(1f).aspectRatio(1f)
            when (id) {
                AciViews.WIDGET_COMPUTERS -> ComputersTile(computers, onComputers, m)
                AciViews.WIDGET_NEEDS_YOU -> NeedsYouTile(needsYou, onInbox, m)
                AciViews.WIDGET_USAGE -> UsageTile(usage, onUsage, m)
                else -> NextTaskTile(nextTask, onAutomation, m)
            }
        }
        // One widget on: keep it a 2x2 square, not a full-width bar.
        if (ids.size == 1) Spacer(Modifier.weight(1f))
    }
}

private val TileShape = RoundedCornerShape(22.dp)

@Composable
private fun GlassTile(label: String, onClick: () -> Unit, testTag: String, modifier: Modifier, content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        modifier.glassSurface(TileShape)
            .clickable(role = Role.Button, onClickLabel = "Open $label", onClick = onClick)
            .semantics(mergeDescendants = true) {}
            .padding(16.dp).testTag(testTag),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(label.uppercase(), color = c.textTertiary, fontSize = 10.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace, maxLines = 1)
        content()
    }
}

/** A soft loading bar (static: nothing moves, so reduced motion needs no branch). */
@Composable
private fun Pulse(width: androidx.compose.ui.unit.Dp, height: androidx.compose.ui.unit.Dp) {
    Box(Modifier.padding(top = 4.dp).size(width, height).clip(RoundedCornerShape(6.dp)).background(AllternitTheme.colors.fillNeutral).semantics { contentDescription = "Loading" })
}

@Composable
private fun Sub(text: String, lines: Int) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp, maxLines = lines, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun ComputersTile(s: AciComputers, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    GlassTile("Computers", onClick, "aciWidgetComputers", modifier) {
        when (s) {
            AciComputers.Loading -> { Pulse(70.dp, 30.dp); Pulse(110.dp, 10.dp) }
            is AciComputers.Failed -> Sub(s.message, 3)
            is AciComputers.Ready -> {
                Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("${s.online}", color = c.textPrimary, fontSize = 28.sp, fontWeight = FontWeight.Medium)
                    Text("/${s.total}", color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.padding(bottom = 4.dp))
                    Text("ONLINE", color = c.textTertiary, fontSize = 10.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace, modifier = Modifier.padding(bottom = 6.dp))
                }
                if (s.total == 0) Sub("No computers yet. Add one in Computers.", 3) else {
                    // One dot per computer, online first (the rows are already sorted that way).
                    Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                        repeat(minOf(s.total, 10)) { i ->
                            Box(Modifier.size(8.dp).clip(CircleShape).background(if (i < s.online) com.allternit.core.design.AllternitStatic.StatusSuccess else c.borderStrong))
                        }
                    }
                    s.rows.firstOrNull()?.let { Box(Modifier.padding(top = 2.dp)) { Sub(it, 2) } }
                }
            }
        }
    }
}

@Composable
private fun NeedsYouTile(n: AciNeedsYou?, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    GlassTile("Needs you", onClick, "aciWidgetNeedsYou", modifier) {
        when {
            n == null || !n.loaded -> Pulse(36.dp, 26.dp)
            !n.available -> Sub("Not on this runtime yet.", 2)
            else -> {
                Text("${n.count}", color = c.textPrimary, fontSize = 28.sp, fontWeight = FontWeight.Medium)
                Sub(n.top ?: "Nothing needs you", 1)
            }
        }
    }
}

/** Usage: 7 bars = requests per day; headline = week cost, or the request count when the week cost is 0 (iOS usageTile). */
@Composable
private fun UsageTile(u: AciUsage, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    GlassTile("Usage", onClick, "aciWidgetUsage", modifier) {
        when (u) {
            AciUsage.Loading -> { Pulse(70.dp, 26.dp); Pulse(110.dp, 24.dp) }
            AciUsage.SignedOut -> Sub("Sign in to see your usage.", 3)
            is AciUsage.Unavailable -> Sub(u.message, 3)
            is AciUsage.Ready -> {
                val total = u.requests.sum()
                val showCost = u.costUsd > 0
                Text(
                    if (showCost) String.format(java.util.Locale.US, "$%.2f", u.costUsd) else "$total",
                    color = c.textPrimary, fontSize = 28.sp, fontWeight = FontWeight.Medium, maxLines = 1,
                )
                if (total == 0L) Sub("No requests in the last 7 days.", 2) else {
                    Sub(if (showCost) "Last 7 days" else "request${if (total == 1L) "" else "s"} in 7 days", 1)
                    val peak = maxOf(u.requests.max(), 1L)
                    Row(
                        Modifier.fillMaxWidth().height(34.dp).padding(top = 4.dp).clearAndSetSemantics {},
                        verticalAlignment = Alignment.Bottom,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        u.requests.forEach { n ->
                            Box(
                                Modifier.weight(1f).height(maxOf(3f, 30f * n / peak).dp).clip(RoundedCornerShape(2.dp))
                                    .background(if (n > 0) c.textSecondary else c.fillNeutral),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun NextTaskTile(t: AciNextTask, onClick: () -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    GlassTile("Next task", onClick, "aciWidgetNextTask", modifier) {
        when (t) {
            AciNextTask.Loading -> Pulse(60.dp, 26.dp)
            AciNextTask.SignedOut -> Sub("Sign in to see your tasks.", 2)
            is AciNextTask.Unavailable -> Sub(t.message, 2)
            is AciNextTask.Ready -> if (t.nextWhen == null) Sub("No tasks scheduled", 1) else {
                Text(t.nextWhen, color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                t.nextName?.let { Sub(it, 1) }
            }
        }
    }
}

/**
 * The Computers widget's CPU dot chart (web DotMatrixChart rows=6 height=44): one column of dots per bucket, filled up to
 * the CPU share, the newest three columns in the accent colour. Null = loading (a soft bar), empty = "No CPU samples yet".
 */
@Composable
internal fun AciCpuDots(values: List<Double>?, modifier: Modifier = Modifier, rows: Int = 6) {
    val c = AllternitTheme.colors
    val height = 44.dp
    when {
        values == null -> Box(modifier.fillMaxWidth().height(height).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral).testTag("aciWidgetCpuLoading"))
        values.isEmpty() -> Box(modifier.fillMaxWidth().height(height).testTag("aciWidgetCpuEmpty"), contentAlignment = Alignment.CenterStart) {
            Text("No CPU samples yet", color = c.textTertiary, fontSize = 12.sp)
        }
        else -> {
            val filled = c.textPrimary
            val accent = c.accentPrimary
            val empty = c.borderSubtle
            val latest = values.last().coerceIn(0.0, 100.0).toInt()
            Canvas(
                modifier.fillMaxWidth().height(height)
                    .semantics { contentDescription = "CPU, latest $latest percent" }
                    .testTag("aciWidgetCpu"),
            ) {
                val cols = values.size
                val colStep = size.width / CPU_COLUMNS
                val rowStep = size.height / rows
                val r = minOf(2.dp.toPx(), colStep * 0.32f, rowStep * 0.32f)
                // Right-aligned like web: the newest bucket sits at the right edge.
                val x0 = size.width - cols * colStep
                values.forEachIndexed { i, v ->
                    val on = maxOf(1, Math.round(v.coerceIn(0.0, 100.0) / 100.0 * rows).toInt())
                    val tint = if (i >= cols - minOf(3, cols)) accent else filled
                    for (row in 0 until rows) {
                        drawCircle(
                            if (row < on) tint else empty, radius = r,
                            center = Offset(x0 + colStep * (i + 0.5f), size.height - rowStep * (row + 0.5f)),
                        )
                    }
                }
            }
        }
    }
}
