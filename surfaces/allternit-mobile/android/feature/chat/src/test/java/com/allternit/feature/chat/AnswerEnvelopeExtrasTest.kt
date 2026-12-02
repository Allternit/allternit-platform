package com.allternit.feature.chat

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** Envelope v1 additive fields (CONTRACT §1, §2): decoding, the action rules, the height clamp and the app CSP. */
class AnswerEnvelopeExtrasTest {
    private fun obj(s: String) = Json.parseToJsonElement(s) as JsonObject

    @Test
    fun oldEnvelopeHasNoTail() {
        val extras = AnswerContract.decode(obj("""{"version":1,"template":"weather","title":"Paris","data":{"temperature":12}}"""))
        assertSame(AnswerExtras.None, extras)
        assertFalse(extras.hasTail)
    }

    @Test
    fun appAnswerLineAndActionsDecode() {
        val extras = AnswerContract.decode(
            obj(
                """{"version":1,"template":"other","title":"ALT-218","data":{},
                "app":{"serverId":"linear","resourceUri":"ui://linear/issue","title":"ALT-218 Pricing page copy","toolName":"get_issue","toolInput":{"id":"ALT-218"},"height":320},
                "answerLine":"Gizzi: give ALT-218 to Dana",
                "actions":[
                  {"id":"later","label":"Later","role":"later","kind":"inbox"},
                  {"id":"apply","label":"Apply changes","role":"primary","kind":"mutation","serverId":"linear","tool":"update_issue","args":{"assignee":"dana"},"contentHash":"abc"}
                ]}""",
            ),
        )
        val app = extras.app!!
        assertEquals("linear", app.serverId)
        assertEquals("ui://linear/issue", app.resourceUri)
        assertEquals("get_issue", app.toolName)
        assertEquals(320, AnswerContract.appHeight(app))
        assertEquals("Gizzi: give ALT-218 to Dana", extras.answerLine)
        assertEquals(listOf("later", "apply"), extras.actions.map { it.id })
        assertEquals("update_issue", extras.actions[1].tool)
        assertEquals("abc", extras.actions[1].contentHash)
        assertTrue(extras.hasTail)
    }

    @Test
    fun appWithoutUiSchemeIsLeftOutButTheCardStays() {
        val extras = AnswerContract.decode(
            obj("""{"version":1,"template":"other","title":"x","data":{},"app":{"serverId":"linear","resourceUri":"https://evil.example/app","title":"App"},"answerLine":"Still here"}"""),
        )
        assertNull(extras.app)
        assertEquals("Still here", extras.answerLine)
    }

    @Test
    fun heightClampsTo160Through480WithDefault280() {
        assertEquals(280, AnswerContract.appHeight(null as Double?))
        assertEquals(280, AnswerContract.appHeight(Double.NaN))
        assertEquals(160, AnswerContract.appHeight(10.0))
        assertEquals(480, AnswerContract.appHeight(9000.0))
        assertEquals(161, AnswerContract.appHeight(160.5))
        assertEquals(300, AnswerContract.appHeight(300.2))
        // A height sent as a string is not a number: default.
        val app = AnswerContract.decodeApp(obj("""{"serverId":"s","resourceUri":"ui://s/a","title":"A","height":"400"}"""))!!
        assertEquals(280, AnswerContract.appHeight(app))
    }

    @Test
    fun invalidActionsAreDropped() {
        val actions = AnswerContract.decodeActions(
            obj(
                """{"a":[
                  {"id":"one","label":"One","role":"primary","kind":"reply"},
                  {"id":"two","label":"Two","role":"primary","kind":"reply"},
                  {"id":"one","label":"Again","role":"later","kind":"reply"},
                  {"id":"Bad-Id","label":"Bad","role":"later","kind":"reply"},
                  {"id":"write","label":"Write","role":"edit","kind":"mutation","serverId":"linear"},
                  {"id":"sneaky","label":"Sneaky","role":"later","kind":"reply","tool":"delete_all","args":{"x":1}},
                  {"id":"weird","label":"Weird","role":"boss","kind":"reply"},
                  {"id":"dismiss","label":"Dismiss","role":"dismiss","kind":"inbox"},
                  {"id":"open","label":"Open","role":"open","kind":"reply"},
                  {"id":"fifth","label":"Fifth","role":"later","kind":"reply"}
                ]}""",
            )["a"] as kotlinx.serialization.json.JsonArray,
        )
        // Second primary, duplicate id, bad id, mutation without a tool and unknown role are gone; at most 4 kept.
        assertEquals(listOf("one", "sneaky", "dismiss", "open"), actions.map { it.id })
        // Only a mutation keeps tool/args.
        val sneaky = actions.first { it.id == "sneaky" }
        assertNull(sneaky.tool)
        assertNull(sneaky.args)
    }

