package com.allternit.feature.bots.rooms

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.bots.AgentIdenticon
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.ErrorLine
import com.allternit.feature.bots.Hairline
import com.allternit.feature.bots.Pill
import com.allternit.feature.bots.RowGroup
import com.allternit.feature.bots.SectionHeader
import com.allternit.core.design.R as DesignR

/** Coding agents running now, by computer. [taken] are already in the room. */
@Composable
internal fun RoomAgentsSection(picked: MutableList<AgentPick>, taken: Set<AgentPick> = emptySet()) {
    val c = AllternitTheme.colors
    val machines = RoomsStore.roster.filter { m -> m.sessions.any { it.botId == null } }
    SectionHeader("Agents running now")
    if (machines.isEmpty()) {
        Text("No coding agents are running on your computers right now.", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    }
    machines.forEach { machine ->
        Text("${machine.name} · ${if (machine.online) "online" else "offline"}", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
        val sessions = machine.sessions.filter { it.botId == null }
        RowGroup {
            sessions.forEachIndexed { i, s ->
                val pick = AgentPick(s.address, machine.runtimeId)
                val inRoom = pick in taken
                val on = inRoom || pick in picked
                val detail = when {
                    !machine.me -> "Only ${machine.person} can add this agent"
                    !machine.online -> "Joins now, gets posts when it's back"
                    else -> listOfNotNull(s.harness, s.repo, s.branch).joinToString(" · ")
                }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).alpha(if (machine.me) 1f else 0.5f)
                        .toggleable(value = on, enabled = machine.me && !inRoom, role = Role.Checkbox) { if (it) picked.add(pick) else picked.remove(pick) }
                        .testTag("roomAgent${s.address}").padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    AgentIdenticon("${machine.runtimeId}|${s.address}", 28.dp)
                    Column(Modifier.weight(1f)) {
                        Text(s.shortName, color = c.textPrimary, fontSize = 15.sp)
                        Text(detail, color = c.textSecondary, fontSize = 12.sp)
                    }
                    Icon(painterResource(if (on) DesignR.drawable.ph_check_circle_fill else DesignR.drawable.ph_circle), null, tint = if (on) c.textPrimary else c.borderStrong, modifier = Modifier.size(20.dp))
                }
                if (i < sessions.lastIndex) Hairline()
            }
        }
    }
}

/** Members of a room: add my agents and teammates, remove them. */
@Composable
internal fun RoomMembersSheet(room: RoomDetail, store: BotModeStore, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val picked = remember { mutableStateListOf<AgentPick>() }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val me = RoomsStore.me
    val owner = room.ownerId == me
    LaunchedEffect(room.id) { RoomsStore.refreshRoster() }

    fun act(work: suspend () -> RoomResult<*>) {
        busy = true
        error = null
        scope.launch {
            (work() as? RoomResult.Failed)?.let { error = it.message }
            RoomsStore.refreshRoom(room.id)
            busy = false
        }
    }

    LibrarySheet(title = "Members", testTag = "roomMembersSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
            SectionHeader("Agents")
            RowGroup {
                room.members.forEachIndexed { i, m ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        RoomFace(store, m, m.id, 30.dp)
                        Column(Modifier.weight(1f)) {
                            Text(m.display, color = c.textPrimary, fontSize = 15.sp)
                            Text(if (m.needsUpdate) m.note ?: "Update Allternit on this computer" else if (m.online) "On" else "Off", color = c.textSecondary, fontSize = 12.sp)
                        }
                        if (owner || m.ownerId == me) Pill("Remove", "roomRemove${m.id}", enabled = !busy) { act { RoomsApi.removeMember(room.id, m.id) } }
                    }
                    if (i < room.members.lastIndex) Hairline()
                }
            }
            RoomAgentsSection(picked, room.members.map { AgentPick(it.address, it.runtimeId) }.toSet())
            if (picked.isNotEmpty()) {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                    Pill("Add ${picked.size}", "roomAdd", primary = true, enabled = !busy, busy = busy) {
                        val adding = picked.toList()
                        act {
                            var last: RoomResult<*> = RoomResult.Ok(Unit)
                            for (p in adding) {
                                val r = RoomsApi.addMember(room.id, p)
                                if (r is RoomResult.Failed) {
                                    last = r
                                } else {
                                    picked.remove(p)
                                }
                            }
                            last
                        }
                    }
                }
            }
            SectionHeader("People")
            RowGroup {
                room.people.forEachIndexed { i, p ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(p.display, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                        Text(if (p.status == "invited") "Invited" else if (p.role == "owner") "Owner" else "Member", color = c.textSecondary, fontSize = 12.sp)
                        if (owner && p.role != "owner") Pill("Remove", "roomRemovePerson${p.userId}", enabled = !busy) { act { RoomsApi.removePerson(room.id, p.userId) } }
                    }
                    if (i < room.people.lastIndex) Hairline()
                }
            }
            if (owner) {
                RoomsStore.roster.distinctBy { it.userId }.filter { person -> room.people.none { it.userId == person.userId } }.forEach { person ->
                    Column(Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) {
                        Pill("Invite ${person.person}", "roomInvite${person.userId}", enabled = !busy) { act { RoomsApi.invite(room.id, person.userId) } }
                    }
                }
            }
            Text("${RoomDefaults.WAKE_RULE} Posts are kept for ${RoomDefaults.HISTORY_DAYS} days.", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 10.dp))
            error?.let { ErrorLine(it) }
        }
    }
}
