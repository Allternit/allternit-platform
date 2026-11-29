package com.allternit.feature.bots.runtimes

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RuntimeChoicesTest {
    private fun obj(s: String) = Json.parseToJsonElement(s) as JsonObject
    private fun choice(id: String, kind: ChoiceKind, plan: String? = null) = RuntimeChoice(id = id, kind = kind, name = id, plan = plan)

    @Test fun cliIsNeverReady() {
        val r = readinessOf(choice("cli:claude-code", ChoiceKind.Cli), signedIn = true) { true }
        assertEquals(ChoiceReadiness.Needs("Needs a computer"), r)
    }

    @Test fun cloudIsReadyOnlyWhenSignedIn() {
        assertTrue(readinessOf(choice("cloud", ChoiceKind.Cloud), true) { false }.isReady)
        assertEquals(ChoiceReadiness.Needs("Sign in"), readinessOf(choice("cloud", ChoiceKind.Cloud), false) { true })
    }

    @Test fun planIsReadyWhenConnected() {
        val c = choice("plan:claude", ChoiceKind.Plan, plan = "claude")
        assertTrue(readinessOf(c, false) { it == "claude" }.isReady)
        assertFalse(readinessOf(c, true) { false }.isReady)
        // plan id falls back to the id suffix
        assertTrue(readinessOf(choice("plan:kimi", ChoiceKind.Plan), true) { it == "kimi" }.isReady)
    }

    @Test fun choicesDecodeOptionalAndFallBack() {
        assertNull(RuntimeRegistry.parseChoices(obj("""{"version":1,"runtimes":[]}""")))
        val parsed = RuntimeRegistry.parseChoices(obj("""{"choices":[{"id":"plan:chatgpt","new":1},{"id":"cloud"},{"id":"cli:codex","kind":"cli"}]}"""))!!
        assertEquals(listOf(ChoiceKind.Plan, ChoiceKind.Cloud, ChoiceKind.Cli), parsed.map { it.kind })
        assertEquals("chatgpt", parsed[0].plan)
        val fb = choicesOf(null, listOf(BUILT_IN_ALLTERNIT))
        assertEquals(listOf("cloud"), fb.map { it.id })
    }

    @Test fun thinkingMatchRule() {
        val t = ModelThinkingTable.parse(obj("""{"vendors":{"anthropic":{"term":"Effort","labels":{"high":"High"}}},
            "models":[{"match":["claude-opus-4-5"],"vendor":"anthropic","levels":["low","high"],"default":"high"},
                      {"match":["gpt-5*"],"levels":[]},{"match":["gpt-5-1"],"levels":["x"]}]}"""))
        val l = t.thinking("anthropic/Claude-Opus-4.5")!!
        assertEquals(listOf("low", "high"), l.levels)
        assertEquals("Effort", l.term)
        assertEquals("High", l.label("high"))
        assertEquals("Low", l.label("low"))
        assertNull(t.thinking("gpt-5-1")) // first match wins; empty levels = none
        assertNull(t.thinking("unknown"))
    }
}
