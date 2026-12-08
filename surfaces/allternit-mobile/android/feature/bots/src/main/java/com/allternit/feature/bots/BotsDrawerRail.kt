package com.allternit.feature.bots

import android.content.Context
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.parseTime

/*
 * The Bots-mode drawer rail (RAIL-SPEC-R75-77.md sections 1-4). It replaces Recents in the drawer
 * and fills the shell's `botsRail` slot, so feature:shell (which depends on feature:bots) draws it
 * and feature:bots never depends on the shell. Grouping rules port allternit-ai's bot-rail-groups.ts.
 */

/** What a tap in the rail does; the shell closes the drawer and routes. */
class BotsRailActions(
    val onOpenBot: (botId: String) -> Unit,
    /** Folder "+": the bot project's page with its composer (new thread in that project). */
    val onNewInProject: (projectId: String) -> Unit,
    val onCreateBot: () -> Unit,
    val onOpenGroups: () -> Unit,
    /** Opens ACI: the row under Group chats (Eoj 12-05, same as Desktop's Bots rail and iOS). Null hides the row. */
    val onOpenAci: (() -> Unit)? = null,
)

class BotRailFolder(val projectId: String, val title: String, val botIds: List<String>, val lastActivityAt: Long)
class BotRailGroups(val folders: List<BotRailFolder>, val notInProject: List<String>)

/**
 * Port of bot-rail-groups.ts `groupBotsForRail`. A bot is in every non-archived project whose botIds hold it; a project with
 * empty botIds falls back to the bots with a live thread in it; the main bot only has its tile; promoted bots keep their
 * folder rows but are left out of "Not in a project". Folders and the bots in them: latest activity first.
 */
internal fun groupBotsForRail(
    bots: List<BotRecord>,
    projects: List<BotProjectSummary>,
    threads: List<BotThread>,
    mainBotId: String?,
    promotedBotIds: Collection<String>,
): BotRailGroups {
    val roster = bots.map { it.id }.toSet()
    val promoted = promotedBotIds.toSet()
    val live = threads.filter { !it.incognito && it.group != "resolved" }
    val threadActivity = HashMap<String, Long>()
    val projectBotActivity = HashMap<String, MutableMap<String, Long>>()
    for (t in live) {
        val at = parseTime(t.lastActivityAt)
        threadActivity[t.botId] = maxOf(threadActivity[t.botId] ?: 0L, at)
        t.projectId?.let { pid ->
            val per = projectBotActivity.getOrPut(pid) { LinkedHashMap() }
            per[t.botId] = maxOf(per[t.botId] ?: -1L, at)
        }
    }
    val byActivity = Comparator<String> { a, b -> (threadActivity[b] ?: 0L).compareTo(threadActivity[a] ?: 0L).let { if (it != 0) it else a.compareTo(b) } }
    val inAnyProject = HashSet<String>()
    val folders = ArrayList<BotRailFolder>()
    for (p in projects) {
        if (p.archived) continue
        val stored = p.botIds.distinct()
        val members = if (stored.isEmpty()) projectBotActivity[p.id]?.keys?.toList().orEmpty() else stored
        val ids = members.filter { it in roster && it != mainBotId }
        // Membership counts even for the main bot: it has a tile, but it is not "unfiled".
        for (id in members) if (id in roster) inAnyProject.add(id)
        if (ids.isEmpty()) continue
        val threadAt = projectBotActivity[p.id]?.values?.maxOrNull()?.coerceAtLeast(0L) ?: 0L
        folders.add(BotRailFolder(p.id, p.title, ids.sortedWith(byActivity), maxOf(parseTime(p.lastActivityAt), threadAt)))
    }
    folders.sortWith(compareByDescending<BotRailFolder> { it.lastActivityAt }.thenBy { it.title })
    val notIn = bots.map { it.id }.filter { it != mainBotId && it !in promoted && it !in inAnyProject }.sortedWith(byActivity)
    return BotRailGroups(folders, notIn)
}

/** Collapsed folders, persisted per project id; shared with any other view that lists the same folders. */
internal object BotRailFolderState {
    private const val PREFS = "allternit_bots"
    private val closed = mutableStateMapOf<String, Boolean>()
    fun isOpen(context: Context, projectId: String): Boolean =
        !(closed[projectId] ?: context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean("railFolderClosed:$projectId", false))
    fun toggle(context: Context, projectId: String) {
        val next = isOpen(context, projectId) // open now -> closed
        closed[projectId] = next
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean("railFolderClosed:$projectId", next).apply()
    }
}

