package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.allternit.core.design.R as DesignR

/*
 * The held Mac write review (contract device-mac, sections 6 and 8). Same sheet as the text hold: the plain method
 * name and every param on screen, then Approve / Deny. Approve posts `surface: "android_sheet"` and the `payloadHash`
 * shown, on the same inbox approve route. Approval happens only here, never from a notification.
 */

/** Plain name for a held Mac method; an unknown method reads as a Mac change. */
internal fun deviceWriteTitle(method: String?): String = when (method.orEmpty().removePrefix("device.").lowercase()) {
    "calendar.create", "calendar_create", "mac_calendar_create" -> "Create calendar event"
    "calendar.delete", "calendar_delete", "mac_calendar_delete" -> "Delete calendar event"
    "reminders.create", "reminders_create", "mac_reminders_create" -> "Create reminder"
    "reminders.update", "reminders_update", "mac_reminders_update" -> "Update reminder"
    else -> "Change on your Mac"
}

/** Every param as a label/value line, nested values flattened to text; nothing is dropped. */
internal fun deviceWriteRows(params: JsonObject): List<Pair<String, String>> = params.entries.map { (k, v) -> k to deviceWriteValue(v) }

private fun deviceWriteValue(v: kotlinx.serialization.json.JsonElement): String = when (v) {
    JsonNull -> "none"
    is JsonPrimitive -> v.content
    is JsonArray -> v.joinToString(", ") { deviceWriteValue(it) }
    is JsonObject -> v.entries.joinToString("; ") { (k, x) -> "$k: ${deviceWriteValue(x)}" }
}

/** Approve (with the shown hash) or Deny, on the inbox approve route. A 409 maps to a plain phase. */
internal suspend fun InboxStore.decideDeviceWrite(item: InboxItem, approve: Boolean): TextDecision {
    val escaped = java.net.URLEncoder.encode(item.id, "UTF-8").replace("+", "%20")
    val body = kotlinx.serialization.json.buildJsonObject {
        if (!approve) put("decision", kotlinx.serialization.json.JsonPrimitive("deny"))
        put("surface", kotlinx.serialization.json.JsonPrimitive("android_sheet"))
        if (approve) (item.payloadHash ?: item.deviceWrite?.payloadHash)?.takeIf { it.isNotEmpty() }?.let { put("payloadHash", kotlinx.serialization.json.JsonPrimitive(it)) }
    }
    val r = backend.runtimeJson("POST", "/api/v1/inbox/$escaped/approve", body.toString(), headers = if (approve) com.allternit.feature.chat.personProof() else emptyMap())
    com.allternit.feature.chat.sendProblem(r, approve)?.let { return if (settle(item.id, it)) TextDecision.Closed(it.message) else TextDecision.Failed(it.message) }
    return when (r) {
        is com.allternit.feature.chat.RuntimeCall.Ok -> TextDecision.Done.also { removeLocally(item.id) }
        is com.allternit.feature.chat.RuntimeCall.Http -> when (r.status) {
            409 -> TextDecision.Rejected(textHoldPhaseFor(r.code ?: r.message))
            404 -> TextDecision.Rejected(TextHoldPhase.Expired)
            else -> TextDecision.Failed(statusSentence(r.status) ?: "Couldn't answer that. Try again.")
        }
        com.allternit.feature.chat.RuntimeCall.NoComputer -> TextDecision.Failed(NoComputerCopy.DETAIL)
        is com.allternit.feature.chat.RuntimeCall.Failed -> TextDecision.Failed(r.message)
    }
}

@Composable
internal fun DeviceWriteReviewSheet(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val write = item.deviceWrite
    var phase by remember(item.id) { mutableStateOf(TextHoldPhase.Shown) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val expiresAt = item.expiresAt ?: write?.expiresAt
    var left by remember(item.id) { mutableStateOf(textHoldSecondsLeft(expiresAt)) }
    LaunchedEffect(item.id, phase) {
        while (phase == TextHoldPhase.Shown) {
            left = textHoldSecondsLeft(expiresAt)
            if (left == 0L) { phase = TextHoldPhase.Expired; break }
            delay(1_000)
        }
    }
    val canApprove = phase == TextHoldPhase.Shown && write != null && !(item.payloadHash ?: write.payloadHash).isNullOrEmpty()

    fun decide(approve: Boolean) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            when (val r = store.decideDeviceWrite(item, approve)) {
                TextDecision.Done -> phase = if (approve) TextHoldPhase.Sent else TextHoldPhase.Denied
                is TextDecision.Rejected -> phase = r.phase
                is TextDecision.Failed -> error = r.message
                is TextDecision.Closed -> { error = r.message; phase = TextHoldPhase.Closed }
            }
            busy = false
        }
    }

    ShellSheet(title = "Review", onDismiss = onClose, testTag = "inboxReview", trailing = SheetAction("Done", onClose, bold = true, testTag = "inboxReviewDone")) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("APPROVAL · MAC", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Text(deviceWriteTitle(write?.method), color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text(listOfNotNull(item.botName.takeIf { it.isNotBlank() }, "Your Mac").joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
            }
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral)
                    .border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(14.dp).testTag("inboxReviewDeviceWrite"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (write == null) HoldDetail("Details", "The change could not be shown. Approve stays off until you can read it.")
                else deviceWriteRows(write.params).forEach { (k, v) -> HoldDetail(k, v) }
                if (phase == TextHoldPhase.Shown && left != null) HoldDetail("Expires", "in ${textHoldClock(left ?: 0)}")
            }
            when (phase) {
                TextHoldPhase.Sent -> HoldOutcome(DesignR.drawable.ph_check_circle_fill, AllternitStatic.StatusSuccess, "Approved. Your Mac makes the change now.")
                TextHoldPhase.Denied -> HoldOutcome(DesignR.drawable.ph_x, AllternitStatic.StatusError, "Denied. Nothing was changed.")
                TextHoldPhase.Expired -> HoldOutcome(DesignR.drawable.ph_clock, c.textSecondary, "Expired. Nobody answered in time, so nothing was changed.")
                TextHoldPhase.Changed -> HoldOutcome(DesignR.drawable.ph_arrows_down_up, AllternitStatic.StatusWarning, "Changed. The request moved since your bot asked, so nothing was changed. Open it again from your inbox to read the new one.")
                TextHoldPhase.ReviewRequired -> HoldOutcome(DesignR.drawable.ph_arrows_down_up, AllternitStatic.StatusWarning, "This change can only be approved from its full review screen. Open it from your inbox to read it first.")
                TextHoldPhase.Closed -> HoldOutcome(DesignR.drawable.ph_warning, AllternitStatic.StatusWarning, error.orEmpty())
                TextHoldPhase.Shown -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!canApprove && left != 0L) Text("Approve turns on when the whole change is showing.", color = c.textSecondary, fontSize = 13.sp)
                    error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                    val shape = RoundedCornerShape(12.dp)
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Box(
                            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.fillNeutral).border(1.dp, c.borderSubtle, shape)
                                .testTag("inboxReviewDeny").clickable(enabled = !busy, role = Role.Button) { decide(false) },
                            contentAlignment = Alignment.Center,
                        ) { Text("Deny", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
                        Box(
                            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.textPrimary.copy(alpha = if (canApprove) 1f else 0.28f))
                                .testTag("inboxReviewApprove").clickable(enabled = canApprove && !busy, role = Role.Button) { decide(true) },
                            contentAlignment = Alignment.Center,
                        ) { Text(if (busy) "Working…" else "Approve", color = c.bgPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
                    }
                }
            }
        }
    }
}
