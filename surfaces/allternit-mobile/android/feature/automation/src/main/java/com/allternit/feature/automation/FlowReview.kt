package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.chat.ChatBackend
import kotlinx.coroutines.launch

/*
 * The review of what a task wants to send or change (contract section 6). Everything is on screen in full: every item,
 * who it goes to, the whole text, the account it goes out from and, for a call, who, why and the longest length. It is
 * the only place in the app that can say yes to a task, and it sends back the hash of what it showed.
 *
 * Opening it also gets texts from the person's own Android or iPhone ready on the computer (`prepare`), so the one yes
 * here is the only question: no second review follows for the same text.
 */
@Composable
fun AutomationReviewSheet(backend: ChatBackend, approvalId: String, onAnswered: () -> Unit = {}, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val client = remember(backend) { FlowClient(backend) }
    var shown by remember(approvalId) { mutableStateOf<Approval?>(null) }
    /** Where this copy came from: the yes goes back to the same place. */
    var place by remember(approvalId) { mutableStateOf(FlowClient.Place.Computer) }
    var loadError by remember(approvalId) { mutableStateOf<String?>(null) }
    var notice by remember(approvalId) { mutableStateOf<String?>(null) }
    var busy by remember(approvalId) { mutableStateOf(false) }
    var checking by remember(approvalId) { mutableStateOf(false) }
    var sendingBack by remember(approvalId) { mutableStateOf(false) }
    var note by remember(approvalId) { mutableStateOf("") }
    var again by remember(approvalId) { mutableIntStateOf(0) }

    /** Reads it from the computer, or the account's copy when the computer is off. */
    suspend fun read(): String? {
        var r = client.openApproval(approvalId, FlowClient.Place.Computer)
        var from = FlowClient.Place.Computer
        if (r is FlowResult.Fail && r.why == Why.NoComputer) {
            from = FlowClient.Place.Account
            r = client.openApproval(approvalId, from)
        } else if (r is FlowResult.Fail && r.why == Why.Refused) {
            // Already answered, or a phone that can't be reached yet: it can still be read.
            val plain = client.readApproval(approvalId, from)
            if (plain is FlowResult.Ok) { if (plain.value.state == "pending") notice = r.message; r = plain }
        }
        return when (val x = r) { is FlowResult.Ok -> { place = from; shown = x.value; null }; is FlowResult.Fail -> x.message }
    }

    LaunchedEffect(approvalId, again) { loadError = null; loadError = read() }

    /** Asks the computer again who a chat is, keeping what is on screen. */
    fun checkAgain() {
        if (busy) return
        busy = true
        checking = true
        notice = null
        scope.launch {
            read()?.let { notice = it }
            if (notice == null && shown?.unnamedChat == true) notice = "Still no name for this chat."
            checking = false
            busy = false
        }
    }

    fun decide(decision: String) {
        val a = shown ?: return
        if (busy || a.state != "pending" || (decision == "approve" && !a.whole)) return
        busy = true
        notice = null
        scope.launch {
            when (val r = client.decide(a.id, decision, a.hash, note.takeIf { decision == "send_back" }, place)) {
                is FlowResult.Ok -> {
                    shown = r.value
                    sendingBack = false
                    Haptics.perform(view, if (decision == "approve") Haptics.Kind.Success else Haptics.Kind.Tap)
                    onAnswered()
                }
                is FlowResult.Fail -> {
                    // Read it again, never answer again by itself: what is on screen now may not be what was asked.
                    val why = read()
                    notice = if (why == null && shown?.state != "pending") null else r.message
                    if (shown?.state != "pending") onAnswered()
                }
            }
            busy = false
        }
    }

    LibrarySheet(
        title = "Review", testTag = "automationReview", onDismiss = onClose,
        trailing = LibrarySheetAction("Close", bold = true, testTag = "automationReviewClose", onClick = onClose),
    ) {
        val a = shown
        when {
            a == null && loadError != null -> Box(Modifier.fillMaxWidth().padding(20.dp)) { ErrorState("Couldn't open this", loadError.orEmpty(), { again++ }) }
            a == null -> Box(Modifier.fillMaxWidth().height(220.dp)) { Loading() }
            else -> {
                Column(
                    Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(a.title, color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
                        if (a.automationName.isNotBlank()) Text("From ${a.automationName}", color = c.textSecondary, fontSize = 14.sp)
                    }
                    if (a.test) NoticeLine("This is a test. Nothing is sent, whatever you answer.", error = false)
                    if (place == FlowClient.Place.Account && a.state == "pending") NoticeLine("Your computer is off. Your answer is kept and used when it comes back.", error = false)
                    a.items.forEachIndexed { i, item -> ReviewItem(i + 1, a.items.size, item) }
                    if (a.unnamedChat && a.state == "pending") NoticeLine(
                        "Approve is off because this chat has no name yet, so you can't see who gets the text. Open Allternit on that phone, then check again. Don't send and Send back still work.",
                        action = if (checking) "Checking…" else "Check again", onAction = { checkAgain() },
                    )
                    else if (a.profileChanged && a.state == "pending") NoticeLine("Approve is off because your business profile changed since this was asked. Choose Don't send, then run the task again.")
                    else if (!a.whole && a.state == "pending") NoticeLine("A part of this can't be shown here, so it can't be approved here. Update Allternit, or answer it on your computer.")
                    if (a.state != "pending") Outcome(a)
                }
                if (a.state == "pending") Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    // The server's own lines, word for word, right above the buttons.
                    // Without an Approve there is no yes to keep.
                    a.notices.filter { a.whole || "this yes is kept" !in it }.forEach { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("automationReviewNotice")) }
                    a.expiresAt?.let { at -> CronWords.nextLabel(at)?.let { Text("Answer before $it. After that it stops.", color = c.textSecondary, fontSize = 13.sp) } }
                    notice?.let { NoticeLine(it) }
                    if (sendingBack) {
                        LibraryField("What should change?", note, "Say what to do differently", "automationReviewNote", singleLine = false, minHeight = 80) { note = it.take(2000) }
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            FootButton("Cancel", "automationReviewBackCancel", filled = false, enabled = !busy) { sendingBack = false }
                            FootButton(if (busy) "Sending back…" else "Send back", "automationReviewBack", filled = true, enabled = !busy && note.isNotBlank()) { decide("send_back") }
                        }
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            FootButton("Don't send", "automationReviewReject", filled = false, enabled = !busy) { decide("reject") }
                            FootButton(if (busy && !checking) "Working…" else "Approve", "automationReviewApprove", filled = true, enabled = !busy && a.whole) { decide("approve") }
                        }
                        if (a.canSendBack) Row { FootButton("Send back with a note", "automationReviewSendBack", filled = false, enabled = !busy) { sendingBack = true } }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReviewItem(n: Int, of: Int, item: ApprovalItem) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(16.dp)
    val kind = when (item.kind) { "text" -> "Text"; "call" -> "Call"; else -> "App action" }
    Column(
        Modifier.fillMaxWidth().clip(shape).background(c.fillNeutral).border(1.dp, c.borderSubtle, shape).padding(14.dp).testTag("automationReviewItem$n"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(if (of > 1) "$kind $n of $of" else kind, color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.semantics { heading() })
        Approval.rows(item).forEach { (label, value) ->
            Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { }, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(label, color = c.textSecondary, fontSize = 12.sp)
                Text(value, color = c.textPrimary, fontSize = 15.sp, lineHeight = 21.sp)
            }
        }
    }
}

/** How it ended. */
@Composable
private fun Outcome(a: Approval) {
    val until = a.validUntil?.let { CronWords.nextLabel(it) }
    NoticeLine(
        when (a.state) {
            "approved" -> if (a.test) "Approved. This was a test, so nothing is sent." else "Approved." + (until?.let { " This yes is kept until $it." } ?: "")
            "rejected" -> "You said no. Nothing was sent, and the run stopped."
            "sent_back" -> "Sent back" + (a.note?.takeIf { it.isNotBlank() }?.let { " with your note: $it" } ?: ".")
            "expired" -> "Nobody answered in time, so nothing was sent."
            "cancelled" -> "This was cancelled. Nothing was sent."
            else -> "This was already answered."
        },
        error = false,
    )
}
