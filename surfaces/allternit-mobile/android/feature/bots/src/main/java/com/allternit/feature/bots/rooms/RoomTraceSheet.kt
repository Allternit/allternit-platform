package com.allternit.feature.bots.rooms

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.launchDeleteBound as launch
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.bots.BotComposerSpec
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.BotsHost
import com.allternit.feature.bots.ErrorLine
import com.allternit.feature.bots.Hairline
import com.allternit.feature.bots.Pill
import com.allternit.feature.bots.RowGroup
import com.allternit.feature.bots.SectionHeader
import java.util.UUID

/** A private message sent from this sheet (the server lists no bodies). */
private data class Direct(val memberId: String, val text: String, val note: String, val messageId: String?, val kept: Boolean)

private fun stepTitle(s: TraceStep): String = when (s.state) {
    "queued" -> when (s.stage) { "cloud" -> "Held by Allternit"; "computer" -> "Reached the computer"; else -> "Waiting for the session" }
    "pushed" -> "Written to the session"
    "delivered" -> "Delivered to the session"
    "held" -> "Held for approval"
    else -> s.state.replaceFirstChar { it.uppercase() }
}

/** Tap a face: that member's trace, thread and a box that reaches only them. Tap the summary: every member. */
@Composable
internal fun RoomTraceSheet(
    target: TraceTarget,
    posts: List<RoomPost>,
    room: RoomDetail?,
    host: BotsHost,
    store: BotModeStore,
    onTarget: (TraceTarget?) -> Unit,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val sent = remember(target.postId) { mutableStateListOf<Direct>() }
    var sending by remember { mutableStateOf(false) }
    var error by remember(target) { mutableStateOf<String?>(null) }
    // Why a cancel didn't happen, by copy.
    val copyNotes = remember(target.postId) { mutableStateMapOf<String, String>() }
    var prefill by remember(target) { mutableStateOf<String?>(null) }
    val post = posts.firstOrNull { it.id == target.postId }
    val receipt = post?.receipts?.firstOrNull { it.memberId == target.memberId }?.let { RoomsStore.current(post.id, it) }
    fun member(id: String) = room?.members?.firstOrNull { it.id == id }
    fun place(m: RoomMember?) = when {
        m == null -> ""
        m.needsUpdate -> m.note ?: "Update Allternit on this computer"
        m.botId != null -> "Bot"
        else -> RoomsStore.computerName(m.runtimeId) ?: m.address
    }

    @Composable
    fun quote(p: RoomPost) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
            Text("${p.authorDisplay} · ${clock(p.createdAt)}", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            Text(p.text, color = c.textPrimary, fontSize = 14.sp, maxLines = 6)
        }
    }

    @Composable
    fun step(title: String, at: String?, note: String?) {
        Row(Modifier.padding(horizontal = 20.dp, vertical = 4.dp).semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(at?.let { clock(it) }.orEmpty(), color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.widthIn(min = 46.dp))
            Column {
                Text(title, color = c.textPrimary, fontSize = 14.sp)
                if (!note.isNullOrEmpty()) Text(note, color = c.textSecondary, fontSize = 12.sp)
            }
        }
    }

    LibrarySheet(
        title = if (receipt == null) "Who got this" else member(receipt.memberId)?.display ?: "Removed member",
        testTag = "roomTraceSheet", onDismiss = { onTarget(null) },
        leading = if (receipt == null) null else LibrarySheetAction("All members") { onTarget(target.copy(memberId = null)) },
        trailing = LibrarySheetAction("Done", bold = true) { onTarget(null) },
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 640.dp)) {
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(bottom = 8.dp)) {
                if (post == null) {
                    Text("This post was deleted.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
                } else if (receipt == null) {
                    SectionHeader("Message")
                    quote(post)
                    SectionHeader("Members")
                    RowGroup {
                        post.receipts.forEachIndexed { i, r ->
                            val s = stateOf(r, post, posts, room)
                            val m = member(r.memberId)
                            Row(
                                Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button) { onTarget(target.copy(memberId = r.memberId)) }.padding(horizontal = 16.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                RoomFace(store, m, r.memberId, 30.dp, s)
                                Column(Modifier.weight(1f)) {
                                    Text(m?.display ?: "Removed member", color = c.textPrimary, fontSize = 15.sp)
                                    Text(place(m), color = c.textSecondary, fontSize = 12.sp)
                                }
                                Text(s.word, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.widthIn(max = 140.dp))
                            }
                            if (i < post.receipts.lastIndex) Hairline()
                        }
                    }
                } else {
                    val s = stateOf(receipt, post, posts, room)
                    val m = member(receipt.memberId)
                    val name = m?.display ?: "Removed member"
                    val replies = posts.filter { it.replyTo == post.id && it.authorMemberId == receipt.memberId }
                    Row(Modifier.padding(horizontal = 20.dp, vertical = 8.dp).semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        RoomFace(store, m, receipt.memberId, 32.dp, s)
                        Text("${place(m)} · ${s.word}", color = c.textSecondary, fontSize = 13.sp)
                    }
                    SectionHeader("Message")
                    quote(post)
                    SectionHeader("Trace")
                    step("Sent", post.createdAt, "By ${post.authorDisplay}")
                    receipt.trace.ifEmpty { listOf(TraceStep(receipt.state, receipt.stage, receipt.at, receipt.note)) }
                        .forEach { step(stepTitle(it), it.at, it.note) }
                    replies.firstOrNull()?.let { step("Answered", it.createdAt, null) }
                    if (s == ReceiptState.Working) step("Working", null, null)
                    if (s == ReceiptState.Kept) step("Kept for ${RoomDefaults.KEPT_DAYS} days", null, "That computer is off.")
                    if (s == ReceiptState.NotWoken) step("Not woken", null, "This post did not name $name. It reads it at its next turn.")
                    val key = RoomsStore.copyKey(post.id, receipt.memberId)
                    val me = RoomsStore.me
                    // The post's author or the room owner can cancel a copy only the cloud still has.
                    if (room != null && receipt.keptInCloud && me != null && (me == post.authorUserId || me == room.ownerId)) {
                        val pending = RoomsStore.isCancelling(post.id, receipt.memberId)
                        Box(
                            Modifier.padding(horizontal = 20.dp, vertical = 8.dp).fillMaxWidth().heightIn(min = 48.dp).clip(CircleShape).background(c.fillNeutral)
                                .clickable(enabled = !pending, role = Role.Button) {
                                    copyNotes.remove(key)
                                    scope.launch { RoomsStore.cancelCopy(room.id, post, receipt.memberId)?.let { copyNotes[key] = it } }
                                }
                                .testTag("roomCancelCopy"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(if (pending) "Cancelling…" else "Cancel this copy", color = if (pending) c.textTertiary else c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                    copyNotes[key]?.let { ErrorLine(it) }
                    SectionHeader("Thread with $name")
                    val direct = sent.filter { it.memberId == receipt.memberId }
                    if (replies.isEmpty() && direct.isEmpty()) Text("No reply yet.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp))
                    replies.forEach { quote(it) }
                    direct.forEach { d ->
                        Column(Modifier.padding(horizontal = 20.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text("You, only to $name", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                            Text(d.text, color = c.textPrimary, fontSize = 14.sp)
                            Text(d.note, color = c.textSecondary, fontSize = 12.sp)
                            val messageId = d.messageId
                            if (d.kept && messageId != null) {
                                Column(Modifier.heightIn(min = 48.dp), verticalArrangement = Arrangement.Center) {
                                    Pill("Cancel", "roomCancelKept") {
                                        error = null
                                        scope.launch {
                                            val r = RoomsApi.cancelMessage(messageId)
                                            val i = sent.indexOf(d)
                                            if (r is RoomResult.Failed && r.status == 409) {
                                                if (i >= 0) sent[i] = d.copy(kept = false)
                                                error = "It's already on its way, so it can't be cancelled."
                                            } else if (r is RoomResult.Failed) {
                                                error = r.message
                                            } else if (i >= 0) {
                                                sent[i] = d.copy(kept = false, note = "Cancelled. It won't be sent.")
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    error?.let { ErrorLine(it) }
                }
            }
            val m = receipt?.let { member(it.memberId) }
            if (m != null) {
                Text("Goes to this member only", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
                host.composer(
                    BotComposerSpec(
                        sessionOpen = true,
                        placeholder = "Message only ${m.display}",
                        sendDisabled = sending,
                        prefill = prefill, onPrefillConsumed = { prefill = null },
                        onSend = { req ->
                            val text = req.text.trim()
                            if (req.attachments.isNotEmpty()) { error = "Files can't be sent from here yet."; prefill = text }
                            else if (text.isNotEmpty() && !sending) {
                                sending = true
                                error = null
                                scope.launch {
                                    when (val r = RoomsApi.direct(m.address, text, UUID.randomUUID().toString())) {
                                        is RoomResult.Ok ->
                                            if (r.value.state == "failed" || r.value.state == "refused") { error = r.value.note; prefill = text }
                                            else sent.add(Direct(m.id, text, r.value.note, r.value.messageId, r.value.kept))
                                        is RoomResult.Failed -> { error = r.message; prefill = text }
                                    }
                                    sending = false
                                }
                            }
                        },
                    ),
                )
            }
        }
    }
}
