package com.allternit.feature.shell

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Box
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.personProof
import com.allternit.feature.chat.sendProblem
import java.net.URLEncoder
import java.time.Instant
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/*
 * The held-text review sheet (Native Bridge step A1; iOS PhoneHoldReviewSheet is the model: same header, the same
 * label-and-value rows, the same outcome cards, the same two buttons). A text is approved only here: the exact
 * recipient, the whole text, the group label and the time left are all on screen. Send posts approve with
 * `surface: "android_sheet"` and the `payloadHash` the sheet showed (contract section 5.1); Don't send denies. The text
 * is never written to a log, a notification or a preference. Android texts are SMS through the Desktop phone link and
 * land here as `subkind: "text_send"`, `channel: "sms"`.
 */

/** Phases of the sheet: the text waiting, then how it ended. [Closed]: decided before or unclear; the computer's message says which. */
internal enum class TextHoldPhase { Shown, Sent, Denied, Changed, Expired, ReviewRequired, Closed }

/** How a Send or Don't send answered. [Rejected] is a 409 with the contract's code. */
internal sealed interface TextDecision {
    data object Done : TextDecision
    data class Rejected(val phase: TextHoldPhase) : TextDecision
    data class Failed(val message: String) : TextDecision
    /** Decided before, or it may have gone out: no second try. */
    data class Closed(val message: String) : TextDecision
}

/** Maps a 409 error code from the runtime (`changed`, `expired`, `review_required`) to a phase; unknown words read as changed. */
internal fun textHoldPhaseFor(code: String?): TextHoldPhase {
    val word = code.orEmpty().lowercase()
    return when {
        "expired" in word -> TextHoldPhase.Expired
        "review_required" in word || "review required" in word -> TextHoldPhase.ReviewRequired
        else -> TextHoldPhase.Changed
    }
}

/** Seconds left until [expiresAt] (RFC 3339); null when missing or unreadable. */
internal fun textHoldSecondsLeft(expiresAt: String?, nowMs: Long = System.currentTimeMillis()): Long? {
    val at = runCatching { Instant.parse(expiresAt.orEmpty()).toEpochMilli() }.getOrNull() ?: return null
    return ((at - nowMs) / 1000).coerceAtLeast(0)
}

/** "27:41" for the countdown line. */
internal fun textHoldClock(seconds: Long): String = "%d:%02d".format(seconds / 60, seconds % 60)

/** Send (approve with the shown hash) or Don't send (deny). Deny works with any hold state; approve never carries a content-free surface. */
internal suspend fun InboxStore.decideTextSend(item: InboxItem, approve: Boolean): TextDecision {
    val escaped = URLEncoder.encode(item.id, "UTF-8").replace("+", "%20")
    val body = if (approve) buildJsonObject {
        put("surface", "android_sheet")
        (item.payloadHash ?: item.textSend?.payloadHash)?.takeIf { it.isNotEmpty() }?.let { put("payloadHash", it) }
        item.contentHash?.takeIf { it.isNotEmpty() }?.let { put("contentHash", it) }
    } else buildJsonObject {
        put("decision", "deny")
        put("surface", "android_sheet")
    }
    val r = backend.runtimeJson("POST", "/api/v1/inbox/$escaped/approve", body.toString(), headers = if (approve) personProof() else emptyMap())
    sendProblem(r, approve)?.let { return if (settle(item.id, it)) TextDecision.Closed(it.message) else TextDecision.Failed(it.message) }
    return when (r) {
        is RuntimeCall.Ok -> TextDecision.Done.also { removeLocally(item.id) }
        is RuntimeCall.Http -> when (r.status) {
            409 -> TextDecision.Rejected(textHoldPhaseFor(r.code ?: r.message))
            404 -> TextDecision.Rejected(TextHoldPhase.Expired)
            else -> TextDecision.Failed(statusSentence(r.status) ?: "Couldn't answer that text. Try again.")
        }
        RuntimeCall.NoComputer -> TextDecision.Failed(NoComputerCopy.DETAIL)
        is RuntimeCall.Failed -> TextDecision.Failed(r.message)
    }
}

