package com.allternit.feature.artifacts

import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class SiteCapabilitiesTest {
    private val entry = """{"id":"new","title":"New","description":"From server","requires":["forms"],"operations":[],"example":"  window.Allternit.submit(key, answers)\n"}"""

    private fun decode(rows: String) = decodeSiteCapabilities(Json.parseToJsonElement("""{"capabilities":[$rows]}"""))

    @Test fun preservesExampleAndEmptyOperations() {
        val row = decode(entry).single()
        assertEquals(listOf("forms"), row.requires)
        assertEquals(emptyList<String>(), row.operations)
        assertEquals("  window.Allternit.submit(key, answers)\n", row.example)
    }

    @Test fun rejectsAmbiguousIdsAndMalformedRequirements() {
        assertThrows(IllegalArgumentException::class.java) { decode("$entry,$entry") }
        assertThrows(IllegalArgumentException::class.java) { decode(entry.replace("[\"forms\"]", "[false]")) }
        assertEquals(emptyList<SiteCapability>(), decode(""))
    }
}
