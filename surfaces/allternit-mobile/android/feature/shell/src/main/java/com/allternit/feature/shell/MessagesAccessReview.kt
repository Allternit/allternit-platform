package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.RuntimeCall
import java.net.URLEncoder
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/*
 * "Grant messages access" (Native Bridge B3 card, contract section 6.1): an outside app asks to read your iPhone
 * Messages. Access is widened only on the iPhone (D4), so this row and sheet are review-only: the app, the scopes and
 * the time left, then Deny. There is no Approve here and none on its notification. A 409 `widen_on_phone` shows the
 * same words as the sheet's note.
 */

internal const val WIDEN_ON_PHONE_TEXT = "Open Allternit on your iPhone to choose chats and allow."

/** True for the runtime's `widen_on_phone` refusal (a 409 per the brief, a 403 per the contract's route table). */
internal fun isWidenOnPhone(code: String?, message: String?): Boolean =
    "widen_on_phone" in (code.orEmpty() + " " + message.orEmpty()).lowercase()

/** Plain words for a scope (contract section 6.1). */
internal fun accessScopeWords(scope: String): String = when (scope) {
    "messages:read" -> "Read your chats"
    "messages:draft" -> "Draft texts"
    "messages:send" -> "Send texts (asks you every time)"
    "messages:attachments" -> "See attachments"
    else -> scope
}

/** Deny the ask. Null = closed (or already gone); else the plain reason. */
internal suspend fun InboxStore.denyMessagesAccess(item: InboxItem): String? {
    val escaped = URLEncoder.encode(item.id, "UTF-8").replace("+", "%20")
    val body = buildJsonObject {
        put("decision", "deny")
        put("surface", "android_sheet")
    }
    return when (val r = backend.runtimeJson("POST", "/api/v1/inbox/$escaped/approve", body.toString())) {
        is RuntimeCall.Ok -> null.also { removeLocally(item.id) }
        is RuntimeCall.Http -> when {
            isWidenOnPhone(r.code, r.message) -> WIDEN_ON_PHONE_TEXT
            r.status == 404 -> null.also { removeLocally(item.id) }
            r.status == 409 -> "This ask already ended. Pull to refresh your inbox."
            else -> statusSentence(r.status) ?: "Couldn't answer that. Try again."
        }
        RuntimeCall.NoComputer -> NoComputerCopy.DETAIL
        is RuntimeCall.Failed -> r.message
    }
}

@Composable
internal fun MessagesAccessSheet(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val access = item.messagesAccess
    var denied by remember(item.id) { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val left = textHoldSecondsLeft(item.expiresAt ?: access?.expiresAt)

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
                Text("APPROVAL · MESSAGES", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Text("Grant messages access", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text("An app outside Allternit asks to use your iPhone's Messages.", color = c.textSecondary, fontSize = 12.sp)
            }
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral)
                    .border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(14.dp).testTag("inboxReviewAccess"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                HoldDetail("App", access?.client?.takeIf { it.isNotBlank() } ?: "An app")
                val scopes = access?.scopes.orEmpty()
                HoldDetail("Wants", if (scopes.isEmpty()) "Your Messages" else scopes.joinToString("\n") { accessScopeWords(it) })
                if (left != null && !denied) HoldDetail("Expires", if (left == 0L) "now" else "in ${textHoldClock(left)}")
            }
            if (denied) {
                HoldOutcome(DesignR.drawable.ph_x, AllternitStatic.StatusError, "Denied. The app got no access to your Messages.")
            } else {
                // The only way to allow it is on the iPhone: no Approve here.
                HoldOutcome(DesignR.drawable.ph_arrows_down_up, c.textSecondary, WIDEN_ON_PHONE_TEXT)
                error?.takeIf { it != WIDEN_ON_PHONE_TEXT }?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                Box(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                        .border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))
                        .testTag("inboxReviewDeny")
                        .clickable(enabled = !busy, role = Role.Button) {
                            busy = true
                            error = null
                            scope.launch {
                                error = store.denyMessagesAccess(item)
                                if (error == null) denied = true
                                busy = false
                            }
                        },
                    contentAlignment = Alignment.Center,
                ) { Text(if (busy) "Working…" else "Deny", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
            }
        }
    }
}
