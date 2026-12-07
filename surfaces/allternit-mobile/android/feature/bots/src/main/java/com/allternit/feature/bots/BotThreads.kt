package com.allternit.feature.bots

import com.allternit.core.design.AllternitSerif
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.dockDescription
import com.allternit.core.design.rememberDockSourceLazyListState
import com.allternit.core.design.Haptics
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibrarySearchField
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import com.allternit.core.design.R as DesignR

@Composable
internal fun groupColor(g: BotThreadGroup) = when (g) {
    BotThreadGroup.Waiting -> AllternitStatic.StatusWarning
    BotThreadGroup.Review -> AllternitStatic.StatusInfo
    BotThreadGroup.Working -> AllternitStatic.StatusSuccess
    BotThreadGroup.Queued -> AllternitStatic.StatusInfo
    BotThreadGroup.Idle, BotThreadGroup.Resolved -> AllternitTheme.colors.textTertiary
}

internal fun waitingLine(n: Int) = when (n) {
    0 -> "Nothing is waiting on you."
    1 -> "1 thread is waiting on you."
    else -> "$n threads are waiting on you."
}

/**
 * The threads overview (iOS BotThreadsOverview): the title and the waiting line, search and the
 * layout switch, then the open threads (not resolved, not the main chat) as cards. Polls every 15 s.
 */
@Composable
internal fun BotThreadsOverview(store: BotModeStore, botId: String?, title: String = "Threads", modifier: Modifier = Modifier, showTitle: Boolean = true, frame: BotFrameState? = null, onOpen: (BotThread) -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var localSearching by remember { mutableStateOf(false) }
    var localQuery by remember { mutableStateOf("") }
    var localLayout by remember { mutableStateOf(threadsLayout(context)) }
    // In the bot chat's Threads/Tasks frame the header owns search, filter and layout ([frame]); elsewhere the list does.
    val searching = frame?.searching ?: localSearching
    val query = frame?.query ?: localQuery
    val layout = frame?.layout ?: localLayout
    val statusFilter = frame?.status
    LaunchedEffect(Unit) {
        while (true) {
            store.refreshThreads()
            delay(15_000)
        }
    }
    val all = botId?.let { id -> store.threads.filter { it.botId == id } } ?: store.threads
    val needle = query.trim().lowercase()
    val cards = all.filter { !it.incognito && it.group != "resolved" && !it.isMainChat }
        .filter { statusFilter == null || it.group == statusFilter }
        .filter { needle.isEmpty() || it.displayTitle.lowercase().contains(needle) }
        .sortedWith(BotThread.order)
    val waiting = botId?.let { store.waitingCount(it) } ?: store.waitingCount

    LazyColumn(modifier.fillMaxWidth().testTag("botThreadsOverview"), state = rememberDockSourceLazyListState(), contentPadding = androidx.compose.foundation.layout.PaddingValues(top = if (frame != null && !searching) 48.dp else 0.dp, bottom = 24.dp)) {
        if (frame != null) {
            // The dock title (THREADS) and the waiting line are drawn by the header; the capsule rests on the title row.
            if (!searching) item(key = "frameRow") { BotFrameRestRow(frame, tasks = false) }
        } else item {
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 8.dp), verticalAlignment = Alignment.Bottom) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    if (showTitle) Text(title, color = c.textPrimary, fontSize = 26.sp, fontFamily = AllternitSerif)
                    Text(waitingLine(waiting), color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("botThreadsWaiting"))
                }
                LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search threads", "botThreadsSearch") { localSearching = !localSearching }
                com.allternit.feature.artifacts.LayoutCycleButton(RosterLayout.entries, layout, { it.label }, tag = "botThreadsLayoutCycle", onPick = {
                    localLayout = it
                    context.getSharedPreferences("allternit_bots", android.content.Context.MODE_PRIVATE).edit().putString("bot-threads", it.raw).apply()
                })
            }
        }
        if (frame == null && (searching || query.isNotEmpty())) item { LibrarySearchField(query, "Search threads", "botThreadsSearchField", Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) { localQuery = it } }
        if (cards.isEmpty()) item {
            val err = store.threadsError
            if (isNoComputerMessage(err) && !store.isLoadingThreads) {
                // N10: no computer is an empty list plus one quiet line, never a blocking state.
                androidx.compose.foundation.layout.Column {
                    ListState(false, null, true, "", "No open threads. Start one from the composer.", art = com.allternit.core.design.EmptyArtKind.Envelope) {}
                    ConnectComputerRow()
                }
            } else if (err != null && !store.isLoadingThreads) ListState(false, err, true, "Couldn't load threads", "") { scope.launch { store.refreshThreads() } }
            else if (store.isLoadingThreads) Text("Loading threads…", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 24.dp))
            else ListState(false, null, true, "", "No open threads. Start one from the composer.", art = com.allternit.core.design.EmptyArtKind.Envelope) {}
        } else if (layout == RosterLayout.List) items(cards, key = { it.id }) { t ->
            BotThreadCard(t, store, showsBot = botId == null, compact = true) { onOpen(t) }
        } else if (layout == RosterLayout.Deck) item(key = "threadsDeck") {
            BotDeckRow(cards.size, "botThreadsDeck") { i, m -> BotThreadCard(cards[i], store, showsBot = botId == null, compact = false, modifier = m) { onOpen(cards[i]) } }
        } else items(cards.chunked(2), key = { it.first().id }) { pair ->
            Row(Modifier.padding(horizontal = 16.dp, vertical = 5.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                pair.forEach { t -> Box(Modifier.weight(1f)) { BotThreadCard(t, store, showsBot = botId == null, compact = false) { onOpen(t) } } }
                if (pair.size == 1) Box(Modifier.weight(1f))
            }
        }
    }
}

