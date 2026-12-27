package com.allternit.feature.push

import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.launch

/**
 * FCM entry point (iOS AppDelegate `didRegisterForRemoteNotificationsWithDeviceToken` and the APNs alert itself).
 * cloud-api sends data-only messages (routes/fcm.rs), so this runs for every push, foreground or not, and
 * [PushNotifications] builds the notification with the iOS category's buttons.
 */
class AllternitMessagingService : FirebaseMessagingService() {
    private val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.IO)

    override fun onNewToken(token: String) {
        AllternitPush.onNewToken(applicationContext, token)
    }

    private fun refreshSystemSurfaces() {
        val app = applicationContext
        scope.launch {
            val snap = runCatching { com.allternit.feature.system.StatusSync.refresh(app) }.getOrNull()
            LiveRunNotification.update(app, snap)
        }
    }

    /**
     * Backend step 2.8 sends `{type:"computer_alert", computerId, rule, value}` (value = percent for cpu/disk, minutes for
     * offline). When the push has no title/body of its own, say it in plain words (same sentences as the console's
     * Needs attention). One notification per computer and rule, so a newer one replaces the older.
     */
    private fun withComputerAlertText(data: Map<String, String>): Map<String, String> {
        if (data["type"] != "computer_alert") return data
        val value = data["value"]?.toDoubleOrNull()?.toInt()
        val (title, body) = when (data["rule"]) {
            "offline" -> "A computer is offline" to (if (value != null) "It has been offline for $value minutes." else "It is offline.")
            "cpu" -> "A computer is busy" to (if (value != null) "CPU is at $value%." else "CPU is high.")
            "disk" -> "A computer is running out of space" to (if (value != null) "Disk is $value% full." else "Disk is almost full.")
            else -> "Computer alert" to "A computer needs a look."
        }
        return data.toMutableMap().apply {
            if (get("title").isNullOrBlank()) put("title", title)
            if (get("body").isNullOrBlank()) put("body", body)
            if (get("tag").isNullOrBlank()) put("tag", "computer-alert-${data["computerId"].orEmpty()}-${data["rule"].orEmpty()}")
        }
    }

    /**
     * Agent browser pushes (CONTRACT.md): `kind` is `aci_approval`, `aci_human` or `aci_blocked`. They get their
     * category (buttons), one notification per run, the computer id the deep link needs, and plain-words text when
     * the push has none. Never carries a credential value, only its name and domain.
     */
    private fun withAciText(raw: Map<String, String>): Map<String, String> {
        val kind = raw["kind"] ?: raw["type"]
        val category = when (kind) {
            "aci_approval" -> PushNotifications.ACI_APPROVAL
            "aci_human" -> PushNotifications.ACI_HUMAN
            "aci_blocked" -> PushNotifications.ACI_BLOCKED
            else -> return raw
        }
        val data = withInnerAciKeys(raw)
        val out = data.toMutableMap()
        out["category"] = category
        if (out["computerId"].isNullOrBlank()) data["computer_id"]?.let { out["computerId"] = it }
        if (out["url"].isNullOrBlank() && !data["computer_id"].isNullOrBlank() && !data["run_id"].isNullOrBlank()) {
            out["url"] = "/computers/${data["computer_id"]}?run=${data["run_id"]}"
        }
        if (out["tag"].isNullOrBlank()) out["tag"] = "aci-${data["run_id"].orEmpty()}"
        val (title, body) = when (category) {
            PushNotifications.ACI_APPROVAL -> {
                val name = data["credential_name"] ?: data["credential"]?.takeIf { !it.startsWith("{") }
                val domain = data["credential_domain"]
                // A batch approval (B3, approval_kind "batch" + count) reads like an action: the server's title is the message.
                val batch = data["approval_kind"] == "batch"
                if (batch) out["title"] = "Your bot needs you"
                ("Your bot needs you") to (data["message"] ?: (if (batch) data["title"] else null) ?: if (name != null && domain != null) "Fill your $name login on $domain?" else "Approve what it wants to do.")
            }
            PushNotifications.ACI_HUMAN -> (data["app_name"]?.takeIf { it.isNotBlank() && !data["ask_id"].isNullOrBlank() }?.let { "$it needs you" } ?: "Your bot needs you") to (data["reason"] ?: "It needs you to do a step.")
            else -> (data["domain"]?.let { "$it blocked your bot" } ?: "A site blocked your bot") to "Open Allternit to continue, stop or re-run."
        }
        if (out["title"].isNullOrBlank()) out["title"] = title
        if (out["body"].isNullOrBlank()) out["body"] = body
        return out
    }

    /**
     * AllternitOS kernel approval push (platform #3306): `kind` is `kernel_approval` with `runtimeId` and `requestId`.
     * Gets the KERNEL_APPROVAL category (Open only), one notification per request, and plain text when the push has none.
     */
    private fun withKernelText(data: Map<String, String>): Map<String, String> {
        if ((data["kind"] ?: data["type"]) != "kernel_approval" && data["category"] != PushNotifications.KERNEL_APPROVAL) return data
        val out = data.toMutableMap()
        out["category"] = PushNotifications.KERNEL_APPROVAL
        if (out["tag"].isNullOrBlank()) out["tag"] = "kernel-${data["runtimeId"].orEmpty()}-${data["requestId"].orEmpty()}"
        if (out["title"].isNullOrBlank()) out["title"] = "Your bot needs you"
        if (out["body"].isNullOrBlank()) out["body"] = "An action is waiting for your answer. Open Allternit to read it."
        return out
    }

    /**
     * MCP event pushes (platform #3645/#3661): `kind` is `mcp_event`, `mcp_event_approval` or `mcp_watch_attention`.
     * Fills the category when the push lacks one, so the buttons and channel are right. Title and body come from the push.
     */
    private fun withMcpEvent(data: Map<String, String>): Map<String, String> {
        val category = data["category"]?.takeIf { McpEventPush.isMcpCategory(it) } ?: McpEventPush.categoryForKind(data["kind"] ?: data["type"]) ?: return data
        val out = data.toMutableMap()
        out["category"] = category
        if (out["tag"].isNullOrBlank()) {
            val id = data["run_id"] ?: data["watch_id"]
            if (!id.isNullOrBlank()) out["tag"] = "mcp-${data["kind"].orEmpty()}-$id"
        }
        return out
    }

    /**
     * Control request push (Control contract, step A3): `kind` is `control_request` with `computer_id`, `handoff_id` and,
     * when known, `requester_name`, `computer_name`, `reason`, `duration_secs`. Gets the CONTROL_REQUEST category (Decline,
     * Allow), one notification per request, the computer's link, and plain words when the push has none.
     */
    private fun withControlText(data: Map<String, String>): Map<String, String> {
        if ((data["kind"] ?: data["type"]) != "control_request" && data["category"] != PushNotifications.CONTROL_REQUEST) return data
        val out = data.toMutableMap()
        out["category"] = PushNotifications.CONTROL_REQUEST
        out["kind"] = "control_request"
        if (out["computer_id"].isNullOrBlank()) data["computerId"]?.let { out["computer_id"] = it }
        if (out["handoff_id"].isNullOrBlank()) (data["hid"] ?: data["request_id"])?.let { out["handoff_id"] = it }
        if (out["tag"].isNullOrBlank()) out["tag"] = "control-${out["handoff_id"].orEmpty()}"
        if (out["url"].isNullOrBlank() && !out["computer_id"].isNullOrBlank()) out["url"] = "/computers/${out["computer_id"]}"
        val who = data["requester_name"]?.takeIf { it.isNotBlank() } ?: "Someone"
        val what = data["computer_name"]?.takeIf { it.isNotBlank() } ?: "your computer"
        if (out["title"].isNullOrBlank()) out["title"] = "$who asks to control $what"
        if (out["body"].isNullOrBlank()) {
            val minutes = data["duration_secs"]?.toLongOrNull()?.let { it / 60 }
            val length = when {
                minutes == null -> null
                minutes >= 60 && minutes % 60 == 0L -> "For ${minutes / 60} hour" + if (minutes / 60 == 1L) "" else "s"
                else -> "For $minutes minutes"
            }
            out["body"] = listOfNotNull(length, data["reason"]?.takeIf { it.isNotBlank() }).joinToString(" · ").ifEmpty { "Allow or decline." }
        }
        return out
    }

    /** cloud-api's FCM message carries the run, computer and ask ids only inside its `data` JSON: lift the missing ones out. */
    private fun withInnerAciKeys(data: Map<String, String>): Map<String, String> {
        val inner = runCatching { org.json.JSONObject(data["data"].orEmpty()) }.getOrNull() ?: return data
        val out = data.toMutableMap()
        listOf("run_id", "computer_id", "approval_id", "approval_kind", "ask_id", "app_name", "reason").forEach { key ->
            val value = inner.opt(key) as? String
            if (out[key].isNullOrBlank() && !value.isNullOrBlank()) out[key] = value
        }
        return out
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val data = withMcpEvent(withKernelText(withControlText(withAciText(withComputerAlertText(message.data)))))
        // Wave I2: every push also refreshes the status snapshot (widget, tiles, shortcuts) and the ongoing run notification.
        refreshSystemSurfaces()
        if (data["event"] == "notification.revoke") {
            PushNotifications.revoke(applicationContext, data["tags"].orEmpty().split(',').map { it.trim() }.filter { it.isNotEmpty() }.toSet())
            return
        }
        if (data["title"].isNullOrBlank() && data["body"].isNullOrBlank()) return
        // Gap run GS-B (iOS AllternitNotifications): a private push carries a generic body; fetch the real text by event
        // id with the device read token. Any failure shows the generic content (never dropped).
        val eventId = PrivateBodies.privateEventId(data)
        if (eventId != null) {
            val content = runCatching { PrivateBodies.fetch(applicationContext, eventId) }.getOrNull()
            if (content != null) {
                val next = data.toMutableMap()
                content.title?.let { next["title"] = it }
                content.body?.let { next["body"] = it }
                val sender = if (content.communication && content.senderName != null) PushNotifications.Sender(content.senderName, content.avatar) else null
                PushNotifications.show(applicationContext, next, sender, content.avatar)
                return
            }
        }
        PushNotifications.show(applicationContext, data)
    }
}
