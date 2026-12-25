package com.allternit.feature.bots.rooms

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.bots.BotNavigator
import com.allternit.feature.bots.BotRoute
import com.allternit.feature.bots.ConfirmSheet
import com.allternit.feature.bots.ErrorLine
import com.allternit.feature.bots.Hairline
import com.allternit.core.design.R as DesignR

/** The dark terminal tile that marks a chat with coding agents. */
@Composable
internal fun RoomTile(size: Dp = 36.dp) {
    val c = AllternitTheme.colors
    Box(Modifier.size(size).clip(RoundedCornerShape(size * 0.28f)).background(c.textPrimary), contentAlignment = Alignment.Center) {
        Icon(painterResource(DesignR.drawable.ph_terminal), null, tint = c.bgPrimary, modifier = Modifier.size(size * 0.5f))
    }
}

internal fun roomLine(room: RoomSummary): String {
    if (room.status == "invited") return "You're invited. Tap to join."
    if (room.paused) return "Paused"
    val d = RoomsStore.details[room.id]
    if (d != null && d.computers > 0) return "${d.computersOn} of ${d.computers} on"
    return "${room.memberCount} ${if (room.memberCount == 1) "agent" else "agents"}"
}

/** A room in the Group chats list or grid. Press and hold to delete (owner) or leave. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun RoomRow(room: RoomSummary, nav: BotNavigator, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var confirm by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val mine = room.ownerId == RoomsStore.me
    fun open() {
        if (room.status != "invited") { nav.open(BotRoute.AgentRoom(room.id)); return }
        scope.launch {
            when (val r = RoomsApi.accept(room.id)) {
                is RoomResult.Ok -> { RoomsStore.refresh(); nav.open(BotRoute.AgentRoom(room.id)) }
                is RoomResult.Failed -> error = r.message
            }
        }
    }
    Column(modifier) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp)
                .combinedClickable(onClick = ::open, onLongClick = { confirm = true }, onLongClickLabel = if (mine) "Delete chat" else "Leave chat")
                .testTag("roomRow${room.id}").padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            RoomTile()
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(room.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    Text("Agents", color = c.textSecondary, fontSize = 11.sp, maxLines = 1, modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 6.dp, vertical = 1.dp))
                }
                Text(roomLine(room), color = c.textSecondary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            if (room.unread > 0) {
                Text("${minOf(room.unread, 99)} new", color = c.bgPrimary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clip(CircleShape).background(c.textPrimary).padding(horizontal = 6.dp, vertical = 2.dp))
            }
        }
        error?.let { ErrorLine(it) }
    }
    if (confirm) {
        ConfirmSheet(
            if (mine) "Delete # ${room.name}?" else "Leave # ${room.name}?",
            if (mine) "The chat and its posts are deleted for everyone. The agents keep running." else "You stop seeing this chat. The owner can invite you again.",
            if (mine) "Delete" else "Leave", "roomDeleteConfirm", onDismiss = { confirm = false },
        ) {
            confirm = false
            scope.launch { error = RoomsStore.remove(room) }
        }
    }
}

/** Rooms matching the list's search. A bot filter is about group chats, so it hides rooms. */
internal fun matchingRooms(query: String, botFilter: String?): List<RoomSummary> =
    if (botFilter != null) emptyList() else RoomsStore.rooms.filter { query.isEmpty() || it.name.lowercase().contains(query) }

private fun time(iso: String): Long = runCatching { java.time.OffsetDateTime.parse(iso).toInstant().toEpochMilli() }.getOrDefault(0L)

/** The rooms newer than group [i] that no earlier group claimed (groups come newest first). */
@Composable
internal fun RoomRowsBefore(rooms: List<RoomSummary>, groupTimes: List<String>, i: Int, nav: BotNavigator) {
    val above = if (i == 0) Long.MAX_VALUE else time(groupTimes[i - 1])
    val here = time(groupTimes[i])
    rooms.filter { val t = time(it.updatedAt); t > here && t <= above }.forEach { RoomRow(it, nav); Hairline() }
}

/** The rest: older than every group (all of them when there are no groups). */
@Composable
internal fun RoomRowsAfter(rooms: List<RoomSummary>, groupTimes: List<String>, nav: BotNavigator) {
    val last = groupTimes.lastOrNull()?.let { time(it) } ?: Long.MAX_VALUE
    rooms.filter { groupTimes.isEmpty() || time(it.updatedAt) <= last }.forEachIndexed { i, r ->
        if (i > 0 || groupTimes.isNotEmpty()) Hairline()
        RoomRow(r, nav)
    }
}

/** Grid layout: rooms as full-width cards under the group cards. */
@Composable
internal fun RoomCards(rooms: List<RoomSummary>, nav: BotNavigator) {
    val c = AllternitTheme.colors
    rooms.forEach { r ->
        RoomRow(r, nav, Modifier.padding(horizontal = 16.dp, vertical = 5.dp).clip(RoundedCornerShape(20.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(20.dp)))
    }
}
