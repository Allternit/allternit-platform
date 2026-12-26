package com.allternit.feature.bots.rooms

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.bots.AgentIdenticon
import com.allternit.feature.bots.BotAvatar
import com.allternit.feature.bots.BotModeStore

/** What one member's receipt means, in words. The dot only repeats the word. */
internal enum class ReceiptState(val word: String, val short: String, val hollow: Boolean = false) {
    Answered("Answered", "answered"),
    Working("Working", "working"),
    Read("Read", "read"),
    Delivered("Delivered", "delivered"),
    Unconfirmed("Sent, not confirmed", "unconfirmed", true),
    Waiting("Waiting for the session", "waiting", true),
    Sending("Sending", "sending", true),
    NotWoken("Not woken", "not woken", true),
    NeedsUpdate("Needs an update", "needs an update"),
    Kept("Kept until their computer is back", "kept"),
    Held("Held for approval", "held"),
    Refused("Refused", "refused"),
    Failed("Failed", "failed"),
    Expired("Expired", "expired", true),
    Cancelled("Cancelled", "cancelled", true),
}

internal fun receiptState(r: Receipt, post: RoomPost, member: RoomMember?, answered: Boolean, working: Boolean): ReceiptState {
    if (answered) return ReceiptState.Answered
    return when (r.state) {
        "read", "delivered" -> if (working) ReceiptState.Working else if (r.state == "read") ReceiptState.Read else ReceiptState.Delivered
        "pushed" -> ReceiptState.Unconfirmed
        "held" -> ReceiptState.Held
        "refused" -> ReceiptState.Refused
        "failed" -> ReceiptState.Failed
        "expired" -> ReceiptState.Expired
        "cancelled" -> ReceiptState.Cancelled
        else -> when {
            r.stage != "cloud" -> ReceiptState.Waiting
            // Off or on, that computer can't take it before the update.
            member?.needsUpdate == true -> ReceiptState.NeedsUpdate
            member?.online == false -> ReceiptState.Kept
            post.authorKind == "agent" && "everyone" !in post.mentions && r.memberId !in post.mentions -> ReceiptState.NotWoken
            else -> ReceiptState.Sending
        }
    }
}

/**
 * Answered = that member replied to this post. Working = its session is busy and this is the newest
 * post it has a receipt on.
 */
internal fun stateOf(polled: Receipt, post: RoomPost, posts: List<RoomPost>, room: RoomDetail?): ReceiptState {
    val r = RoomsStore.current(post.id, polled)
    val member = room?.members?.firstOrNull { it.id == r.memberId }
    val answered = posts.any { it.replyTo == post.id && it.authorMemberId == r.memberId }
    val newest = posts.lastOrNull { p -> p.receipts.any { it.memberId == r.memberId } }
    val busy = member?.let { RoomsStore.session(it)?.status } == "busy"
    return receiptState(r, post, member, answered, busy && newest?.id == post.id)
}

@Composable
private fun stateColor(s: ReceiptState): Color = when (s) {
    ReceiptState.Answered, ReceiptState.Read, ReceiptState.Delivered -> AllternitStatic.StatusSuccess
    ReceiptState.Kept, ReceiptState.Held, ReceiptState.NeedsUpdate -> AllternitStatic.StatusWarning
    ReceiptState.Refused, ReceiptState.Failed -> AllternitStatic.StatusError
    ReceiptState.Working -> AllternitTheme.colors.textPrimary
    else -> AllternitTheme.colors.textTertiary
}

/** A member's face: the bot's own avatar, or an agent's identicon, with its state dot. */
@Composable
internal fun RoomFace(store: BotModeStore, member: RoomMember?, seed: String, size: Dp = 28.dp, state: ReceiptState? = null) {
    val c = AllternitTheme.colors
    Box(Modifier.size(size)) {
        Box(Modifier.alpha(if (member?.online == false) 0.55f else 1f)) {
            val bot = member?.botId?.let { store.bot(it) }
            if (bot != null) BotAvatar(bot, size, working = state == ReceiptState.Working) else AgentIdenticon(seed, size)
        }
        if (state != null) {
            val color = stateColor(state)
            Box(
                Modifier.align(Alignment.BottomEnd).offset(2.dp, 2.dp).size(9.dp)
                    .background(if (state.hollow) c.bgPrimary else color, CircleShape)
                    .border(BorderStroke(1.5.dp, if (state.hollow) color else c.bgPrimary), CircleShape),
            )
        }
    }
}
