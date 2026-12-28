package com.allternit.feature.models

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ModelCostTest {
    private fun obj(text: String) = Json.parseToJsonElement(text) as JsonObject

    @Test
    fun pricesKeepWhatMattersAndDropFloatNoise() {
        val expected = mapOf(
            3.0 to "$3.00", 15.0 to "$15.00", 0.075 to "$0.075", 0.36 to "$0.36", 0.11249999999999999 to "$0.1125", 0.5 to "$0.50",
            0.99999 to "$1.00", 0.0 to "$0.00", 0.00005 to "$0.0001", 0.00004 to "<$0.0001",
        )
        expected.forEach { (value, text) -> assertEquals(text, formatUsdPer1M(value)) }
        assertEquals("–", formatUsdPer1M(null))
        assertEquals("1,048,576", formatContext(1_048_576))
        assertEquals("–", formatContext(null))
    }

    @Test
    fun cloudRowsSkipHiddenAndOpenOnes() {
        val rows = parseCloudCostRows(
            obj(
                """{"data":[
                {"id":"claude-sonnet-5.5","name":"Anthropic: Claude Sonnet 5.5","context_length":1000000,"default":true,"pricing":{"input_per_1m_usd":3.0,"output_per_1m_usd":15.0}},
                {"id":"gpt-4o","hidden":true},{"id":"open-one","lane":"open"}]}""",
            ),
        )
        assertEquals(listOf("allternit/claude-sonnet-5.5"), rows.map { it.id })
        assertEquals("Claude Sonnet 5.5", rows[0].name)
        assertEquals("Sonnet 5.5", cloudDefaultName(rows, "claude-cli/claude-opus-5-5"))
    }

    /** The catalog lists about 300 providers; only the ones in use, plus the current pick's, may get a tab. */
    @Test
    fun aCatalogProviderDoesNotGetATab() {
        val catalog = (1..300).map { obj("""{"provider_id":"cat-$it","status":"missing","authenticated":false,"details":{"provider_type":"api"}}""") }
        val used = listOf(
            obj("""{"provider_id":"ollama","status":"not_required","authenticated":true,"details":{"provider_type":"local"}}"""),
            obj("""{"provider_id":"openrouter","status":"ok","authenticated":true,"details":{"provider_type":"api"}}"""),
            obj("""{"provider_id":"codex-cli","status":"missing","authenticated":false,"details":{"provider_type":"subprocess"}}"""),
            obj("""{"provider_id":"claude-cli","status":"ok","authenticated":true,"details":{"provider_type":"subprocess"}}"""),
            obj("""{"provider_id":"aider","status":"not_installed","authenticated":false,"details":{"provider_type":"subprocess"}}"""),
        )
        val sidecar = obj("""{"provider_id":"allternit-sidecar","status":"not_required","authenticated":true,"details":{"provider_type":"local"}}""")
        val ollama = mapOf("ollama" to parseLocalModels("ollama", obj("""{"models":[{"name":"llama3.2:latest"}]}""")))
        // "Ready" with no model listed: the engine may not even be installed.
        assertEquals(listOf("allternit", "claude-cli", "codex-cli", "openrouter"), costTabs(buildCostProviders(emptyList(), used + sidecar), null).map { it.id })
        val providers = buildCostProviders(emptyList(), catalog + used + sidecar, ollama)
        assertEquals(listOf("allternit", "claude-cli", "codex-cli", "openrouter", "ollama"), costTabs(providers, null).map { it.id })
        assertEquals(listOf("allternit", "claude-cli", "codex-cli", "cat-7", "openrouter", "ollama"), costTabs(providers, "cat-7/x").map { it.id })
    }

    @Test
    fun aFailedReadIsNeverAnEmptyBalanceOrAnEmptyPlan() {
        assertNull(parseCloudCredits(obj("""{"error":"down"}""")))
        assertEquals("–", creditsText(true, null))
        assertEquals("None left", creditsText(true, parseCloudCredits(obj("""{"balance_usd":0}"""))))
        assertNull(parsePlanLeft(obj("""{"status":"error","message":"runtime unreachable"}""")))
        assertNull(parsePlanLeft(obj("""{"status":"ok","quota":{"windows":[{"id":"5h","label":"5-hour"}]}}""")))
        assertEquals("5-hour: 38% left.", parsePlanLeft(obj("""{"status":"ok","quota":{"windows":[{"id":"7d","label":"Weekly","usedRatio":0.1},{"id":"5h","label":"5-hour","usedRatio":0.62}]}}"""))?.sentence())
    }
}