/** Adds the rail's rows to the drawer list: main bot tile + Promote, folders, Not in a project. Group chats is [BotsGroupChatsRow]. */
fun LazyListScope.botsDrawerRail(context: Context, store: BotModeStore, actions: BotsRailActions) {
    val main = store.agents.firstOrNull { it.isMainBot }
    val roster = store.bots
    val groups = groupBotsForRail(roster, store.projects, store.threads, main?.id, store.pinnedBotIds)
    val byId = (roster + listOfNotNull(main)).associateBy { it.id }

    if (main != null) item(key = "rail-main") { MainBotTile(main, store, roster, actions) }

    groups.folders.forEach { folder ->
        val open = BotRailFolderState.isOpen(context, folder.projectId)
        item(key = "rail-f-${folder.projectId}") {
            RailFolderHeader(folder.title, open, onToggle = { BotRailFolderState.toggle(context, folder.projectId) }, onAdd = { actions.onNewInProject(folder.projectId) })
        }
        if (open) items(folder.botIds, key = { "rail-f-${folder.projectId}-$it" }) { id -> byId[id]?.let { BotRailRow(it, store, actions) } }
    }

    if (groups.notInProject.isNotEmpty()) {
        item(key = "rail-none-label") {
            Text(
                "Not in a project", color = AllternitTheme.colors.textSecondary, fontSize = 14.sp,
                modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 14.dp, top = 14.dp, bottom = 4.dp).semantics { heading() },
            )
        }
        items(groups.notInProject, key = { "rail-n-$it" }) { id -> byId[id]?.let { BotRailRow(it, store, actions) } }
    }

    if (main == null && roster.isEmpty()) item(key = "rail-empty") {
        Text(
            if (store.agentsLoading) "Loading bots…" else "No bots yet. Tap + to create one.",
            color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp),
        )
    }

    // Group chats is not a list row: the drawer mounts [BotsGroupChatsRow] at its bottom (Shell IA 12-04, A4).
}

/**
 * The one folder header: caret + label, "+" on the right (44dp target). The Code drawer has no group header to reuse
 * (its recents are a flat list), so this is the single shared one; the Code rail adopts it when it groups.
 */
@Composable
fun RailFolderHeader(title: String, open: Boolean, onToggle: () -> Unit, onAdd: () -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Row(
        modifier.fillMaxWidth().heightIn(min = 44.dp).padding(start = 12.dp, end = 4.dp).testTag("railFolder"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = 44.dp)
                .clickable(role = Role.Button, onClickLabel = if (open) "Collapse $title" else "Expand $title", onClick = onToggle)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(painterResource(if (open) DesignR.drawable.ph_caret_down else DesignR.drawable.ph_caret_right), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
            Icon(painterResource(DesignR.drawable.ph_folder), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
        }
        Box(
            Modifier.size(44.dp).clickable(role = Role.Button, onClickLabel = "New thread in $title", onClick = onAdd),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(18.dp)) }
    }
}

