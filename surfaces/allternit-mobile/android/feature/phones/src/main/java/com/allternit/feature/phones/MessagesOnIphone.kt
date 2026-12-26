package com.allternit.feature.phones

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import java.time.OffsetDateTime
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/*
 * "Messages on your iPhone" (Native Bridge step A1, contract section 5.1; under Phone control). A read-only view of
 * the chats each agent can use and the recent activity, with Revoke per agent. Access only shrinks here: adding chats,
 * or turning on sending, happens on the iPhone (D4). Message text and contact names are never shown or fetched; the
 * phone shares ids, so this screen counts chats. Calls /api/v1/phone-messages/{grants,activity,grants/:principal/revoke}.
 */

/** One agent's grant as the runtime mirrors it from the iPhone. */
internal data class MessageGrant(val principal: String, val canRead: Boolean, val canSend: Boolean, val canAttachments: Boolean, val chats: Int, val revoked: Boolean)

/** One metadata-only activity line. */
internal data class MessageActivity(val id: String, val principal: String, val kind: String, val at: String)

internal sealed interface MessagesLoad {
    /** [taskNames] is task id to name, for `workflow:` principals. */
    data class Ok(val grants: List<MessageGrant>, val activity: List<MessageActivity>, val taskNames: Map<String, String> = emptyMap()) : MessagesLoad
    /** 404 not_enabled: the Native Bridge flag is off for this account. */
    data object NotEnabled : MessagesLoad
    data object NoComputer : MessagesLoad
    data class Failed(val message: String) : MessagesLoad
}

internal fun grantFrom(o: JsonObject): MessageGrant? {
    val principal = o.str("principal") ?: return null
    val ids = o["conversation_ids"] as? JsonArray ?: o["conversationIds"] as? JsonArray
    return MessageGrant(
        principal = principal,
        canRead = o.bool("can_read") ?: o.bool("canRead") ?: false,
        canSend = o.bool("can_send") ?: o.bool("canSend") ?: false,
        canAttachments = o.bool("can_attachments") ?: o.bool("canAttachments") ?: false,
        chats = ids?.size ?: 0,
        revoked = o.bool("revoked") ?: false,
    )
}

/** Task id to name, from `GET /api/v1/automation/flows`. */
internal fun taskNamesFrom(body: JsonElement?): Map<String, String> = body.listUnder("automations").mapNotNull { row ->
    val d = row.child("definition")
    val id = d.str("id") ?: return@mapNotNull null
    val name = d.str("name")?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
    id to name
}.toMap()

/** "bot:abc" and "local:gizzi" are ids, not names: show the word after the colon, capitalised. A task shows its name, never its id. */
internal fun principalLabel(principal: String, taskNames: Map<String, String> = emptyMap()): String {
    val kind = principal.substringBefore(':', "")
    val name = principal.substringAfter(':', principal)
    return when {
        principal == "local:gizzi" -> "Gizzi"
        principal == "local:desktop" -> "Allternit Desktop"
        kind == "bot" -> "Bot $name"
        kind == "mcp" -> "Connected app $name"
        kind == "workflow" -> taskNames[name] ?: "Automation task"
        else -> name.replaceFirstChar { it.uppercase() }
    }
}

/** Plain words for an activity kind (contract section 6.2). */
internal fun activityWords(kind: String): String = when (kind) {
    "send.requested" -> "Asked to send a text"
    "send.approved" -> "A text was approved"
    "send.denied" -> "A text was not sent"
    "send.cancelled" -> "A text was cancelled"
    "send.expired" -> "A text expired"
    "send.updated" -> "A text changed state"
    "send.resolved" -> "You settled a text"
    "access.mirrored" -> "Access synced from your iPhone"
    "access.reduced" -> "Access reduced"
    else -> "Activity"
}

internal fun activityAgo(iso: String, now: Long = System.currentTimeMillis()): String {
    val at = runCatching { OffsetDateTime.parse(iso).toInstant().toEpochMilli() }.getOrNull() ?: return ""
    val m = ((now - at) / 60_000).coerceAtLeast(0)
    return when {
        m < 1 -> "now"
        m < 60 -> "${m}m ago"
        m < 60 * 24 -> "${m / 60}h ago"
        else -> "${m / (60 * 24)}d ago"
    }
}

internal suspend fun ChatBackend.messagesLoad(): MessagesLoad {
    val grants = when (val r = runtimeJson("GET", "/api/v1/phone-messages/grants")) {
        is RuntimeCall.Ok -> r.body.listUnder("grants").mapNotNull(::grantFrom)
        RuntimeCall.NoComputer -> return MessagesLoad.NoComputer
        is RuntimeCall.Http -> return if (r.status == 404) MessagesLoad.NotEnabled else MessagesLoad.Failed(httpWords(r.status))
        is RuntimeCall.Failed -> return MessagesLoad.Failed(r.message)
    }
    // Activity is a nicety: if it fails the grants still show.
    val activity = (runtimeJson("GET", "/api/v1/phone-messages/activity?limit=20") as? RuntimeCall.Ok)?.body.listUnder("activity").mapNotNull { o ->
        MessageActivity(o.str("id") ?: return@mapNotNull null, o.str("principal").orEmpty(), o.str("kind").orEmpty(), o.str("at").orEmpty())
    }.orEmpty()
    // Task names are asked for only when a task is listed. Without them it reads "Automation task".
    val hasTask = grants.any { it.principal.startsWith("workflow:") } || activity.any { it.principal.startsWith("workflow:") }
    val names = if (hasTask) taskNamesFrom((runtimeJson("GET", "/api/v1/automation/flows") as? RuntimeCall.Ok)?.body) else emptyMap()
    return MessagesLoad.Ok(grants, activity, names)
}

