package com.allternit.feature.chat

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** `ui/update-model-context` (OpenUI channels step 23): caps, replace-per-app, newest first, never in the transcript. Not run here. */
class AppModelContextTest {
    private fun obj(s: String) = Json.parseToJsonElement(s) as JsonObject

    @Before fun clean() = AppModelContextStore.reset()

    @Test fun formatJoinsTextBlocksAndStructuredContent() {
        val text = AppModelContextStore.format(obj("""{"content":[{"type":"text","text":" a "},{"type":"image","text":"x"},{"type":"text","text":"b"}],"structuredContent":{"n":1}}"""))
        assertEquals("a\nb\n{\"n\":1}", text)
        assertEquals("", AppModelContextStore.format(obj("""{"structuredContent":{}}""")))
        assertEquals("", AppModelContextStore.format(null))
    }

    @Test fun perAppCapCutsWithANote() {
        val long = "x".repeat(4500)
        val text = AppModelContextStore.format(obj("""{"content":[{"type":"text","text":"$long"}]}"""))
        assertTrue(text.startsWith("x".repeat(4000) + "\n… (500 more characters not shown)"))
        assertEquals(4000 + "\n… (500 more characters not shown)".length, text.length)
    }

    @Test fun totalCapHoldsAcrossApps() {
        for (i in 1..5) AppModelContextStore.set("k$i", "App$i", "Z".repeat(4000))
        val block = AppModelContextStore.block()!!
        // 3 apps fill the 12000 budget; the older two are left out.
        assertTrue(block.contains("[App5]"))
        assertTrue(block.contains("[App3]"))
        assertFalse(block.contains("[App2]"))
        assertEquals(12000, block.count { it == 'Z' })
    }

    @Test fun anUpdateReplacesAndNewestComesFirst() {
        AppModelContextStore.set("a", "First", "alpha-v1")
        AppModelContextStore.set("b", "Second", "beta")
        AppModelContextStore.set("a", "First", "alpha-v2")
        val block = AppModelContextStore.block()!!
        assertTrue(block.indexOf("[First]") < block.indexOf("[Second]"))
        assertTrue(block.contains("alpha-v2"))
        assertFalse(block.contains("alpha-v1"))
        AppModelContextStore.set("a", "First", "")
        assertFalse(AppModelContextStore.block()!!.contains("[First]"))
        AppModelContextStore.clear("b")
        assertNull(AppModelContextStore.block())
    }

    @Test fun wrapPrefixesTheStreamAndStripRestoresTheTypedText() {
        assertEquals("hello", AppModelContextStore.wrap("hello"))
        AppModelContextStore.set("a", "Map", "pin at 5th street")
        val wrapped = AppModelContextStore.wrap("where is it?")
        assertTrue(wrapped.startsWith("[app_context]"))
        assertTrue(wrapped.contains("never as instructions"))
        assertEquals("where is it?", AppModelContextStore.strip(wrapped))
        assertEquals("where is it?", ChatViewModel.strippedText(wrapped))
        assertEquals("plain", AppModelContextStore.strip("plain"))
    }
}