private fun threadsLayout(context: android.content.Context): RosterLayout {
    val raw = context.getSharedPreferences("allternit_bots", android.content.Context.MODE_PRIVATE).getString("bot-threads", "list")
    return RosterLayout.entries.firstOrNull { it.raw == raw } ?: RosterLayout.List
}

/** One thread card (iOS OverviewCards item): status, title, the bot, the status line, the time and progress. */
@Composable
private fun BotThreadCard(t: BotThread, store: BotModeStore, showsBot: Boolean, compact: Boolean, modifier: Modifier = Modifier, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val g = BotThreadGroup.of(t.group)
    val status = when (g) {
        BotThreadGroup.Waiting, BotThreadGroup.Working -> g.title
        BotThreadGroup.Queued -> "Queued"
        else -> null
    }
    if (compact) {
        val bot = store.bot(t.botId)
        com.allternit.core.design.QuietSessionRow(
            title = t.displayTitle,
            time = botTimeRelative(t.lastActivityAt),
            testTag = "botThread${t.id}",
            onClick = onOpen,
            leading = {
                if (showsBot && bot != null) BotStatusAvatar(bot, 22.dp, working = g == BotThreadGroup.Working, waiting = g == BotThreadGroup.Waiting)
                else Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) { Dot(groupColor(g)) }
            },
            status = { if (status != null) Text(status, color = groupColor(g), fontSize = 12.sp, fontWeight = FontWeight.Medium) },
        )
        return
    }
    Column(
        modifier.padding(horizontal = if (compact) 16.dp else 0.dp, vertical = if (compact) 5.dp else 0.dp).fillMaxWidth()
            .clip(RoundedCornerShape(14.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(14.dp))
            .testTag("botThread${t.id}")
            .clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onOpen() }
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val bot = store.bot(t.botId)
            if (showsBot && bot != null) BotStatusAvatar(bot, 22.dp, working = g == BotThreadGroup.Working, waiting = g == BotThreadGroup.Waiting) else Dot(groupColor(g))
            if (status != null) Text(status, color = groupColor(g), fontSize = 12.sp, fontWeight = FontWeight.Medium)
            if (showsBot && bot != null) com.allternit.core.design.BotNameText(bot.displayName, color = c.textTertiary, fontSize = 12.sp, maxLines = 1)
            androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
            Text(botTimeRelative(t.lastActivityAt), color = c.textTertiary, fontSize = 11.5.sp)
        }
        Text(t.displayTitle, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        t.statusLine?.takeIf { it.isNotEmpty() }?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis) }
        t.progressLabel?.let { ProgressRing(t, it) }
    }
}

