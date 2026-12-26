package com.allternit.feature.bots.rooms

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyBox
import com.allternit.feature.bots.BotComposerSpec
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.BotNavigator
import com.allternit.feature.bots.BotScreen
import com.allternit.feature.bots.BotsHost
import com.allternit.feature.bots.Pill
import kotlinx.coroutines.delay
import java.util.UUID
import com.allternit.core.design.R as DesignR

/** Which trace the sheet shows: every member ([memberId] null), or one. */
internal data class TraceTarget(val postId: String, val memberId: String?)

/** Member ids named with "@display", plus "everyone". */
internal fun roomMentions(text: String, members: List<RoomMember>): List<String> {
    fun has(name: String) = Regex("@" + Regex.escape(name) + "(?![\\p{L}\\p{N}_-])", RegexOption.IGNORE_CASE).containsMatchIn(text)
    return members.filter { has(it.display) }.map { it.id } + if (has("everyone")) listOf("everyone") else emptyList()
}

internal fun receiptSummary(states: List<ReceiptState>): String {
    val parts = ReceiptState.entries.mapNotNull { s -> states.count { it == s }.takeIf { it > 0 }?.let { it to "$it ${s.short}" } }
    if (parts.size <= 3) return parts.joinToString(" · ") { it.second }
    return parts.take(2).joinToString(" · ") { it.second } + " · ${parts.drop(2).sumOf { it.first }} more"
}

internal fun clock(iso: String): String = runCatching {
    val t = java.time.OffsetDateTime.parse(iso).atZoneSameInstant(java.time.ZoneId.systemDefault())
    val pattern = if (t.toLocalDate() == java.time.LocalDate.now()) "HH:mm" else "MMM d, HH:mm"
    t.format(java.time.format.DateTimeFormatter.ofPattern(pattern))
}.getOrDefault("")

