package com.allternit.feature.chat

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class McpCodeModeLifecycleTest {
    private fun parse(fields: String) = McpScriptMeta.from(
        Json.parseToJsonElement("""{"script":"return 1",$fields}""").jsonObject,
    )!!

    @Test fun legacyMetadataKeepsOkAndMissingStatus() {
        val meta = parse(""""calls":[{"server":"files","tool":"read","ok":true}]""")
        assertNull(meta.status)
        assertNull(meta.statusLabel)
        assertTrue(meta.calls[0].succeeded)
        assertEquals("Succeeded", meta.calls[0].statusLabel)
    }

    @Test fun explicitUnknownAndMalformedStatusesNeverUseOkFallback() {
        listOf("\"future_state\"", "null", "42").forEach { status ->
            val meta = parse(""""status":$status,"calls":[{"status":$status,"ok":true}]""")
            assertEquals("Status unavailable", meta.statusLabel)
            assertEquals("Status unavailable", meta.calls[0].statusLabel)
            assertFalse(meta.calls[0].succeeded)
            assertTrue(meta.needsAttention)
        }
    }

    @Test fun partialCancelledAndUnknownEffectRemainDistinct() {
        listOf("partial", "cancelled", "effect_unknown").forEach { status ->
            val meta = parse(""""version":1,"executionId":"execution-1","status":"$status",
                "calls":[{"id":"execution-1:1","status":"cancelled","ok":true,"startedAt":100,"endedAt":200}]""")
            assertEquals(1L, meta.version)
            assertEquals("execution-1", meta.executionId)
            assertEquals(status, meta.status)
            assertEquals("execution-1:1", meta.calls[0].id)
            assertEquals(100L, meta.calls[0].startedAt)
            assertEquals(200L, meta.calls[0].endedAt)
            assertFalse(meta.calls[0].succeeded)
        }
    }

    @Test fun completedParentCannotHideAnIncompleteChild() {
        val uncertain = parse(""""status":"completed","calls":[{"status":"effect_unknown","ok":true}]""")
        assertEquals("effect_unknown", uncertain.displayStatus)
        listOf("failed", "running", "new_state").forEach { status ->
            val meta = parse(""""status":"completed","calls":[{"status":"$status","ok":true}]""")
            assertEquals("partial", meta.displayStatus)
        }
        val complete = parse(""""status":"completed","calls":[{"status":"succeeded","ok":false}]""")
        assertEquals("completed", complete.displayStatus)
        assertTrue(complete.calls[0].succeeded)
    }

    @Test fun diagnosticAndIdentifierDisplayAreBounded() {
        val diagnostic = """{"code":"${"C".repeat(200)}","message":"${"M".repeat(1_000)}"}"""
        val meta = parse(""""executionId":"${"E".repeat(300)}","diagnostics":[${List(30) { diagnostic }.joinToString(",")}]""")
        assertEquals(20, meta.diagnostics.size)
        assertEquals(100, meta.diagnostics[0].code.length)
        assertEquals(500, meta.diagnostics[0].message.length)
        assertEquals(200, meta.executionId?.length)
    }
}