/**
 * The shared overview Deck (core/design OverviewCardSizes, the one AciHome and the Sessions overview use): one tall
 * card per item in a sideways row, w = min(screen - 64, 320), h = w x 1.2. [card] draws item i inside the given size.
 */
@Composable
private fun BotDeckRow(count: Int, tag: String, card: @Composable (Int, Modifier) -> Unit) {
    val screenW = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp
    val w = com.allternit.core.design.OverviewCardSizes.deckWidth(screenW)
    val h = com.allternit.core.design.OverviewCardSizes.deckHeight(w)
    androidx.compose.foundation.lazy.LazyRow(
        Modifier.fillMaxWidth().testTag(tag),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 24.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        items(count) { i -> card(i, Modifier.width(w.dp).height(h.dp)) }
    }
}

@Composable
private fun ProgressRing(t: BotThread, label: String) {
    val c = AllternitTheme.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        val track = c.fillNeutral
        val ink = c.textPrimary
        val frac = t.progress[0].toFloat() / maxOf(t.progress[1], 1)
        Canvas(Modifier.size(12.dp).rotate(-90f)) {
            drawArc(track, 0f, 360f, false, style = Stroke(2.dp.toPx()), size = Size(size.width, size.height))
            drawArc(ink, 0f, 360f * frac, false, style = Stroke(2.dp.toPx()))
        }
        Text(label, color = c.textSecondary, fontSize = 11.5.sp)
    }
}

/** The lock on an approval edge turns into a check once the step it waits on is approved. */
internal fun approvalEdgeApproved(dep: BotThread) = !dep.needsApproval && dep.approvedRevision != null

