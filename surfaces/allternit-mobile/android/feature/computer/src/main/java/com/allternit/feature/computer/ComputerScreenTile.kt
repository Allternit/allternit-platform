package com.allternit.feature.computer

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.R as DesignR
import com.allternit.core.rfb.ComputersApi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Computer screens (Shell IA D2-10c; iOS ComputerScreenTile / ACIComputerScreens, PR #3779; web ComputerScreenTile #1691).
 * Online computers show a real still from `GET /api/v1/computers/:id/screenshot`, refreshed every 30 s and only while the
 * tile is on screen and the app is resumed. No still (paired and SSH computers answer 409, an older server 404/501, and
 * [AciAgentClient.screenshot] reports every non-2xx as null): the wallpaper plus the status line, and the tile stops asking.
 * Stopped: a Start button using [ComputersApi.start], never for a saved SSH server. `bootSlot` is where step 12e puts the boot
 * view (the default is "Starting…").
 */
internal const val SCREEN_REFRESH_MS = 30_000L
private const val SCREEN_ASPECT = 16f / 10f
private const val DECK_MAX_WIDTH_DP = 460

/** Running or ready: the console's status words running / online / ready. */
internal val ConsoleComputer.screenRunning: Boolean get() = status.lowercase() in setOf("running", "online", "ready")

/** A saved SSH server (rows the Add a computer sheet saved): it has no Allternit runtime to start and no screen. */
internal val ConsoleComputer.isSavedServer: Boolean get() = group == SAVED_SERVER_GROUP

private sealed interface ScreenStill {
    data object Idle : ScreenStill
    data object Loading : ScreenStill
    data object Ready : ScreenStill
    data class None(val message: String) : ScreenStill
}

private fun ConsoleComputer.screenStatusWord(): String = when (status.lowercase()) {
    "running", "online", "ready" -> "Online"
    "asleep" -> "Asleep"
    "stopped" -> "Stopped"
    "starting", "creating" -> "Starting"
    "error" -> "Error"
    "offline" -> "Offline"
    else -> status.replaceFirstChar { it.uppercase() }
}

@Composable
internal fun ComputerScreenTile(
    computer: ConsoleComputer,
    client: AciAgentClient,
    onOpen: (ConsoleComputer) -> Unit,
    /** Start finished: the list should be read again. */
    onStarted: () -> Unit,
    /** Re-reads the still when the list reloads. */
    reloadKey: Int = 0,
    /** Boot view while a stopped computer starts (12e). null = "Starting…". */
    bootSlot: (@Composable (ConsoleComputer) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var visible by remember { mutableStateOf(false) }
    var resumed by remember { mutableStateOf(true) }
    var still by remember(computer.id) { mutableStateOf<ScreenStill>(ScreenStill.Idle) }
    var image by remember(computer.id) { mutableStateOf<ImageBitmap?>(null) }
    var starting by remember(computer.id) { mutableStateOf(false) }
    var startError by remember(computer.id) { mutableStateOf<String?>(null) }

    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, ev ->
            if (ev == Lifecycle.Event.ON_RESUME) resumed = true
            if (ev == Lifecycle.Event.ON_PAUSE) resumed = false
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }

    val running = computer.screenRunning
    val stopped = computer.status.lowercase() == "stopped"
    val failed = computer.status.lowercase() in setOf("error", "offline")
    // Paired computers are seen live over the mesh (the route answers 409); saved SSH servers have no screen.
    val eligible = running && computer.kind != "paired" && !computer.isSavedServer
    val watching = eligible && visible && resumed
    val canStart = stopped && !computer.isSavedServer
    val statusWord = computer.screenStatusWord()

    LaunchedEffect(eligible) {
        if (!eligible) { image = null; still = ScreenStill.Idle }
    }
    // Asks for a still now, then every 30 s, only while `watching` (the effect restarts when it flips or the list reloads).
    LaunchedEffect(watching, computer.id, reloadKey) {
        if (!watching) return@LaunchedEffect
        if (image == null) still = ScreenStill.Loading
        while (true) {
            val bytes = withContext(Dispatchers.IO) { runCatching { client.screenshot(computer.id) }.getOrNull() }
            val bmp = bytes?.let { b ->
                withContext(Dispatchers.Default) { runCatching { BitmapFactory.decodeByteArray(b, 0, b.size)?.asImageBitmap() }.getOrNull() }
            }
            if (bmp != null) {
                image = bmp
                still = ScreenStill.Ready
            } else if (image == null) {
                still = ScreenStill.None("This computer doesn't share a screen picture.")
                return@LaunchedEffect // nothing to refresh
            }
            delay(SCREEN_REFRESH_MS)
        }
    }

    val line = when {
        !running -> statusWord
        still is ScreenStill.None -> (still as ScreenStill.None).message
        else -> statusWord
    }
    val detail = listOf(computer.os, computer.address ?: computer.provider).filter { it.isNotBlank() }.joinToString(" · ")
    val dot = when {
        running -> AllternitStatic.StatusSuccess
        failed -> AllternitStatic.StatusError
        else -> c.textTertiary
    }
    val shape = RoundedCornerShape(12.dp)

    Column(
        Modifier.fillMaxWidth()
            .onGloballyPositioned { visible = !it.boundsInWindow().isEmpty }
            .testTag("aciScreenTile"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier.fillMaxWidth().aspectRatio(SCREEN_ASPECT).clip(shape)
                .background(Brush.linearGradient(listOf(c.fillNeutral, c.fillNeutral.copy(alpha = 0.55f))))
                .border(1.dp, c.borderSubtle, shape)
                .then(
                    if (running) Modifier.clickable(role = Role.Button, onClickLabel = "Open ${computer.name}") { onOpen(computer) }
                    else Modifier,
                )
                .semantics { contentDescription = if (running) "Open ${computer.name}" else "${computer.name}, $statusWord" },
            contentAlignment = Alignment.Center,
        ) {
            image?.let {
                Image(it, contentDescription = "${computer.name} screen", contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
            }
            if (running && image == null && (still is ScreenStill.Loading || still is ScreenStill.Idle)) {
                CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp, color = c.textSecondary)
            }
            if (!running) {
                Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.55f)), contentAlignment = Alignment.Center) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (canStart) {
                            if (starting) {
                                if (bootSlot != null) bootSlot(computer) else {
                                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                        CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = Color.White)
                                        Text("Starting…", color = Color.White, fontSize = 13.sp)
                                    }
                                }
                            } else {
                                Box(
                                    Modifier.heightIn(min = 44.dp).clip(CircleShape).background(Color.White)
                                        .clickable(role = Role.Button, onClickLabel = "Start ${computer.name}") {
                                            scope.launch {
                                                starting = true
                                                startError = null
                                                when (val r = ComputersApi.start(computer.id)) {
                                                    is ComputersApi.Result.Ok -> { starting = false; onStarted() }
                                                    is ComputersApi.Result.Failed -> { starting = false; startError = r.message }
                                                }
                                            }
                                        }
                                        .padding(horizontal = 18.dp).testTag("aciScreenStart"),
                                    contentAlignment = Alignment.Center,
                                ) { Text("Start", color = Color.Black, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
                            }
                        } else if (failed) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                androidx.compose.material3.Icon(painterResource(DesignR.drawable.ph_warning), null, tint = Color.White, modifier = Modifier.size(14.dp))
                                Text(statusWord, color = Color.White, fontSize = 13.sp)
                            }
                        } else {
                            Text(if (stopped) statusWord else "$statusWord…", color = Color.White, fontSize = 13.sp)
                        }
                        startError?.let {
                            Text(it, color = Color.White.copy(alpha = 0.85f), fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 10.dp))
                        }
                    }
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(dot))
            Text(computer.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        }
        Text(if (detail.isEmpty()) line else "$line · $detail", color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

private sealed interface ScreensPhase {
    data object Loading : ScreensPhase
    data object Unavailable : ScreensPhase
    data class Failed(val message: String) : ScreensPhase
    data class Ready(val rows: List<ConsoleComputer>) : ScreensPhase
}

/**
 * Grid and Deck of [ComputerScreenTile] plus the dashed "Add a computer" tile (opens the existing Add a computer sheet through
 * [onAdd]). Real data only: the console list plus the saved SSH servers, the same rows List shows. Tapping a tile opens the
 * console detail, as a List row does.
 */
@Composable
internal fun AciComputerScreens(
    deck: Boolean,
    client: AciAgentClient,
    restorePoints: (@Composable (onDone: () -> Unit) -> Unit)?,
    savedServers: (suspend () -> List<ConsoleComputer>)?,
    /** Bump to re-read (the Add sheet saved a host). */
    reloadKey: Int,
    /** Search text and Status filter from the pane header. */
    filter: (ConsoleComputer) -> Boolean,
    isFiltering: Boolean,
    onAdd: () -> Unit,
) {
    val c = AllternitTheme.colors
    var phase by remember { mutableStateOf<ScreensPhase>(ScreensPhase.Loading) }
    var attempt by remember { mutableIntStateOf(0) }
    var saved by remember { mutableStateOf<List<ConsoleComputer>>(emptyList()) }
    var selected by remember { mutableStateOf<ConsoleComputer?>(null) }
    LaunchedEffect(attempt, reloadKey) {
        // A re-read keeps the tiles on screen instead of flashing the loading state.
        if (phase !is ScreensPhase.Ready) phase = ScreensPhase.Loading
        phase = when (val r = AciApi.console()) {
            is AciApi.Result.Ok -> ScreensPhase.Ready(r.value)
            is AciApi.Result.Failed -> if (r.message == CONSOLE_UNAVAILABLE) ScreensPhase.Unavailable else ScreensPhase.Failed(r.message)
        }
    }
    LaunchedEffect(attempt, reloadKey) {
        val load = savedServers ?: return@LaunchedEffect
        saved = runCatching { load() }.getOrDefault(emptyList())
    }
    selected?.let { AciConsoleDetail(it, restorePoints, onChanged = { attempt++ }) { selected = null } }

    @Composable
    fun tile(row: ConsoleComputer) = ComputerScreenTile(row, client, onOpen = { selected = it }, onStarted = { attempt++ }, reloadKey = attempt + reloadKey)

    @Composable
    fun addTile() {
        val dash = c.borderSubtle
        Box(
            Modifier.fillMaxWidth().aspectRatio(SCREEN_ASPECT)
                .drawBehind {
                    drawRoundRect(
                        color = dash, cornerRadius = CornerRadius(12.dp.toPx()),
                        style = Stroke(width = 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 8f))),
                    )
                }
                .clip(RoundedCornerShape(12.dp))
                .clickable(role = Role.Button, onClickLabel = "Add a computer") { onAdd() }
                .testTag("aciScreenAdd"),
            contentAlignment = Alignment.Center,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                androidx.compose.material3.Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                Text("Add a computer", color = c.textSecondary, fontSize = 14.sp)
            }
        }
    }

    Column(Modifier.fillMaxWidth().padding(top = 8.dp).testTag("aciComputerScreens"), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        when (val p = phase) {
            ScreensPhase.Loading -> repeat(if (deck) 2 else 3) {
                Box(
                    Modifier.fillMaxWidth().then(if (deck) Modifier.widthIn(max = DECK_MAX_WIDTH_DP.dp) else Modifier).aspectRatio(SCREEN_ASPECT)
                        .clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                        .semantics { contentDescription = "Loading computers" },
                )
            }
            ScreensPhase.Unavailable -> ScreensNote(CONSOLE_UNAVAILABLE)
            is ScreensPhase.Failed -> Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ScreensNote(p.message)
                AciPillButton("Try again", "aciScreensRetry") { attempt++ }
            }
            is ScreensPhase.Ready -> {
                val rows = mergeSavedServers(p.rows, saved)
                val shown = rows.filter(filter)
                when {
                    rows.isEmpty() -> {
                        EmptyBox("No computers yet", "Add one and it shows its screen here.", art = EmptyArtKind.ConnectScene)
                        addTile()
                    }
                    shown.isEmpty() && isFiltering -> ScreensNote("No matching computers")
                    deck -> {
                        shown.forEach { row ->
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
                                Box(Modifier.widthIn(max = DECK_MAX_WIDTH_DP.dp)) { tile(row) }
                            }
                        }
                        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
                            Box(Modifier.widthIn(max = DECK_MAX_WIDTH_DP.dp)) { addTile() }
                        }
                    }
                    else -> (shown + listOf<ConsoleComputer?>(null)).chunked(2).forEach { pair ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Top) {
                            pair.forEach { row ->
                                Box(Modifier.weight(1f)) { if (row != null) tile(row) else addTile() }
                            }
                            if (pair.size == 1) Spacer(Modifier.weight(1f))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ScreensNote(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp))
}

/** A computer Spotlight can open (the Android search overlay's Computers group). */
data class SpotlightComputer(val id: String, val name: String, val status: String)

/** The console list for Spotlight; empty on any failure (search still covers the rest). Saved SSH servers are left out: they have no console page. */
suspend fun spotlightComputers(): List<SpotlightComputer> =
    when (val r = AciApi.console()) {
        is AciApi.Result.Ok -> r.value.map { SpotlightComputer(it.id, it.name, it.status) }
        is AciApi.Result.Failed -> emptyList()
    }