@Composable
internal fun TextHoldReviewSheet(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val text = item.textSend
    var phase by remember(item.id) { mutableStateOf(TextHoldPhase.Shown) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val expiresAt = item.expiresAt ?: text?.expiresAt
    var left by remember(item.id) { mutableStateOf(textHoldSecondsLeft(expiresAt)) }
    // The countdown ticks once a second; at zero the text is expired and Send is off (the runtime also answers 409 expired).
    LaunchedEffect(item.id, phase) {
        while (phase == TextHoldPhase.Shown) {
            left = textHoldSecondsLeft(expiresAt)
            if (left == 0L) { phase = TextHoldPhase.Expired; break }
            delay(1_000)
        }
    }
    val recipient = text?.conversationTitle?.trim()?.takeIf { it.isNotEmpty() }
    val body = text?.text?.takeIf { it.isNotEmpty() }
    val isSms = text?.channel.equals("sms", ignoreCase = true)
    // Send needs the whole review on screen: a recipient, the text and a hash to pin. Without them it stays off.
    val canSend = phase == TextHoldPhase.Shown && recipient != null && body != null && !(item.payloadHash ?: text?.payloadHash).isNullOrEmpty()

    fun decide(approve: Boolean) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            when (val r = store.decideTextSend(item, approve)) {
                TextDecision.Done -> phase = if (approve) TextHoldPhase.Sent else TextHoldPhase.Denied
                is TextDecision.Rejected -> phase = r.phase
                is TextDecision.Failed -> error = r.message
                is TextDecision.Closed -> { error = r.message; phase = TextHoldPhase.Closed }
            }
            busy = false
        }
    }

    ShellSheet(
        title = "Review",
        onDismiss = onClose,
        testTag = "inboxReview",
        trailing = SheetAction("Done", onClose, bold = true, testTag = "inboxReviewDone"),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("APPROVAL · TEXT", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Text("Send this text?", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    listOfNotNull(item.botName.takeIf { it.isNotBlank() }, if (isSms) "SMS" else "Messages").joinToString(" · "),
                    color = c.textSecondary, fontSize = 12.sp,
                )
            }
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral)
                    .border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(14.dp).testTag("inboxReviewText"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                HoldDetail("To", recipient ?: "Unknown chat")
                if (text?.isGroup == true) HoldDetail("Group", text.groupLabel?.takeIf { it.isNotBlank() } ?: "Group chat")
                // The whole text, never cut: what you read here is exactly what goes out.
                HoldDetail("Message", body ?: "The text could not be shown. Send stays off until you can read it.")
                if (phase == TextHoldPhase.Shown && left != null) HoldDetail("Expires", "in ${textHoldClock(left ?: 0)}")
            }
            when (phase) {
                TextHoldPhase.Sent -> HoldOutcome(DesignR.drawable.ph_check_circle_fill, AllternitStatic.StatusSuccess, "Approved. Your phone sends it now.")
                TextHoldPhase.Denied -> HoldOutcome(DesignR.drawable.ph_x, AllternitStatic.StatusError, "Not sent. Nothing was sent.")
                TextHoldPhase.Expired -> HoldOutcome(DesignR.drawable.ph_clock, c.textSecondary, "Expired. Nobody answered in 30 minutes, so nothing was sent.")
                TextHoldPhase.Changed -> HoldOutcome(DesignR.drawable.ph_arrows_down_up, AllternitStatic.StatusWarning, "Changed. The text moved since your bot asked, so nothing was sent. Open it again from your inbox to read the new text.")
                TextHoldPhase.ReviewRequired -> HoldOutcome(DesignR.drawable.ph_arrows_down_up, AllternitStatic.StatusWarning, "This text can only be sent from its full review screen. Open it from your inbox to read it first.")
                TextHoldPhase.Closed -> HoldOutcome(DesignR.drawable.ph_warning, AllternitStatic.StatusWarning, error.orEmpty())
                TextHoldPhase.Shown -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!canSend && left != 0L) Text("Send turns on when the whole text is showing.", color = c.textSecondary, fontSize = 13.sp)
                    error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                    TextHoldButtons(sendEnabled = canSend, busy = busy, onDontSend = { decide(false) }, onSend = { decide(true) })
                }
            }
        }
    }
}

/** Don't send (outlined) and Send (ink on paper in both themes), the iOS pair with the contract's words. */
@Composable
private fun TextHoldButtons(sendEnabled: Boolean, busy: Boolean, onDontSend: () -> Unit, onSend: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.fillNeutral).border(1.dp, c.borderSubtle, shape)
                .testTag("inboxReviewDeny").clickable(enabled = !busy, role = Role.Button, onClick = onDontSend),
            contentAlignment = Alignment.Center,
        ) { Text("Don't send", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
        Box(
            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.textPrimary.copy(alpha = if (sendEnabled) 1f else 0.28f))
                .testTag("inboxReviewApprove").clickable(enabled = sendEnabled && !busy, role = Role.Button, onClick = onSend)
                .semantics { if (!sendEnabled) stateDescription = "Turns on when the whole text is showing" },
            contentAlignment = Alignment.Center,
        ) { Text(if (busy) "Working…" else "Send", color = c.bgPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
    }
}