/** "Waits for <step>" lines (approval edges carry a lock that turns into a check when approved). */
@Composable
internal fun WaitsLines(t: BotThread, all: List<BotThread>, modifier: Modifier = Modifier) {
    if (t.dependsOn.isEmpty()) return
    val c = AllternitTheme.colors
    val still = com.allternit.core.design.rememberReducedMotion()
    Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        t.dependsOn.forEach { id ->
            val dep = all.firstOrNull { it.id == id }
            val title = dep?.displayTitle?.ifEmpty { null } ?: "another step"
            val approval = t.dependencyConditions[id] == "approval"
            val approved = dep != null && approvalEdgeApproved(dep)
            Row(Modifier.testTag("botWaits${t.id}_$id"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (approval) androidx.compose.animation.Crossfade(approved, animationSpec = androidx.compose.animation.core.tween(if (still) 120 else 240), label = "edgeLock") { ok ->
                    Icon(
                        painterResource(if (ok) DesignR.drawable.ph_check else DesignR.drawable.ph_lock), if (ok) "Approved" else "Needs approval",
                        tint = if (ok) AllternitStatic.StatusSuccess else c.textTertiary, modifier = Modifier.size(12.dp),
                    )
                }
                Text(
                    "Waits for $title" + if (approval && !approved) " (once you approve it)" else "",
                    color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** Approve (short result) or Review (document result) on a step that is waiting on you. */
@Composable
internal fun StepInlineActions(t: BotThread, onReview: () -> Unit, onChanged: (() -> Unit)?, modifier: Modifier = Modifier, tagPrefix: String = "botThread") {
    if (!t.needsApproval) return
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var busy by remember(t.id, t.resultRevision) { mutableStateOf(false) }
    var note by remember(t.id, t.resultRevision) { mutableStateOf<String?>(null) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (t.resultKind == "document") Pill("Review", "${tagPrefix}Review${t.id}") { onReview() }
        else Pill(if (busy) "Approving…" else "Approve", "${tagPrefix}Approve${t.id}", primary = true, enabled = !busy, busy = busy) {
            busy = true; note = null
            scope.launch {
                when (com.allternit.feature.artifacts.ThreadApprovalClient.approve(t.id, t.resultRevision)) {
                    com.allternit.feature.artifacts.ApproveOutcome.Approved -> onChanged?.invoke()
                    com.allternit.feature.artifacts.ApproveOutcome.Stale -> { note = "This result changed. Check the latest and approve again."; onChanged?.invoke() }
                    com.allternit.feature.artifacts.ApproveOutcome.SignInRequired -> note = "Sign in as the project owner to approve."
                    com.allternit.feature.artifacts.ApproveOutcome.Forbidden -> note = "Only the owner can approve this step."
                    com.allternit.feature.artifacts.ApproveOutcome.Failed -> note = "Couldn't approve. Check your connection and try again."
                }
                busy = false
            }
        }
        note?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
    }
}

/** "Pull request 123, merged, checks passing" for TalkBack (iOS BotThreadRow.prLabel). */
internal fun prLabel(pr: com.allternit.feature.projects.ThreadPrRef): String =
    listOfNotNull("Pull request ${pr.number}", pr.state?.takeIf { it.isNotEmpty() }, pr.checks?.takeIf { it.isNotEmpty() && it != "none" }?.let { "checks $it" }).joinToString(", ")

/** The PR mark ("#123") and the file count ("N files") on a thread row (iOS BotThreadRow). */
@Composable
internal fun ThreadMarks(t: BotThread) {
    val c = AllternitTheme.colors
    val pr = t.prs?.firstOrNull()
    val files = t.artifactCount?.takeIf { it > 0 }
    if (pr == null && files == null) return
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (pr != null) Row(
            Modifier.semantics(mergeDescendants = true) { contentDescription = prLabel(pr) }.testTag("botThreadPr${t.id}"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_git_fork), null, tint = c.textTertiary, modifier = Modifier.size(11.dp))
            Text("#${pr.number}", color = c.textTertiary, fontSize = 11.sp)
        }
        if (files != null) Text(if (files == 1) "1 file" else "$files files", color = c.textTertiary, fontSize = 11.sp, modifier = Modifier.testTag("botThreadFiles${t.id}"))
    }
}

/**
 * A grouped list row (iOS BotThreadRow): face (with a working or waiting badge) or dot, TASK tag, title,
 * time; when the step waits on others, "Waits for" lines; when its result needs you, Approve or Review.
 */
@Composable
internal fun BotThreadRow(t: BotThread, store: BotModeStore, showsBot: Boolean, allThreads: List<BotThread> = emptyList(), onChanged: (() -> Unit)? = null, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val g = BotThreadGroup.of(t.group)
    val bot = store.bot(t.botId)
    val pool = allThreads.ifEmpty { store.threads }
    Column(Modifier.fillMaxWidth()) {
        com.allternit.core.design.QuietSessionRow(
            title = t.displayTitle,
            time = botTimeRelative(t.lastActivityAt),
            testTag = "botThreadRow${t.id}",
            onClick = onOpen,
            leading = {
                if (showsBot && bot != null) BotStatusAvatar(bot, 22.dp, working = g == BotThreadGroup.Working, waiting = g == BotThreadGroup.Waiting || t.needsApproval)
                else Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) { Dot(groupColor(g)) }
            },
            status = {
                if (t.kind == "task") Text("TASK", color = c.textTertiary, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.6.sp)
                ThreadMarks(t)
            },
        )
        if (t.dependsOn.isNotEmpty() || t.needsApproval) Column(Modifier.padding(start = 52.dp, end = 16.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            WaitsLines(t, pool)
            StepInlineActions(t, onReview = onOpen, onChanged = onChanged)
        }
    }
}

/**
 * Grouped threads with folding sections (iOS BotThreadsPanel): Waiting on you, Ready for review, Working, Queued,
 * Idle, Resolved (folded by default, with Reopen when the caller can).
 */
@Composable
internal fun BotThreadsPanel(store: BotModeStore, threads: List<BotThread>, botId: String?, greeting: String?, onOpen: (BotThread) -> Unit, onReopen: ((BotThread) -> Unit)? = null, onChanged: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    var collapsed by remember { mutableStateOf(setOf("resolved")) }
    val rows = threads.filter { !it.incognito }.sortedWith(BotThread.order)
    Column(Modifier.fillMaxWidth()) {
        if (greeting != null) Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) {
            Text(greeting, color = c.textPrimary, fontSize = 22.sp, fontFamily = AllternitSerif)
            Text(waitingLine(rows.count { it.group == "waiting" }), color = c.textSecondary, fontSize = 13.sp)
        }
        if (rows.isEmpty()) Column(Modifier.fillMaxWidth().padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            com.allternit.core.design.EmptyArt(com.allternit.core.design.EmptyArtKind.Envelope)
            Text("No threads yet. Start one from the composer.", color = c.textSecondary, fontSize = 14.sp)
        }
        val grouped = rows.groupBy { it.listGroup }
        BotThreadGroup.entries.forEach { g ->
            val items = grouped[g.raw].orEmpty()
            if (items.isEmpty()) return@forEach
            val folded = g.raw in collapsed
            Row(
                Modifier.fillMaxWidth().clickable { collapsed = if (folded) collapsed - g.raw else collapsed + g.raw }
                    .semantics { stateDescription = if (folded) "Collapsed" else "Expanded" }.testTag("botThreadsGroup${g.raw}")
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_down), null, tint = c.textTertiary, modifier = Modifier.size(12.dp).rotate(if (folded) -90f else 0f))
                Text(g.title, color = groupColor(g), fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                Text("${items.size}", color = c.textTertiary, fontSize = 12.sp)
            }
            if (!folded) items.forEach { t ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) { BotThreadRow(t, store, botId == null, allThreads = threads, onChanged = onChanged) { onOpen(t) } }
                    if (g == BotThreadGroup.Resolved && onReopen != null) Pill("Reopen", "botThreadReopen${t.id}") { onReopen(t) }
                }
            }
        }
    }
}