/** Bot row (R77): avatar with status dot, name, last line of the latest live thread, relative time, waiting count. */
@Composable
private fun BotRailRow(bot: BotRecord, store: BotModeStore, actions: BotsRailActions) {
    val c = AllternitTheme.colors
    val live = store.threads.filter { it.botId == bot.id && !it.incognito && it.group != "resolved" }
    val latest = live.maxByOrNull { parseTime(it.lastActivityAt) }
    val line = latest?.let { t -> t.statusLine?.takeIf { it.isNotBlank() } ?: t.displayTitle.takeIf { it.isNotBlank() } }.orEmpty()
    val waiting = store.waitingCount(bot.id)
    val working = store.workingCount(bot.id) > 0
    val time = botTimeShort(latest?.lastActivityAt ?: bot.lastRunAt)
    Row(
        Modifier.fillMaxWidth().defaultMinSize(minHeight = 56.dp)
            .clickable(role = Role.Button, onClick = { actions.onOpenBot(bot.id) })
            .padding(start = 28.dp, end = 16.dp, top = 6.dp, bottom = 6.dp)
            .testTag("railBot${bot.id}"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        BotStatusAvatar(bot, size = 36.dp, working = working && waiting == 0, waiting = waiting > 0)
        Column(Modifier.weight(1f)) {
            Text(bot.displayName, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (line.isNotEmpty()) Text(line, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(3.dp)) {
            if (time.isNotEmpty()) Text(time, color = c.textSecondary, fontSize = 12.sp)
            // No per-session unread on Android yet: "needs you" is the badge (same signal as the yellow status dot).
            if (waiting > 0) Text(
                if (waiting > 99) "99+" else "$waiting", color = androidx.compose.ui.graphics.Color.White, fontSize = 10.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clip(CircleShape).background(AllternitStatic.StatusWarning).padding(horizontal = 6.dp, vertical = 1.dp)
                    .semantics { contentDescription = "$waiting waiting on you" },
            )
        }
    }
}

/** Main bot tile (crown) with the Promote row: promoted tiles and a dashed circle that promotes another bot. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun MainBotTile(main: BotRecord, store: BotModeStore, roster: List<BotRecord>, actions: BotsRailActions) {
    val c = AllternitTheme.colors
    var menu by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    val waiting = store.waitingCount(main.id)
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp).testTag("railMainBot"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.fillMaxWidth().clip(androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).background(c.bgSecondary)
                .clickable(role = Role.Button, onClick = { actions.onOpenBot(main.id) }).padding(12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            BotStatusAvatar(main, size = 48.dp, working = store.workingCount(main.id) > 0 && waiting == 0, waiting = waiting > 0)
            Column(Modifier.weight(1f)) {
                Text(main.displayName, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("Main bot", color = c.textSecondary, fontSize = 13.sp)
            }
            Icon(painterResource(DesignR.drawable.ph_crown_fill), contentDescription = "Main bot", tint = c.textSecondary, modifier = Modifier.size(18.dp))
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            val byId = roster.associateBy { it.id }
            store.pinnedBotIds.mapNotNull { byId[it] }.forEach { bot ->
                Box(
                    Modifier.size(44.dp)
                        .combinedClickable(role = Role.Button, onClickLabel = "Open ${bot.displayName}", onLongClickLabel = "Remove from promoted", onClick = { actions.onOpenBot(bot.id) }, onLongClick = { store.togglePin(bot.id) }),
                    contentAlignment = Alignment.Center,
                ) { BotAvatar(bot, size = 40.dp) }
            }
            Box {
                val stroke = c.textSecondary
                Box(
                    Modifier.size(44.dp).clip(CircleShape)
                        .clickable(role = Role.Button, onClickLabel = "Promote a bot") { menu = true }
                        .testTag("railPromote"),
                    contentAlignment = Alignment.Center,
                ) {
                    Canvas(Modifier.size(40.dp)) {
                        drawCircle(stroke, style = Stroke(width = 1.5.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 5.dp.toPx()))))
                    }
                    Icon(painterResource(DesignR.drawable.ph_plus), null, tint = stroke, modifier = Modifier.size(16.dp))
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    val options = roster.filter { it.id != main.id && it.id !in store.pinnedBotIds }
                    if (options.isEmpty()) DropdownMenuItem(enabled = false, text = { Text("No other bots to promote", fontSize = 14.sp) }, onClick = {})
                    options.forEach { bot ->
                        DropdownMenuItem(text = { Text(bot.displayName, color = c.textPrimary, fontSize = 15.sp) }, onClick = { menu = false; message = store.togglePin(bot.id) })
                    }
                }
            }
            Text("Promote", color = c.textSecondary, fontSize = 13.sp)
        }
        message?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
    }
}

/** ACI: one row under Group chats, the same shape as it (Eoj 12-05). A tap opens ACI. */
@Composable
private fun AciRailRow(onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().background(c.bgPrimary).padding(start = 8.dp, end = 8.dp).heightIn(min = 44.dp).testTag("botsRailAci"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
                .clickable(role = Role.Button, onClickLabel = "Opens ACI, the Allternit Computer Interface", onClick = onOpen).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_squares_four), null, tint = c.textSecondary, modifier = Modifier.size(20.dp))
            Text("ACI", color = c.textPrimary, fontSize = 16.sp)
        }
    }
}

/**
 * Group chats: the rail's one mounted bottom row, above the shared footer (Shell IA 12-04, A4). Same shape as the
 * Home/Code "More" row: no divider, the drawer's soft fade sits above it. "+" opens the Group chats page too.
 */
@Composable
fun BotsGroupChatsRow(actions: BotsRailActions, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().background(c.bgPrimary).padding(start = 8.dp, end = 8.dp).heightIn(min = 44.dp).testTag("railGroupChats"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
                    .clickable(role = Role.Button, onClickLabel = "Opens Group chats", onClick = actions.onOpenGroups).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_users_three), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
                Text("Group chats", color = c.textPrimary, fontSize = 16.sp)
            }
            Box(Modifier.size(44.dp).clickable(role = Role.Button, onClickLabel = "New group chat", onClick = actions.onOpenGroups), contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
            }
        }
        actions.onOpenAci?.let { AciRailRow(it) }
    }
}
