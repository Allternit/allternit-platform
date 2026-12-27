package com.allternit.feature.push

import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.allternit.core.auth.AllternitAuth
import com.allternit.feature.chat.ChatBackends
import com.allternit.feature.chat.RuntimeCall
import java.net.URLEncoder
import java.util.TimeZone
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/**
 * The notification buttons that run without opening the app: Approve, Deny, Reply, Retry, Snooze (iOS
 * `NotificationActions.resolve` / `handle`). Same routes as the in-app inbox (`POST /api/v1/inbox/:id/:verb`
 * through the computer) and the bot chat (`POST /api/v1/agent-sessions/:id/messages`), with `surface:
 * "notification"`. Finishes within ~25 s (the receiver's goAsync window), then:
 * - done or already handled → the notification goes;
 * - changed (409) → replaced by "This changed. Review it again.";
 * - offline, signed out or failed → a follow-up line that opens the item.
 */
class NotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val action = intent.getStringExtra(EXTRA_ACTION) ?: return
        val tag = intent.getStringExtra(EXTRA_TAG).orEmpty()
        val title = intent.getStringExtra(EXTRA_TITLE).orEmpty()
        val data = PushNotifications.PASSED_KEYS.mapNotNull { k -> intent.getStringExtra("data.$k")?.let { k to it } }.toMap()
        val reply = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(PushNotifications.KEY_REPLY_TEXT)?.toString()
        val app = context.applicationContext
        val pending = goAsync()
        scope.launch {
            try {
                val result = try {
                    withTimeout(25_000) { resolve(app, action, data, reply, title) }
                } catch (_: TimeoutCancellationException) {
                    Result.Offline
                }
                apply(app, result, tag, title, data)
            } finally {
                pending.finish()
            }
        }
    }

    private enum class Result { Done, AlreadyHandled, Changed, Offline, SignedOut, Failed, Invalid, NeedsApp }

    /** Agent browser buttons (Deny, Continue, Stop) act on the run through the computer's ACI routes. */
    private suspend fun resolveAci(context: Context, action: String, data: Map<String, String>): Result {
        val approvalId = data["approval_id"].orEmpty()
        val runId = data["run_id"].orEmpty()
        val computerId = data["computer_id"] ?: data["computerId"]
        // "Click when done" on a one-app ask: only a person may answer it, so it carries the person's session.
        val askId = data["ask_id"]?.takeIf { it.isNotBlank() && action == PushNotifications.ACTION_CONTINUE }
        val (path, body) = when (action) {
            PushNotifications.ACTION_DENY -> if (approvalId.isEmpty()) return Result.Invalid else "/api/aci/handoff/${esc(approvalId)}/deny" to null
            PushNotifications.ACTION_CONTINUE -> when {
                computerId.isNullOrEmpty() -> return if (askId != null) Result.NeedsApp else Result.Invalid
                askId != null -> "/api/v1/computers/${esc(computerId)}/human-window" to buildJsonObject { put("ask_id", askId); put("action", "done") }.toString()
                else -> "/api/v1/computers/${esc(computerId)}/human-done" to "{}"
            }
            PushNotifications.ACTION_STOP -> if (runId.isEmpty()) return Result.Invalid else "/api/aci/stop/${esc(runId)}" to "{}"
            else -> return Result.Invalid
        }
        return AciPushCalls.post(context, path, body, data["runtimeId"] ?: computerId, asPerson = askId != null).let {
            when (it) {
                is RuntimeCall.Ok -> Result.Done
                is RuntimeCall.Http -> when (it.status) {
                    404, 409 -> Result.AlreadyHandled
                    403 -> if (askId != null) Result.NeedsApp else Result.SignedOut
                    401 -> Result.SignedOut
                    502, 503, 504 -> Result.Offline
                    else -> Result.Failed
                }
                else -> Result.Offline
            }
        }
    }

    /**
     * Control request buttons: `POST /api/v1/computers/:id/control/handoffs/:hid/accept|decline` (generated client). Allow
     * replaces the notification with "Allowed until 10:11 · Stop any time"; an answered or expired request just goes.
     */
    private suspend fun resolveControl(context: Context, action: String, data: Map<String, String>, title: String): Result {
        val computerId = data["computer_id"] ?: data["computerId"]
        val handoffId = data["handoff_id"]
        if (computerId.isNullOrBlank() || handoffId.isNullOrBlank()) return Result.Invalid
        AllternitAuth.start(context)
        if (AllternitAuth.tokenProvider.bearerToken().isNullOrBlank()) return Result.SignedOut
        val api = com.allternit.core.api.gen.AllternitApi(com.allternit.core.api.ApiClients.okHttp(bearer = AllternitAuth.tokenProvider), com.allternit.core.api.ApiConfig())
        val r = when (action) {
            PushNotifications.ACTION_ALLOW -> api.acceptComputerControlHandoff(computerId, handoffId)
            PushNotifications.ACTION_DECLINE -> api.declineComputerControlHandoff(computerId, handoffId)
            else -> return Result.Invalid
        }
        return when (r) {
            is com.allternit.core.api.ApiResult.Ok -> {
                val ends = r.value.grant?.endsAt?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() }
                if (action == PushNotifications.ACTION_ALLOW) {
                    val until = ends?.let { java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(it)) }
                    PushNotifications.followUp(context, if (until != null) "Allowed until $until · Stop any time in Allternit" else "Allowed · Stop any time in Allternit", title, data)
                }
                Result.Done
            }
            is com.allternit.core.api.ApiResult.HttpError -> when (r.status) {
                404, 409, 410 -> Result.AlreadyHandled
                401 -> Result.SignedOut
                403 -> Result.Failed
                502, 503, 504 -> Result.Offline
                else -> Result.Failed
            }
            is com.allternit.core.api.ApiResult.Network -> Result.Offline
            // The call went through; only the answer is newer than this build.
            is com.allternit.core.api.ApiResult.Decode -> Result.Done
        }
    }

    /** MCP event approval buttons (C6): `POST …/events/subscriptions/:subscription_id/runs/:run_id/(approve|deny)` on the push's own computer. */
    private suspend fun resolveMcpEvent(context: Context, action: String, data: Map<String, String>): Result {
        val call = McpEventPush.runCall(data["category"], action, data) ?: return Result.Invalid
        AllternitAuth.start(context)
        if (AllternitAuth.tokenProvider.bearerToken().isNullOrBlank()) return Result.SignedOut
        val runtime = data["runtimeId"] ?: data["runtime_id"]
        return when (val r = ChatBackends.create(context).runtimeJson("POST", call.path, "{}", targetRuntimeId = runtime)) {
            is RuntimeCall.Ok -> Result.Done
            is RuntimeCall.Http -> when (r.status) {
                404, 409 -> Result.AlreadyHandled
                401, 403 -> Result.SignedOut
                502, 503, 504 -> Result.Offline
                else -> Result.Failed
            }
            else -> Result.Offline
        }
    }

    private suspend fun resolve(context: Context, action: String, data: Map<String, String>, reply: String?, title: String): Result {
        if (data["kind"] == "control_request" || data["category"] == PushNotifications.CONTROL_REQUEST) return resolveControl(context, action, data, title)
        // Before the ACI check: an MCP approval also carries run_id.
        if (data["category"] == McpEventPush.MCP_EVENT_APPROVAL) return resolveMcpEvent(context, action, data)
        if (data["approval_id"] != null || data["run_id"] != null) return resolveAci(context, action, data)
        val inboxId = data["inboxId"].orEmpty()
        val sessionId = data["sessionId"] ?: data["threadSessionId"]
        // A held text, call or email is approved only on its full review sheet; a stale or forged Approve is refused here too.
        if (action == PushNotifications.ACTION_APPROVE && !PushNotifications.approvesInline(data)) return Result.Invalid
        val (path, body) = when (action) {
            PushNotifications.ACTION_APPROVE -> inboxPath(inboxId, "approve") to buildJsonObject {
                put("surface", "notification")
                data["contentHash"]?.takeIf { it.isNotBlank() }?.let { put("contentHash", it) }
            }
            PushNotifications.ACTION_DENY -> inboxPath(inboxId, "approve") to buildJsonObject {
                put("decision", "deny")
                put("surface", "notification")
            }
            PushNotifications.ACTION_RETRY -> inboxPath(inboxId, "retry") to JsonObject(emptyMap())
            PushNotifications.ACTION_SNOOZE -> inboxPath(inboxId, "snooze") to buildJsonObject { put("minutes", 60) }
            PushNotifications.ACTION_REPLY -> {
                val text = reply?.trim().orEmpty()
                if (sessionId.isNullOrBlank() || text.isEmpty()) return Result.Invalid
                "/api/v1/agent-sessions/${esc(sessionId)}/messages" to buildJsonObject {
                    put("text", text)
                    putJsonObject("metadata") { put("time_zone", TimeZone.getDefault().id) }
                }
            }
            else -> return Result.Invalid
        }
        if (action != PushNotifications.ACTION_REPLY && inboxId.isEmpty()) return Result.Invalid
        // A cold process (the app was closed): start auth so the bearer is there.
        AllternitAuth.start(context)
        if (AllternitAuth.tokenProvider.bearerToken().isNullOrBlank()) return Result.SignedOut
        val proof = if (action == PushNotifications.ACTION_APPROVE) com.allternit.feature.chat.personProof() else emptyMap()
        val r = ChatBackends.create(context).runtimeJson("POST", path, body.toString(), targetRuntimeId = data["runtimeId"], headers = proof)
        if (action == PushNotifications.ACTION_APPROVE || action == PushNotifications.ACTION_DENY || action == PushNotifications.ACTION_RETRY) {
            com.allternit.feature.chat.sendProblem(r, approve = action != PushNotifications.ACTION_DENY)?.let {
                // The computer's own sentence; the original stays only while it can still be answered.
                PushNotifications.followUp(context, it.message, title, data)
                return if (it.isClosed) Result.AlreadyHandled else Result.Invalid
            }
        }
        return when (r) {
            is RuntimeCall.Ok -> Result.Done
            is RuntimeCall.Http -> when (r.status) {
                404 -> Result.AlreadyHandled
                409 -> Result.Changed
                401, 403 -> Result.SignedOut
                502, 503, 504 -> Result.Offline
                else -> Result.Failed
            }
            RuntimeCall.NoComputer -> Result.Offline
            else -> Result.Offline
        }
    }

    private fun apply(context: Context, result: Result, tag: String, title: String, data: Map<String, String>) {
        when (result) {
            Result.Done, Result.AlreadyHandled -> PushNotifications.cancel(context, tag)
            Result.Changed -> {
                PushNotifications.cancel(context, tag)
                PushNotifications.followUp(context, "This changed. Review it again.", title, data)
            }
            Result.Offline -> PushNotifications.followUp(context, "Your computer is offline. Open Allternit to retry.", title, data)
            Result.SignedOut -> PushNotifications.followUp(context, "Open Allternit to sign in, then try again.", title, data)
            Result.Failed -> PushNotifications.followUp(context, "That didn't go through. Open Allternit to try again.", title, data)
            Result.Invalid -> Unit
            Result.NeedsApp -> PushNotifications.followUp(context, "Open Allternit and click when done there.", title, data)
        }
    }

    private fun inboxPath(id: String, verb: String) = "/api/v1/inbox/${esc(id)}/$verb"

    private fun esc(s: String) = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    companion object {
        const val EXTRA_ACTION = "com.allternit.push.action"
        const val EXTRA_TAG = "com.allternit.push.tag"
        const val EXTRA_TITLE = "com.allternit.push.title"
        private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    }
}
