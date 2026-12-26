package com.allternit.feature.push

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import com.allternit.core.design.R as DesignR

/**
 * The notifications a push becomes, the port of iOS `Core/NotificationActions` (categories and buttons) and the
 * APNs alert built in cloud-api `routes/apns.rs payload`.
 *
 * Channels group the iOS categories so each can be turned off in Android settings:
 * - `approvals`: APPROVAL_INLINE (Approve, Deny, Reply) and APPROVAL_REVIEW (Review, Deny, Reply). High.
 * - `messages`: BOT_REPLY (Reply, Open) and AGENT_MESSAGE (Reply, Open), plus plain bot messages. High.
 * - `runs`: RUN_DONE (Open) and NEEDS_FIX (Retry, Snooze). Default.
 * - `calls`: rings and missed calls. High.
 * - `computer_alerts`: COMPUTER_ALERT (Open) and `type: computer_alert` data pushes. Default.
 * - `general`: everything else (summaries, follow-ups). Default.
 *
 * Approve, Deny, Reply, Retry and Snooze run in [NotificationActionReceiver] without opening the app and need the
 * phone unlocked on Android 12+ (iOS `.authenticationRequired`). Open and Review open the app at the push's link.
 * Each notification is posted under its push `tag`, so a newer push with the same tag replaces it (APNs
 * collapse id) and a revoke (`notification.revoke`) removes it.
 */
object PushNotifications {
    const val CHANNEL_APPROVALS = "approvals"
    const val CHANNEL_MESSAGES = "messages"
    const val CHANNEL_RUNS = "runs"
    const val CHANNEL_CALLS = "calls"
    const val CHANNEL_GENERAL = "general"
    const val CHANNEL_COMPUTER_ALERTS = "computer_alerts"
    /** MCP app events and watch banners (MCP_EVENT, MCP_WATCH). The approval banner uses [CHANNEL_APPROVALS]. */
    const val CHANNEL_APP_EVENTS = "app_events"

    /** Category identifiers the cloud puts in `data.category` (iOS NotificationCategoryID). */
    const val APPROVAL_INLINE = "APPROVAL_INLINE"
    const val APPROVAL_REVIEW = "APPROVAL_REVIEW"
    const val BOT_REPLY = "BOT_REPLY"
    const val RUN_DONE = "RUN_DONE"
    const val NEEDS_FIX = "NEEDS_FIX"
    const val AGENT_MESSAGE = "AGENT_MESSAGE"
    const val COMPUTER_ALERT = "COMPUTER_ALERT"
    /** Agent browser pushes (data.kind `aci_approval`, `aci_human`, `aci_blocked`; CONTRACT.md). */
    const val ACI_APPROVAL = "ACI_APPROVAL"
    const val ACI_HUMAN = "ACI_HUMAN"
    const val ACI_BLOCKED = "ACI_BLOCKED"
    /** An AllternitOS kernel approval (data.kind `kernel_approval`). Open only: the exact action is read in the app first. */
    const val KERNEL_APPROVAL = "KERNEL_APPROVAL"
    /**
     * Someone (a person or an agent) asks to control one of your computers (data.kind `control_request`, Control contract):
     * Allow needs the phone unlocked (iOS `.authenticationRequired`), Decline runs from the lock screen.
     */
    const val CONTROL_REQUEST = "CONTROL_REQUEST"
    /** The only button on a KERNEL_APPROVAL notification: never Approve or Deny from the notification. */
    val KERNEL_APPROVAL_ACTION_IDS = listOf("OPEN")

    /** Button identifiers (iOS NotificationActionID). */
    const val ACTION_APPROVE = "APPROVE"
    const val ACTION_DENY = "DENY"
    const val ACTION_REPLY = "REPLY"
    const val ACTION_REVIEW = "REVIEW"
    const val ACTION_OPEN = "OPEN"
    const val ACTION_RETRY = "RETRY"
    const val ACTION_SNOOZE = "SNOOZE"
    const val ACTION_CONTINUE = "CONTINUE"
    const val ACTION_STOP = "STOP"
    const val ACTION_ALLOW = "ALLOW"
    const val ACTION_DECLINE = "DECLINE"

    const val KEY_REPLY_TEXT = "allternit.reply"
    /** One id per tag: Android keys a notification by (tag, id). */
    const val NOTIFICATION_ID = 7100