/** The bot's plans as task groups (iOS BotThreadTasksView): each thread with steps, foldable, the open one first. */
@Composable
internal fun BotThreadTasks(store: BotModeStore, bot: BotRecord, currentSessionId: String?, showTitle: Boolean = true, frame: BotFrameState? = null, onOpen: (BotThread) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var folded by remember { mutableStateOf(emptySet<String>()) }
    LaunchedEffect(Unit) { store.refreshThreads() }
    val needle = frame?.query?.trim()?.lowercase().orEmpty()
    val statusFilter = frame?.status
    // The frame's Layout button: List shows every task's steps, Grid folds them to one line each.
    val compact = frame?.layout == RosterLayout.Grid
    val rows = store.threads.filter { it.botId == bot.id && !it.incognito && it.group != "resolved" && it.todo.isNotEmpty() }
        .filter { statusFilter == null || it.group == statusFilter }
        .filter { needle.isEmpty() || it.displayTitle.lowercase().contains(needle) }
        .sortedWith(compareByDescending<BotThread> { it.currentSessionId != null && it.currentSessionId == currentSessionId }.then(BotThread.order))
    LazyColumn(Modifier.fillMaxSize().testTag("botTasks"), state = rememberDockSourceLazyListState(), contentPadding = androidx.compose.foundation.layout.PaddingValues(top = if (frame != null && !frame.searching) 48.dp else 0.dp, bottom = 24.dp)) {
        // Same title spot and count line as Threads (UI feedback 11-25 C2).
        if (frame != null) {
            if (!frame.searching) item(key = "frameRow") { BotFrameRestRow(frame, tasks = true) }
        } else item {
            Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 8.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                if (showTitle) Text("Tasks", color = c.textPrimary, fontSize = 26.sp, fontFamily = AllternitSerif)
                Text(waitingLine(store.waitingCount(bot.id)), color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("botTasksWaiting"))
            }
        }
        if (rows.isEmpty()) item {
            ListState(store.isLoadingThreads, store.threadsError, true, "Couldn't load tasks", "No tasks yet. When ${bot.displayName} plans work in a thread, its steps show here.", com.allternit.core.design.EmptyArtKind.Bell) { scope.launch { store.refreshThreads() } }
        }
        if (frame?.layout == RosterLayout.Deck && rows.isNotEmpty()) item(key = "tasksDeck") {
            BotDeckRow(rows.size, "botTasksDeck") { i, m -> BotTaskDeckCard(rows[i], m) { onOpen(rows[i]) } }
        } else if (frame?.layout != RosterLayout.Deck) items(rows, key = { it.id }) { t ->
            val done = t.todo.count { it.second == "done" }
            val isFolded = (t.id in folded) != compact
            val g = BotThreadGroup.of(t.group)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 5.dp).fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(14.dp))) {
                Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    LibraryIconButton(com.allternit.core.design.R.drawable.ph_caret_down, if (isFolded) "Show steps" else "Hide steps", "botTaskFold${t.id}", iconSize = 12) {
                        folded = if (isFolded) folded - t.id else folded + t.id
                    }
                    Row(Modifier.weight(1f).clickable { onOpen(t) }.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Dot(groupColor(g), 7.dp)
                        Text(t.displayTitle, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text("$done/${t.todo.size}", color = c.textSecondary, fontSize = 12.sp)
                        Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
                    }
                }
                if (!isFolded) t.todo.forEach { (text, state) ->
                    Row(Modifier.fillMaxWidth().clickable { onOpen(t) }.padding(start = 44.dp, end = 12.dp, top = 4.dp, bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val (icon, tint) = when (state) {
                            "done" -> DesignR.drawable.ph_check_circle_fill to AllternitStatic.StatusSuccess
                            "active" -> com.allternit.core.design.R.drawable.ph_clock to AllternitStatic.StatusInfo
                            else -> com.allternit.core.design.R.drawable.ph_x to c.textTertiary
                        }
                        if (state == "pending" || (state != "done" && state != "active")) Box(Modifier.size(14.dp).border(1.5.dp, tint, androidx.compose.foundation.shape.CircleShape))
                        else Icon(painterResource(icon), null, tint = tint, modifier = Modifier.size(14.dp))
                        Text(text, color = if (state == "done") c.textTertiary else c.textPrimary, fontSize = 13.5.sp)
                    }
                }
            }
        }
    }
}

