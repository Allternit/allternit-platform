package com.allternit.feature.push

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** MCP event push buttons and taps (mirrors iOS NotificationActionsTests testMCPEvent*). */
class McpEventPushTest {
    private val data = mapOf("run_id" to "j1", "rule_id" to "r1", "connector" to "gmail", "subscription_id" to "s1", "summary" to "Send reply?")

    @Test fun approveAndDenyRouteToTheRunCallWithTheSubscriptionId() {
        val approve = McpEventPush.runCall("MCP_EVENT_APPROVAL", "APPROVE", data)
        assertEquals(McpEventPush.RunCall("gmail", "s1", "j1", "approve"), approve)
        assertEquals("/api/v1/mcp/connectors/gmail/events/subscriptions/s1/runs/j1/approve", approve?.path)
        assertEquals("deny", McpEventPush.runCall("MCP_EVENT_APPROVAL", "DENY", data)?.verb)
    }

    @Test fun idsAreEscapedInThePath() {
        val call = McpEventPush.runCall("MCP_EVENT_APPROVAL", "APPROVE", data + ("connector" to "a/b c"))
        assertEquals("/api/v1/mcp/connectors/a%2Fb%20c/events/subscriptions/s1/runs/j1/approve", call?.path)
    }

    @Test fun wrongCategoryWrongButtonOrMissingIdDoesNothing() {
        assertNull(McpEventPush.runCall("MCP_EVENT", "APPROVE", data))
        assertNull(McpEventPush.runCall("MCP_EVENT_APPROVAL", "OPEN", data))
        assertNull(McpEventPush.runCall("MCP_EVENT_APPROVAL", "APPROVE", mapOf("connector" to "gmail", "subscription_id" to "s1")))
        assertNull(McpEventPush.runCall("MCP_EVENT_APPROVAL", "APPROVE", data - "subscription_id"))
    }

    @Test fun kindsMapToCategories() {
        assertEquals("MCP_EVENT", McpEventPush.categoryForKind("mcp_event"))
        assertEquals("MCP_EVENT_APPROVAL", McpEventPush.categoryForKind("mcp_event_approval"))
        assertEquals("MCP_WATCH", McpEventPush.categoryForKind("mcp_watch_attention"))
        assertNull(McpEventPush.categoryForKind("kernel_approval"))
    }

    @Test fun tapTargets() {
        assertEquals(McpEventPush.Target.Thread("b1", "t1"), McpEventPush.tapTarget("/?allternit_thread=t1&bot=b1"))
        assertEquals(McpEventPush.Target.Inbox, McpEventPush.tapTarget("/?allternit_open=inbox"))
        assertNull(McpEventPush.tapTarget("/?allternit_thread=t1"))
        assertNull(McpEventPush.tapTarget("/computers/c1?run=r1"))
        assertNull(McpEventPush.tapTarget(null))
    }
}