    fun ensureChannels(context: Context) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        fun channel(id: String, name: String, importance: Int, description: String) =
            NotificationChannel(id, name, importance).apply { this.description = description }
        nm.createNotificationChannels(
            listOf(
                channel(CHANNEL_APPROVALS, "Approvals", NotificationManager.IMPORTANCE_HIGH, "A bot is waiting for your OK."),
                channel(CHANNEL_MESSAGES, "Bot messages", NotificationManager.IMPORTANCE_HIGH, "Replies from your bots and agents."),
                channel(CHANNEL_RUNS, "Runs", NotificationManager.IMPORTANCE_DEFAULT, "A task finished or needs a fix."),
                channel(CHANNEL_CALLS, "Calls", NotificationManager.IMPORTANCE_HIGH, "Rings and missed calls."),
                channel(CHANNEL_COMPUTER_ALERTS, "Computer alerts", NotificationManager.IMPORTANCE_DEFAULT, "A computer went offline or is running out of CPU or disk."),
                channel(CHANNEL_APP_EVENTS, "App events", NotificationManager.IMPORTANCE_DEFAULT, "Events from your connected apps and watches that need you."),
                channel(CHANNEL_GENERAL, "Other", NotificationManager.IMPORTANCE_DEFAULT, "Summaries and everything else."),
            ),
        )
    }

    /** The channel for a push's category and `type`. */
    fun channelFor(category: String?, type: String?): String = when {
        category == APPROVAL_INLINE || category == APPROVAL_REVIEW || category == ACI_APPROVAL || category == ACI_HUMAN || category == ACI_BLOCKED || category == KERNEL_APPROVAL || category == McpEventPush.MCP_EVENT_APPROVAL || category == CONTROL_REQUEST -> CHANNEL_APPROVALS
        category == McpEventPush.MCP_EVENT || category == McpEventPush.MCP_WATCH -> CHANNEL_APP_EVENTS
        category == BOT_REPLY || category == AGENT_MESSAGE -> CHANNEL_MESSAGES
        category == RUN_DONE || category == NEEDS_FIX -> CHANNEL_RUNS
        category == COMPUTER_ALERT || type == "computer_alert" -> CHANNEL_COMPUTER_ALERTS
        type == "call" || type == "missed_call" || type == "meeting.waiting_admit" -> CHANNEL_CALLS
        type == "message" || type == "channel_message" -> CHANNEL_MESSAGES
        else -> CHANNEL_GENERAL
    }

    /** The bot behind a communication notification (iOS INSendMessageIntent sender, "<name> (assistant)"). */
    class Sender(val name: String, val avatar: android.graphics.Bitmap?)

    /**
     * Posts the notification for one FCM data message (keys from cloud-api routes/fcm.rs `message`). [sender] makes it
     * a conversation notification (MessagingStyle with the bot as the sender), [largeIcon] shows the bot's avatar.
     */
    fun show(context: Context, data: Map<String, String>, sender: Sender? = null, largeIcon: android.graphics.Bitmap? = null) {
        if (!AllternitPush.notificationsAllowed(context)) return
        ensureChannels(context)
        val tag = data["tag"]?.takeIf { it.isNotBlank() } ?: "push-${System.currentTimeMillis()}"
        val category = data["category"] ?: if (data["type"] == "computer_alert") COMPUTER_ALERT else null
        val title = data["title"].orEmpty().ifBlank { "Allternit" }
        val body = data["body"].orEmpty()
        val builder = Notification.Builder(context, channelFor(category, data["type"]))
            .setSmallIcon(com.allternit.core.design.R.drawable.ph_bell)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setAutoCancel(true)
            .setWhen(System.currentTimeMillis())
            .setShowWhen(true)
        largeIcon?.let { builder.setLargeIcon(it) }
        // A private push: the lock screen hides the body when the person has "hide sensitive content" on.
        if (data["private"] == "true") builder.setVisibility(Notification.VISIBILITY_PRIVATE)
        if (sender != null && Build.VERSION.SDK_INT >= 28) {
            val person = android.app.Person.Builder()
                .setName("${sender.name} (assistant)")
                .setKey("bot:" + (data["botId"]?.takeIf { it.isNotBlank() } ?: sender.name))
                .setBot(true)
                .apply { sender.avatar?.let { setIcon(Icon.createWithBitmap(it)) } }
                .build()
            val me = android.app.Person.Builder().setName("You").build()
            builder.setStyle(Notification.MessagingStyle(me).addMessage(body, System.currentTimeMillis(), person))
            builder.setCategory(Notification.CATEGORY_MESSAGE)
        }
        // One bot's notifications group together (APNs thread-id).
        data["botId"]?.takeIf { it.isNotBlank() }?.let { builder.setGroup("bot-$it") }
        if (category == APPROVAL_INLINE || category == APPROVAL_REVIEW || category == ACI_APPROVAL || category == McpEventPush.MCP_EVENT_APPROVAL || category == CONTROL_REQUEST) builder.setCategory(Notification.CATEGORY_REMINDER)
        if (data["type"] == "call") builder.setCategory(Notification.CATEGORY_CALL)
        openIntent(context, tag, data)?.let { builder.setContentIntent(it) }
        actionsFor(context, category, tag, title, data).forEach { builder.addAction(it) }
        context.getSystemService(NotificationManager::class.java)?.notify(tag, NOTIFICATION_ID, builder.build())
    }

    /** The iOS category's buttons, in iOS order. */
    internal fun actionsFor(context: Context, category: String?, tag: String, title: String, data: Map<String, String>): List<Notification.Action> {
        fun background(action: String, label: String, reply: String? = null, authRequired: Boolean = true): Notification.Action {
            val intent = Intent(context, NotificationActionReceiver::class.java).apply {
                this.action = "com.allternit.push.$action"
                putExtra(NotificationActionReceiver.EXTRA_ACTION, action)
                putExtra(NotificationActionReceiver.EXTRA_TAG, tag)
                putExtra(NotificationActionReceiver.EXTRA_TITLE, title)
                data.forEach { (k, v) -> if (k in PASSED_KEYS) putExtra("data.$k", v) }
                if (approvesInline(data)) putExtra("data.approveInline", "true")
            }
            // A reply needs a mutable PendingIntent (the system adds the typed text); the rest stay immutable.
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (reply != null) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE)
            val pending = PendingIntent.getBroadcast(context, (tag + action).hashCode(), intent, flags)
            val builder = Notification.Action.Builder(Icon.createWithResource(context, com.allternit.core.design.R.drawable.ph_bell), label, pending)
            if (reply != null) builder.addRemoteInput(RemoteInput.Builder(KEY_REPLY_TEXT).setLabel(reply).build())
            if (Build.VERSION.SDK_INT >= 31) builder.setAuthenticationRequired(authRequired)
            return builder.build()
        }
        fun foreground(action: String, label: String): Notification.Action? {
            val pending = openIntent(context, tag + action, data) ?: return null
            return Notification.Action.Builder(Icon.createWithResource(context, com.allternit.core.design.R.drawable.ph_bell), label, pending).build()
        }
        // Approve on an agent browser push opens a confirm screen first: fingerprint, face or screen lock, then the call.
        fun confirmApprove(): Notification.Action {
            val intent = Intent(context, AciApproveConfirmActivity::class.java).apply {
                this.action = "com.allternit.push.$ACTION_APPROVE"
                putExtra(NotificationActionReceiver.EXTRA_TAG, tag)
                putExtra(NotificationActionReceiver.EXTRA_TITLE, title)
                data.forEach { (k, v) -> if (k in PASSED_KEYS) putExtra("data.$k", v) }
            }
            val pending = PendingIntent.getActivity(context, (tag + ACTION_APPROVE).hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
            return Notification.Action.Builder(Icon.createWithResource(context, com.allternit.core.design.R.drawable.ph_bell), "Approve", pending).build()
        }
        // A held text is never approved from a notification (contract 2.2): Review opens the full sheet, Deny works anywhere.
        if (isTextHold(data)) return listOfNotNull(foreground(ACTION_REVIEW, "Review"), background(ACTION_DENY, "Don't send", authRequired = false))
        // Same for "Grant messages access": only the iPhone allows it, so Review (or Deny) is all the notification offers.
        if (isMessagesAccess(data)) return listOfNotNull(foreground(ACTION_REVIEW, "Review"), background(ACTION_DENY, "Deny", authRequired = false))
        return when (category) {
            // Deny and Stop are safe to run from the lock screen (no auth); Continue follows the phone's lock rule.
            ACI_APPROVAL -> listOfNotNull(confirmApprove(), background(ACTION_DENY, "Deny", authRequired = false), foreground(ACTION_OPEN, "Open"))
            ACI_HUMAN -> listOfNotNull(background(ACTION_CONTINUE, if (data["ask_id"].isNullOrBlank()) "Continue" else "Click when done"), background(ACTION_STOP, "Stop", authRequired = false), foreground(ACTION_OPEN, "Open"))
            ACI_BLOCKED -> listOfNotNull(foreground(ACTION_OPEN, "Open"))
            KERNEL_APPROVAL -> KERNEL_APPROVAL_ACTION_IDS.mapNotNull { foreground(it, "Open") }
            // Control (phone.jsx "Ask and allow"): Decline works locked, Allow needs the phone unlocked.
            CONTROL_REQUEST -> listOf(background(ACTION_DECLINE, "Decline", authRequired = false), background(ACTION_ALLOW, "Allow"))
            // MCP app events (C6): Approve needs the phone unlocked (API 31+), Deny runs from the lock screen like iOS.
            McpEventPush.MCP_EVENT, McpEventPush.MCP_WATCH -> listOfNotNull(foreground(ACTION_OPEN, "Open"))
            McpEventPush.MCP_EVENT_APPROVAL -> listOf(background(ACTION_APPROVE, "Approve"), background(ACTION_DENY, "Deny", authRequired = false))
            APPROVAL_INLINE, APPROVAL_REVIEW -> if (category == APPROVAL_INLINE && approvesInline(data)) listOf(background(ACTION_APPROVE, "Approve"), background(ACTION_DENY, "Deny"), background(ACTION_REPLY, "Reply", "Message the bot"))
            else listOfNotNull(foreground(ACTION_REVIEW, "Review"), background(ACTION_DENY, "Deny"), background(ACTION_REPLY, "Reply", "Message the bot"))
            BOT_REPLY -> listOfNotNull(background(ACTION_REPLY, "Reply", "Message the bot"), foreground(ACTION_OPEN, "Open"))
            AGENT_MESSAGE -> listOfNotNull(background(ACTION_REPLY, "Reply", "Reply to your agent"), foreground(ACTION_OPEN, "Open"))
            RUN_DONE, COMPUTER_ALERT -> listOfNotNull(foreground(ACTION_OPEN, "Open"))
            NEEDS_FIX -> listOf(background(ACTION_RETRY, "Retry"), background(ACTION_SNOOZE, "Snooze"))
            else -> emptyList()
        }
    }

    /** A push for a held text (`subkind` or `kind` text_send): no Approve button, and the receiver refuses an Approve for it. */
    fun isTextHold(data: Map<String, String>): Boolean = data["subkind"] == "text_send" || data["kind"] == "text_send"

    /** A push for an outside app asking for Messages (`subkind` or `kind` messages_access). */
    fun isMessagesAccess(data: Map<String, String>): Boolean = data["subkind"] == "messages_access" || data["kind"] == "messages_access"

    /** Approve may be offered only when the computer said `approveInline: true`; missing means no (docs/contracts/CONTRACT-need-you.md section 1). */
    fun approvesInline(data: Map<String, String>): Boolean {
        if (isTextHold(data) || isMessagesAccess(data)) return false
        // A push carries it only inside its `data` JSON; the buttons pass it on as a plain key.
        return data["approveInline"] == "true" ||
            runCatching { org.json.JSONObject(data["data"].orEmpty()).opt("approveInline") == true }.getOrDefault(false)
    }

    /** The data keys a button needs (iOS reads them from `userInfo["data"]`). */
    val PASSED_KEYS = setOf("inboxId", "contentHash", "approveInline", "runtimeId", "sessionId", "threadSessionId", "url", "event", "botId", "computerId",
        "run_id", "computer_id", "approval_id", "approval_kind", "kind", "subkind", "requestId",
        // MCP event approvals: the run call needs the category, connector and subscription; runtime_id is the push's own computer.
        "category", "connector", "subscription_id", "runtime_id",
        // Control requests: Allow / Decline name the handoff on its computer.
        "handoff_id",
        // One-app "needs you": "Click when done" answers this ask.
        "ask_id")

    internal fun openIntent(context: Context, key: String, data: Map<String, String>): PendingIntent? {
        val intent = AllternitPush.tapIntent(context, data) ?: return null
        return PendingIntent.getActivity(context, key.hashCode(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /** Removes the notification posted under [tag]. */
    fun cancel(context: Context, tag: String) {
        context.getSystemService(NotificationManager::class.java)?.cancel(tag, NOTIFICATION_ID)
    }

    /** `notification.revoke`: removes delivered notifications whose tag is in [tags] (the item left "needs you"). */
    fun revoke(context: Context, tags: Set<String>) {
        if (tags.isEmpty()) return
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        nm.activeNotifications.filter { it.tag != null && it.tag in tags }.forEach { nm.cancel(it.tag, it.id) }
    }

    /** A follow-up line with sound that opens the item when tapped (iOS postFollowUp). */
    fun followUp(context: Context, line: String, title: String, data: Map<String, String>) {
        if (!AllternitPush.notificationsAllowed(context)) return
        val tag = "followup-" + (data["inboxId"]?.takeIf { it.isNotBlank() } ?: System.currentTimeMillis().toString())
        val builder = Notification.Builder(context, CHANNEL_GENERAL)
            .setSmallIcon(com.allternit.core.design.R.drawable.ph_bell)
            .setContentTitle(title.ifBlank { "Allternit" })
            .setContentText(line)
            .setAutoCancel(true)
        openIntent(context, tag, data)?.let { builder.setContentIntent(it) }
        context.getSystemService(NotificationManager::class.java)?.notify(tag, NOTIFICATION_ID, builder.build())
    }
}