/** One room: the group chat's own rows and composer, plus who got each post. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AgentRoomScreen(roomId: String, host: BotsHost, store: BotModeStore, nav: BotNavigator) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var posts by remember(roomId) { mutableStateOf<List<RoomPost>>(emptyList()) }
    var older by remember(roomId) { mutableStateOf(0) }
    var loaded by remember(roomId) { mutableStateOf(false) }
    var sending by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var prefill by remember { mutableStateOf<String?>(null) }
    var restore by remember { mutableStateOf<List<com.allternit.feature.chat.ChatAttachmentInput>?>(null) }
    // Kept while a send fails, so a retry can't post twice.
    var retry by remember { mutableStateOf<Pair<String, String>?>(null) }
    var trace by remember { mutableStateOf<TraceTarget?>(null) }
    var managing by remember { mutableStateOf(false) }
    var mentionOpen by remember { mutableStateOf(false) }
    // The composer owns its text and a prefill replaces it, so the menu only starts a message.
    var typing by remember { mutableStateOf(false) }
    val room = RoomsStore.details[roomId]
    val list = rememberLazyListState()

    fun merge(fresh: List<RoomPost>, from: Long?) {
        val kept = if (from == null) posts else posts.filter { it.seq <= from }
        posts = (kept + fresh).associateBy { it.id }.values.sortedBy { it.seq }
    }

    LaunchedEffect(roomId) {
        var tick = 0
        while (true) {
            if (tick % 3 == 0) {
                val r = RoomsStore.refreshRoom(roomId)
                if (r is RoomResult.Failed) {
                    if (r.status == 404) { error = "This chat isn't available any more."; break }
                    if (!loaded) error = r.message
                }
                RoomsStore.refreshRoster()
            }
            // Recent posts, and any with an unfinished receipt, are fetched again each time: their receipts move and they can be deleted.
            val from = if (loaded) readFrom(posts) else 0L
            var after = from
            val fresh = mutableListOf<RoomPost>()
            var failed: String? = null
            var olderCount: Int? = null
            for (i in 0 until 40) {
                when (val page = RoomsApi.posts(roomId, after)) {
                    is RoomResult.Ok -> {
                        fresh += page.value.posts
                        // Only the first page: later ones count the pages just read.
                        olderCount = olderCount ?: page.value.olderCount
                        if (page.value.posts.isEmpty() || page.value.nextAfter <= after) break
                        after = page.value.nextAfter
                    }
                    is RoomResult.Failed -> { failed = page.message; break }
                }
            }
            if (failed == null) {
                merge(fresh, from)
                if (!loaded) older = olderCount ?: 0
                loaded = true
                if (tick % 3 == 0) error = null
            } else if (!loaded) error = failed
            tick++
            delay(4_000)
        }
    }
    LaunchedEffect(posts.lastOrNull()?.id) { if (posts.isNotEmpty()) list.animateScrollToItem(list.layoutInfo.totalItemsCount.coerceAtLeast(1) - 1) }

    fun send(raw: String) {
        val text = raw.trim()
        if (text.isEmpty() || sending) return
        val key = retry?.takeIf { it.first == text }?.second ?: UUID.randomUUID().toString()
        retry = text to key
        error = null
        sending = true
        val mentions = roomMentions(text, room?.members.orEmpty())
        scope.launch {
            when (val r = RoomsApi.send(roomId, text, mentions, key)) {
                is RoomResult.Ok -> { retry = null; merge(listOf(r.value), null) }
                is RoomResult.Failed -> { error = r.message; prefill = text }
            }
            sending = false
        }
    }

    Column(Modifier.fillMaxSize().testTag("agentRoomScreen")) {
        BotScreen("# ${room?.name.orEmpty()}", nav, testTag = "agentRoomHeader", trailing = {
            Box(Modifier.size(48.dp).clip(CircleShape).clickable(enabled = room != null, role = Role.Button) { managing = true }.testTag("roomMembers"), contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_user_plus), "Members", tint = c.textPrimary, modifier = Modifier.size(20.dp))
            }
        }) {
            Column(Modifier.fillMaxSize()) {
                if (room != null) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) {
                        Text(cast(room), color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.clip(CircleShape).border(BorderStroke(1.dp, c.borderSubtle), CircleShape).padding(horizontal = 10.dp, vertical = 4.dp))
                    }
                }
                LazyColumn(Modifier.weight(1f).fillMaxWidth().testTag("roomLog"), state = list, contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (older > 0) item { Text("$older older posts aren't shown.", color = c.textTertiary, fontSize = 13.sp) }
                    if (!loaded && error == null) item { Text("Loading…", color = c.textSecondary, fontSize = 14.sp) }
                    if (loaded && posts.isEmpty()) item {
                        val off = room?.members?.any { !it.online } == true
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            EmptyBox(
                                "No posts yet",
                                if (off) "One post reaches everyone here. Copies for computers that are off are kept for ${RoomDefaults.KEPT_DAYS} days." else "One post reaches everyone here.",
                                art = com.allternit.core.design.EmptyArtKind.Envelope,
                            )
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                listOf("Ask what everyone is working on", "Say hello").forEach { s -> Pill(s, "roomSuggestion${s.take(8)}", enabled = !sending) { send(s) } }
                            }
                        }
                    }
                    items(posts, key = { it.id }) { post -> PostRow(post, posts, room, store) { trace = it } }
                    error?.let { item { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp) } }
                }
                if (room?.paused == true) {
                    Row(
                        Modifier.padding(horizontal = 14.dp).fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral).padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_pause_fill), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
                        Column(Modifier.weight(1f)) {
                            Text("Room paused", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                            Text("Agents woke each other too often. Their posts wake nobody until you resume. Yours still do.", color = c.textSecondary, fontSize = 12.sp)
                        }
                        Box(
                            Modifier.heightIn(min = 48.dp).clip(CircleShape).background(c.textPrimary).clickable(role = Role.Button) {
                                scope.launch {
                                    when (val r = RoomsApi.resume(roomId)) {
                                        is RoomResult.Ok -> RoomsStore.details[roomId] = r.value
                                        is RoomResult.Failed -> error = r.message
                                    }
                                }
                            }.testTag("roomResume").padding(horizontal = 16.dp),
                            contentAlignment = Alignment.Center,
                        ) { Text("Resume", color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold) }
                    }
                }
                Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box {
                        Row(
                            Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(enabled = !typing, role = Role.Button) { mentionOpen = true }.testTag("roomMention").padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(painterResource(DesignR.drawable.ph_at), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                            Text(if (typing) "Type @ and a name" else "Mention", color = c.textSecondary, fontSize = 12.sp)
                        }
                        DropdownMenu(expanded = mentionOpen, onDismissRequest = { mentionOpen = false }) {
                            fun add(name: String) { prefill = "@$name "; mentionOpen = false }
                            DropdownMenuItem(text = { Text("@everyone") }, onClick = { add("everyone") })
                            room?.members?.forEach { m -> DropdownMenuItem(text = { Text(m.display + if (m.online) "" else " (off)") }, onClick = { add(m.display) }) }
                        }
                    }
                    Spacer(Modifier.weight(1f))
                    Text("Your posts wake everyone", color = c.textTertiary, fontSize = 12.sp)
                }
                host.composer(
                    BotComposerSpec(
                        sessionOpen = true, onNewThread = { nav.reset() },
                        placeholder = "Post to #${room?.name.orEmpty()}",
                        sendDisabled = sending,
                        prefill = prefill, onPrefillConsumed = { prefill = null },
                        onTyping = { typing = it },
                        restoreAttachments = restore, onAttachmentsRestored = { restore = null },
                        onSend = { req ->
                            if (req.attachments.isEmpty()) send(req.text)
                            else { error = "Files can't be sent to a chat with coding agents yet."; prefill = req.text; restore = req.attachments }
                        },
                    ),
                )
            }
        }
    }
    trace?.let { RoomTraceSheet(it, posts, room, host, store, onTarget = { t -> trace = t }) }
    if (managing && room != null) RoomMembersSheet(room, store) { managing = false }
}

private fun cast(room: RoomDetail): String {
    val bots = room.members.count { it.botId != null }
    val agents = room.members.size - bots
    val people = room.people.count { it.status == "joined" }
    return listOfNotNull(
        "$agents ${if (agents == 1) "agent" else "agents"}",
        if (bots > 0) "$bots ${if (bots == 1) "bot" else "bots"}" else null,
        if (people > 1) "$people people" else "you",
    ).joinToString(" · ")
}

/** Mine is the group chat's right-hand bubble; everyone else is its face-and-name line. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PostRow(post: RoomPost, posts: List<RoomPost>, room: RoomDetail?, store: BotModeStore, onTrace: (TraceTarget) -> Unit) {
    val c = AllternitTheme.colors
    val mine = post.authorKind == "person" && post.authorUserId == RoomsStore.me
    val author = room?.members?.firstOrNull { it.id == post.authorMemberId }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = if (mine) Alignment.End else Alignment.Start, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (mine) {
            Text(post.text, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.padding(start = 40.dp).clip(RoundedCornerShape(16.dp)).background(c.accentPrimary.copy(alpha = 0.14f)).padding(horizontal = 12.dp, vertical = 8.dp))
        } else {
            Row(Modifier.fillMaxWidth().padding(end = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                RoomFace(store, author, post.authorMemberId ?: post.authorUserId, 28.dp)
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    val computer = author?.let { RoomsStore.computerName(it.runtimeId) }
                    Text(listOfNotNull(post.authorDisplay, computer).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    SelectionContainer { Text(post.text, color = c.textPrimary, fontSize = 15.sp) }
                }
            }
        }
        if (post.receipts.isNotEmpty()) {
            val states = post.receipts.map { it to stateOf(it, post, posts, room) }
            val summary = receiptSummary(states.map { it.second })
            FlowRow(Modifier.padding(start = if (mine) 0.dp else 36.dp)) {
                states.take(5).forEach { (r, s) ->
                    val m = room?.members?.firstOrNull { it.id == r.memberId }
                    Box(
                        Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button) { onTrace(TraceTarget(post.id, r.memberId)) }
                            .semantics { contentDescription = "${m?.display ?: "Member"}: ${s.word}. Open the trace" },
                        contentAlignment = Alignment.Center,
                    ) { RoomFace(store, m, r.memberId, 24.dp, s) }
                }
                Row(
                    Modifier.heightIn(min = 48.dp).widthIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button) { onTrace(TraceTarget(post.id, null)) }
                        .semantics { contentDescription = "Who got this message: $summary" }.padding(horizontal = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(summary, color = c.textSecondary, fontSize = 12.sp)
                    Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(10.dp))
                }
            }
        }
    }
}