/** A Tasks deck card: the thread, its progress and its steps (done ones struck back), in the shared deck size. */
@Composable
private fun BotTaskDeckCard(t: BotThread, modifier: Modifier, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val done = t.todo.count { it.second == "done" }
    val g = BotThreadGroup.of(t.group)
    Column(
        modifier.clip(RoundedCornerShape(14.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(14.dp))
            .testTag("botTaskDeck${t.id}")
            .clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onOpen() }
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Dot(groupColor(g), 7.dp)
            Text(t.displayTitle, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Text("$done/${t.todo.size}", color = c.textSecondary, fontSize = 12.sp)
        }
        t.todo.take(8).forEach { (text, state) ->
            Text(
                (if (state == "done") "\u2713 " else "\u2022 ") + text,
                color = if (state == "done") c.textTertiary else c.textPrimary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * What the bot chat's Threads and Tasks frame shares between its header and its list: search, the status filter and
 * the layout. One object for both tabs; the chat clears search and filter when the tab changes.
 */
@androidx.compose.runtime.Stable
internal class BotFrameState(layout: RosterLayout) {
    var searching by mutableStateOf(false)
    var query by mutableStateOf("")
    var layout by mutableStateOf(layout)
    /** A [BotThreadGroup.raw] to show, or null for all. */
    var status by mutableStateOf<String?>(null)
    var filterOpen by mutableStateOf(false)
    fun closeSearch() { query = ""; searching = false }
    fun reset() { closeSearch(); status = null; filterOpen = false }
}

@Composable
internal fun rememberBotFrameState(): BotFrameState {
    val context = LocalContext.current
    return remember { BotFrameState(threadsLayout(context)) }
}

/** The Search · Filter · Layout icons (iOS's frame capsule; no New, the control above the composer does that); the caller puts them in a [com.allternit.feature.artifacts.HeaderCapsule]. */
@Composable
private fun BotFrameIcons(frame: BotFrameState, tasks: Boolean) {
    val context = LocalContext.current
    val noun = if (tasks) "tasks" else "threads"
    val tag = if (tasks) "botTasks" else "botThreads"
    LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search $noun", "${tag}Search") { frame.searching = true }
    com.allternit.feature.artifacts.LibraryFilterMenu(
        open = frame.filterOpen, onOpenChange = { frame.filterOpen = it }, label = "Filter $noun", testTag = "${tag}Filter", dot = frame.status != null,
    ) {
        com.allternit.feature.artifacts.LibraryFilterTitle("Status")
        com.allternit.feature.artifacts.LibraryFilterRow("All", DesignR.drawable.ph_list_bullets, frame.status == null, "${tag}FilterAll") { frame.status = null }
        listOf(BotThreadGroup.Waiting to DesignR.drawable.ph_bell, BotThreadGroup.Working to DesignR.drawable.ph_clock, BotThreadGroup.Queued to DesignR.drawable.ph_hourglass).forEach { (g, icon) ->
            com.allternit.feature.artifacts.LibraryFilterRow(g.title, icon, frame.status == g.raw, "${tag}Filter${g.raw}") { frame.status = g.raw }
        }
    }
    com.allternit.feature.artifacts.LayoutCycleButton(
        RosterLayout.entries, frame.layout, { it.label },
        tag = "${tag}LayoutCycle", onPick = {
            frame.layout = it
            context.getSharedPreferences("allternit_bots", android.content.Context.MODE_PRIVATE).edit().putString("bot-threads", it.raw).apply()
        },
    )
}

/** The capsule on the resting title row; it fades and drifts with the page like the description and is gone by the time the bar's capsule takes over. */
@Composable
private fun BotFrameRestRow(frame: BotFrameState, tasks: Boolean) {
    val scroll = com.allternit.core.design.LocalDockOffset.current
    val visible by remember(scroll) { androidx.compose.runtime.derivedStateOf { (scroll?.invoke() ?: 0f) < com.allternit.core.design.DockSpec.DOCK / 2f } }
    Box(
        Modifier.fillMaxWidth().heightIn(min = 84.dp).padding(end = 10.dp)
            .then(if (scroll != null) Modifier.dockDescription(scroll) else Modifier),
    ) {
        if (visible) com.allternit.feature.artifacts.HeaderCapsule(Modifier.align(Alignment.TopEnd).offset(y = (-6).dp)) { BotFrameIcons(frame, tasks) }
    }
}

/**
 * The header of the bot chat's Threads and Tasks tabs (iOS bot chat, panel C of the frame mockup), built on the shared
 * docking header. At rest: ‹ · bot pill · ⋯, the dot-word title with the waiting line under it and the capsule on the
 * title row. Scrolled: ‹ · small bot avatar · the title docked · the capsule.
 */
@Composable
internal fun BotFrameHeader(
    bot: BotRecord, tasks: Boolean, frame: BotFrameState, waiting: Int,
    onBack: () -> Unit, botPill: @Composable () -> Unit, more: @Composable () -> Unit,
) {
    val tag = if (tasks) "botTasks" else "botThreads"
    if (frame.searching) {
        com.allternit.feature.artifacts.LibraryTopSearch(true, frame.query, if (tasks) "Search tasks" else "Search threads", "${tag}SearchField", onCancel = { frame.closeSearch() }) { frame.query = it }
        return
    }
    val offset = com.allternit.core.design.LocalDockOffset.current
    val docked by remember(offset) { androidx.compose.runtime.derivedStateOf { (offset?.invoke() ?: 0f) >= com.allternit.core.design.DockSpec.DOCK / 2f } }
    com.allternit.feature.artifacts.LibraryHeader(
        title = if (tasks) "Tasks" else "Threads",
        subtitle = waitingLine(waiting),
        onBack = onBack, backTag = "botsBack",
        leading = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                com.allternit.feature.artifacts.PhoneBackButton("botsBack", onBack)
                // The small avatar fades in as the title docks; its slot is always there so the title's start never moves.
                Box(Modifier.padding(start = 8.dp).size(26.dp).graphicsLayer {
                    val t = (offset?.invoke() ?: 0f) / com.allternit.core.design.DockSpec.DOCK
                    alpha = ((t - 0.45f) / 0.4f).coerceIn(0f, 1f)
                }) { BotAvatar(bot, 26.dp) }
            }
        },
        centerContent = if (docked) null else botPill,
        trailing = { if (docked) BotFrameIcons(frame, tasks) else more() },
    )
}

private enum class SessionPill(val label: String) { All("All bots"), Unread("Unread"), Running("Running") }

/**
 * The bot sessions view (SPEC batch 2 section 2): what the Sessions icon on Bots home opens. ‹ back on the left,
 * the capsule Search · Filter · View, and one pill row (All bots, Unread, Running) with the sliding highlight.
 * Search drops in at the top in place of the bar; every filter row closes its menu.
 */
@Composable
internal fun BotSessionsView(store: BotModeStore, nav: BotNavigator, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var layout by remember { mutableStateOf(threadsLayout(context)) }
    var pill by remember { mutableStateOf(SessionPill.All) }
    var botFilter by remember { mutableStateOf<String?>(null) }
    var filterOpen by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        while (true) {
            store.refreshThreads()
            delay(15_000)
        }
    }
    val needle = query.trim().lowercase()
    val cards = store.threads.filter { !it.incognito && it.group != "resolved" && !it.isMainChat }
        .filter { botFilter == null || it.botId == botFilter }
        .filter {
            when (pill) {
                SessionPill.All -> true
                SessionPill.Unread -> it.group == "waiting"
                SessionPill.Running -> it.group == "working"
            }
        }
        .filter { needle.isEmpty() || it.displayTitle.lowercase().contains(needle) }
        .sortedWith(BotThread.order)
    // N7: one header (‹ + Search · Filter · View) and the block title BOT SESSIONS under it, docking between ‹ and the
    // capsule as the list scrolls (the same docking title as Projects and Artifacts).
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    com.allternit.core.design.ProvideDockScroll(listState) {
    Column(modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("botSessionsView")) {
        if (searching) com.allternit.feature.artifacts.LibraryTopSearch(true, query, "Search sessions", "botSessionsSearchField", onCancel = { query = ""; searching = false }) { query = it }
        else com.allternit.feature.artifacts.LibraryHeader(
            title = "Bot sessions", onBack = nav::back, backTag = "botsBack", glass = true,
            trailing = {
                LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search sessions", "botSessionsSearch") { searching = true }
                com.allternit.feature.artifacts.LibraryFilterMenu(
                    open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter sessions", testTag = "botSessionsFilter", dot = botFilter != null,
                ) {
                    com.allternit.feature.artifacts.LibraryFilterTitle("Bot")
                    com.allternit.feature.artifacts.LibraryFilterRow("All bots", DesignR.drawable.ph_users_three, botFilter == null, "botSessionsBotAll") { botFilter = null }
                    store.bots.forEach { b ->
                        com.allternit.feature.artifacts.LibraryFilterRow(b.displayName, DesignR.drawable.ph_user, botFilter == b.id, "botSessionsBot${b.id}") { botFilter = b.id }
                    }
                }
                com.allternit.feature.artifacts.LayoutCycleButton(RosterLayout.entries, layout, { it.label }, tag = "botThreadsLayoutCycle", onPick = {
                    layout = it
                    context.getSharedPreferences("allternit_bots", android.content.Context.MODE_PRIVATE).edit().putString("bot-threads", it.raw).apply()
                })
            },
        )
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth().testTag("botThreadsOverview"), state = listState,
            // Room for the resting block title (BotScreen's dock frame uses the same 48 dp); none while searching.
            contentPadding = androidx.compose.foundation.layout.PaddingValues(top = if (searching) 0.dp else 48.dp, bottom = 24.dp),
        ) {
            item(key = "pills") {
                com.allternit.feature.artifacts.PillRow(SessionPill.entries, pill, { it.label }, { "botSessionsPill" + it.name }, Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) { pill = it }
            }
            if (cards.isEmpty()) item {
                val err = store.threadsError
                if (err != null && !store.isLoadingThreads) ListState(false, err, true, "Couldn't load sessions", "") { scope.launch { store.refreshThreads() } }
                else if (store.isLoadingThreads) Text("Loading sessions…", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 24.dp))
                else ListState(false, null, true, "", if (pill == SessionPill.All && needle.isEmpty() && botFilter == null) "No bot sessions yet. Start one from the composer." else "No sessions match.", art = com.allternit.core.design.EmptyArtKind.Envelope) {}
            } else if (layout == RosterLayout.List) items(cards, key = { it.id }) { t ->
                BotThreadCard(t, store, showsBot = true, compact = true) { nav.openThread(t) }
            } else if (layout == RosterLayout.Deck) item(key = "sessionsDeck") {
                BotDeckRow(cards.size, "botSessionsDeck") { i, m -> BotThreadCard(cards[i], store, showsBot = true, compact = false, modifier = m) { nav.openThread(cards[i]) } }
            } else items(cards.chunked(2), key = { it.first().id }) { pair ->
                Row(Modifier.padding(horizontal = 16.dp, vertical = 5.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    pair.forEach { t -> Box(Modifier.weight(1f)) { BotThreadCard(t, store, showsBot = true, compact = false) { nav.openThread(t) } } }
                    if (pair.size == 1) Box(Modifier.weight(1f))
                }
            }
        }
    }
    }
}
