package com.allternit.feature.push

import java.net.URLDecoder
import java.net.URLEncoder

/**
 * MCP app-event pushes (platform #3645 and #3661, contract C6), the port of iOS `NotificationActions.mcpEventRunCall`
 * and `DeepLink.forPush`. Pure (no Android types) so the JVM tests can run it.
 *
 * - `mcp_event` → MCP_EVENT (Open), `mcp_watch_attention` → MCP_WATCH (Open),
 *   `mcp_event_approval` → MCP_EVENT_APPROVAL (Approve with device auth, Deny).
 * - Approve and Deny call `POST /api/v1/mcp/connectors/:connector/events/subscriptions/:subscription_id/runs/:run_id/(approve|deny)`
 *   on the push's own computer.
 * - A tap goes to `/?allternit_thread=<t>&bot=<b>` (that chat) or `/?allternit_open=inbox` (Needs you).
 */
internal object McpEventPush {
    const val MCP_EVENT = "MCP_EVENT"
    const val MCP_EVENT_APPROVAL = "MCP_EVENT_APPROVAL"
    const val MCP_WATCH = "MCP_WATCH"

    /** The category for a push `kind`, or null when the kind is not an MCP event kind. */
    fun categoryForKind(kind: String?): String? = when (kind) {
        "mcp_event" -> MCP_EVENT
        "mcp_event_approval" -> MCP_EVENT_APPROVAL
        "mcp_watch_attention" -> MCP_WATCH
        else -> null
    }

    fun isMcpCategory(category: String?) = category == MCP_EVENT || category == MCP_EVENT_APPROVAL || category == MCP_WATCH

    /** The call an approval button turns into. [verb] is `approve` or `deny`, the last path segment. */
    data class RunCall(val connector: String, val subscriptionId: String, val runId: String, val verb: String) {
        val path: String
            get() = "/api/v1/mcp/connectors/${esc(connector)}/events/subscriptions/${esc(subscriptionId)}/runs/${esc(runId)}/$verb"
    }

    /** From the push data (snake_case; camelCase is read too). Null when the button does not belong to the category or an id is missing. */
    fun runCall(category: String?, action: String, data: Map<String, String>): RunCall? {
        fun value(snake: String, camel: String) = (data[snake] ?: data[camel])?.trim()?.takeIf { it.isNotEmpty() }
        if (category != MCP_EVENT_APPROVAL) return null
        val verb = when (action) {
            PushNotifications.ACTION_APPROVE -> "approve"
            PushNotifications.ACTION_DENY -> "deny"
            else -> return null
        }
        return RunCall(
            connector = value("connector", "connectorId") ?: return null,
            subscriptionId = value("subscription_id", "subscriptionId") ?: return null,
            runId = value("run_id", "runId") ?: return null,
            verb = verb,
        )
    }

    /** Where a tap goes: a chat thread, or the Needs-you inbox. */
    sealed interface Target {
        data class Thread(val botId: String, val threadId: String) : Target
        data object Inbox : Target
    }

    /** From the push `url` (iOS DeepLink.forPush). Null for any other link. */
    fun tapTarget(url: String?): Target? {
        val query = url?.substringAfter('?', "")?.substringBefore('#').orEmpty()
        if (query.isEmpty()) return null
        val params = query.split('&').mapNotNull { pair ->
            val k = pair.substringBefore('=')
            if (k.isEmpty()) null else k to runCatching { URLDecoder.decode(pair.substringAfter('=', ""), "UTF-8") }.getOrDefault("")
        }.toMap()
        val thread = params["allternit_thread"]?.takeIf { it.isNotBlank() }
        val bot = params["bot"]?.takeIf { it.isNotBlank() }
        if (thread != null && bot != null) return Target.Thread(bot, thread)
        if (params["allternit_open"] == "inbox") return Target.Inbox
        return null
    }

    private fun esc(s: String) = URLEncoder.encode(s, "UTF-8").replace("+", "%20")
}