/** Revoke one agent's access (reduce only). Null = done, else the plain reason. */
internal suspend fun ChatBackend.messagesRevoke(principal: String): String? =
    when (val r = runtimeJson("POST", "/api/v1/phone-messages/grants/${LibraryNet.escape(principal)}/revoke", "{}")) {
        is RuntimeCall.Ok -> null
        RuntimeCall.NoComputer -> "Connect a computer to change this."
        is RuntimeCall.Http -> httpWords(r.status)
        is RuntimeCall.Failed -> r.message
    }

private fun httpWords(status: Int): String = when (status) {
    401 -> "Sign in again to continue."
    403 -> "You don't have access to that."
    408, 504 -> "That took too long. Try again."
    409 -> "Your iPhone isn't answering. Open Allternit on it, then try again."
    in 500..599 -> "Something went wrong on our side. Try again."
    else -> "Couldn't load that. Try again."
}

@Composable
fun MessagesOnIphoneScreen(host: PhonesHost, onBack: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var load by remember { mutableStateOf<MessagesLoad?>(null) }
    var attempt by remember { mutableStateOf(0) }
    var confirm by remember { mutableStateOf<MessageGrant?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var taskNames by remember { mutableStateOf(emptyMap<String, String>()) }
    LaunchedEffect(host.signedIn, attempt) {
        if (!host.signedIn) return@LaunchedEffect
        load = null
        load = host.backend.messagesLoad()
        (load as? MessagesLoad.Ok)?.let { taskNames = it.taskNames }
    }
    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().navigationBarsPadding().testTag("messagesOnIphone")) {
        LibraryHeader(title = "Messages on your iPhone", onBack = onBack, backTag = "messagesOnIphoneBack")
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text("Chats your agents can read", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            Text("Your iPhone decides which chats each agent can use. You can only turn access off from here. Add chats on your iPhone.", color = c.textSecondary, fontSize = 14.sp)
            val l = load
            when {
                !host.signedIn -> {
                    Text("Sign in to see this.", color = c.textSecondary, fontSize = 14.sp)
                    Pill("Sign in", "messagesOnIphoneSignIn", onClick = host.openSignIn)
                }
                l == null -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.textSecondary)
                    Text("Checking your iPhone's sharing…", color = c.textSecondary, fontSize = 14.sp)
                }
                l is MessagesLoad.NotEnabled -> Text("Messages on your iPhone isn't turned on for your account yet.", color = c.textSecondary, fontSize = 14.sp)
                l is MessagesLoad.NoComputer -> Text("Connect a computer or start Allternit Cloud to see this.", color = c.textSecondary, fontSize = 14.sp)
                l is MessagesLoad.Failed -> {
                    Text(l.message, color = AllternitStatic.StatusError, fontSize = 14.sp)
                    Pill("Try again", "messagesOnIphoneRetry") { attempt++ }
                }
                l is MessagesLoad.Ok -> {
                    error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                    val live = l.grants.filter { !it.revoked && (it.canRead || it.canSend || it.canAttachments) }
                    if (live.isEmpty()) Text("No agent can read your iPhone's messages. To share chats, open Allternit on your iPhone.", color = c.textSecondary, fontSize = 14.sp)
                    live.forEach { g ->
                        Column(Modifier.fillMaxWidth().testTag("messagesGrant_${g.principal}"), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(principalLabel(g.principal, taskNames), color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                            Text("${if (g.chats == 1) "1 chat" else "${g.chats} chats"} shared" + if (g.canAttachments) " · attachments" else "", color = c.textSecondary, fontSize = 13.sp)
                            Text(if (g.canSend) "Send texts (asks you every time)" else "Read only", color = c.textSecondary, fontSize = 13.sp)
                            Pill("Revoke", "messagesRevoke_${g.principal}", danger = true) { confirm = g }
                        }
                    }
                    Text("Recent activity", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 8.dp))
                    if (l.activity.isEmpty()) Text("Nothing yet.", color = c.textSecondary, fontSize = 13.sp)
                    l.activity.forEach { a ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(listOf(activityWords(a.kind), a.principal.takeIf { it.isNotBlank() }?.let { principalLabel(it, taskNames) }).filterNotNull().joinToString(" · "), color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                            Text(activityAgo(a.at), color = c.textSecondary, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
    confirm?.let { g ->
        AlertDialog(
            onDismissRequest = { confirm = null },
            title = { Text("Turn off access for ${principalLabel(g.principal, taskNames)}?") },
            text = { Text("It can no longer read your iPhone's messages. To give access back, add chats on your iPhone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = null
                    scope.launch {
                        error = host.backend.messagesRevoke(g.principal)
                        attempt++
                    }
                }, modifier = Modifier.testTag("messagesConfirmRevoke")) { Text("Revoke", color = AllternitStatic.StatusError) }
            },
            dismissButton = { TextButton(onClick = { confirm = null }) { Text("Cancel") } },
        )
    }
}