    @Test
    fun primaryButtonIsLastAndOnlyOneIsPrimary() {
        val actions = listOf(
            AnswerAction("apply", "Apply", "primary", "reply"),
            AnswerAction("later", "Later", "later", "inbox"),
            AnswerAction("dismiss", "Dismiss", "dismiss", "inbox"),
        )
        val buttons = AnswerContract.footButtons(actions)
        assertEquals(listOf("later", "dismiss", "apply"), buttons.map { it.first.id })
        assertEquals(listOf(false, false, true), buttons.map { it.second })
    }

    @Test
    fun cspAllowsOnlyDeclaredOriginsAndNoFrames() {
        val none = McpAppDocument.csp(null)
        assertTrue(none.contains("default-src 'none'"))
        assertTrue(none.contains("connect-src 'none'"))
        assertTrue(none.contains("frame-src 'none'"))
        val csp = McpAppDocument.csp(
            obj(
                """{"connectDomains":["https://api.example.com","https://x.com; script-src *"],
                "resource_domains":["https://cdn.example.com","*"],
                "frameDomains":["https://embed.example.com"]}""",
            ),
        )
        assertTrue(csp, csp.contains("connect-src https://api.example.com;"))
        assertTrue(csp, csp.contains("script-src 'unsafe-inline' https://cdn.example.com;"))
        // The bridge is a JavaScript interface every frame would see: declared frames are not allowed on Android.
        assertTrue(csp, csp.contains("frame-src 'none'"))
        assertFalse(csp, csp.contains("embed.example.com"))
    }

    @Test
    fun plainOriginRejectsKeywordsAndInjection() {
        assertTrue(McpAppDocument.isPlainOrigin("https://api.example.com"))
        assertTrue(McpAppDocument.isPlainOrigin("*.static.example.com"))
        assertTrue(McpAppDocument.isPlainOrigin("wss://live.example.com:443/path"))
        assertFalse(McpAppDocument.isPlainOrigin("*"))
        assertFalse(McpAppDocument.isPlainOrigin("data:"))
        assertFalse(McpAppDocument.isPlainOrigin("'unsafe-eval'"))
        assertFalse(McpAppDocument.isPlainOrigin("https://a.com;"))
        assertFalse(McpAppDocument.isPlainOrigin("https://a.com:abc"))
    }

    @Test
    fun appHtmlIsReadFromTextOrBlobWithItsCsp() {
        val text = McpAppDocument.htmlOf(
            obj("""{"contents":[{"uri":"ui://a","mimeType":"text/html;profile=mcp-app","text":"<p>hi</p>","_meta":{"ui":{"csp":{"connectDomains":["https://api.a.com"]}}}}]}"""),
        )
        assertNotNull(text)
        assertEquals("<p>hi</p>", text!!.first)
        assertTrue(McpAppDocument.csp(text.second).contains("connect-src https://api.a.com;"))
        val blob = McpAppDocument.htmlOf(obj("""{"contents":[{"uri":"ui://a","mimeType":"text/html","blob":"PHA+aGk8L3A+"}]}"""))
        assertEquals("<p>hi</p>", blob!!.first)
        assertNull(McpAppDocument.htmlOf(obj("""{"contents":[{"uri":"ui://a","mimeType":"application/json","text":"{}"}]}""")))
    }

    @Test
    fun documentPutsTheCspBeforeAnyAppMarkup() {
        val doc = McpAppDocument.build("<script>evil()</script>", null)
        assertTrue(doc.indexOf("Content-Security-Policy") < doc.indexOf("evil()"))
        assertTrue(doc.indexOf("__allternitDeliver") < doc.indexOf("evil()"))
    }
}
