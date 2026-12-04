package com.allternit.feature.settings

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.intOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The notify-prefs PUT body and per-row modes match web (ai #1641, platform C9). */
class EventNotifyPrefsTest {
    private val wire = """{"items":[{"key":"app_event","mode":"mute"},{"key":"stripe:invoice.paid","mode":"push"},{"key":"x","mode":"bogus"}],"digestWindowSeconds":900}"""

    @Test
    fun parsesRowsAndDropsUnknownModes() {
        val p = parseNotifyPrefs(Json.parseToJsonElement(wire))!!
        assertEquals(listOf("app_event", "stripe:invoice.paid"), p.items.map { it.key })
        assertEquals(900, p.digestWindowSeconds)
        assertNull(parseNotifyPrefs(JsonArray(emptyList())))
    }

    @Test
    fun unsetRowsUseTheDefaultMode() {
        val p = EventNotifyPrefs(emptyList(), 3600)
        assertEquals(EventMode.Push, p.modeOf("mcp_event_approval"))
        assertEquals(EventMode.Push, p.modeOf("act.wake.finished"))
        assertEquals(EventMode.Digest, p.modeOf("app_event"))
        assertEquals(EventMode.Digest, p.modeOf("stripe:invoice.paid"))
    }

    @Test
    fun changingARowPutsOneEntryForThatKeyAndKeepsTheWindow() {
        val p = parseNotifyPrefs(Json.parseToJsonElement(wire))!!.withMode("app_event", EventMode.Push)
        val body = p.toJson()
        val items = (body["items"] as JsonArray).map { it as JsonObject }
        assertEquals(1, items.count { (it["key"] as JsonPrimitive).content == "app_event" })
        assertEquals("push", (items.first { (it["key"] as JsonPrimitive).content == "app_event" }["mode"] as JsonPrimitive).content)
        assertEquals(900, (body["digestWindowSeconds"] as JsonPrimitive).intOrNull)
    }

    @Test
    fun appRowsExcludeTheFixedKeysAndNameTheApp() {
        val p = EventNotifyPrefs(listOf(EventNotifyItem("app_event", EventMode.Mute), EventNotifyItem("stripe:invoice.paid", EventMode.Push)), 3600)
        assertEquals(listOf("stripe:invoice.paid"), p.appKeys())
        assertEquals("Invoice paid" to "From Stripe.", appEventRow("stripe:invoice.paid"))
        assertEquals("1 hour", windowLabel(3600))
        assertEquals("10 minutes", windowLabel(600))
    }
}
