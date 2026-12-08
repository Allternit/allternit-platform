package com.allternit.feature.projects

import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class ProjectPadNegotiationTest {
    private val local = buildJsonObject {
        put("view", "al"); put("layout", "pad"); put("updatedAt", 123)
        putJsonObject("data") { put("notes", "local notes"); put("newerField", "preserve me") }
    }
    @Test fun onlyTheExactFullFallbackEchoPreservesLocalAl() {
        assertEquals(local, ProjectPadNegotiation.merge(local, ProjectPadNegotiation.wire(local, false), false))
        val list = JsonObject(local + ("view" to JsonPrimitive("list")))
        assertEquals(list, ProjectPadNegotiation.merge(local, list, false))
        val changed = JsonObject(ProjectPadNegotiation.wire(local, false) + ("data" to buildJsonObject { put("notes", "edited elsewhere"); put("newerField", "preserve me") }))
        assertEquals(changed, ProjectPadNegotiation.merge(local, changed, false))
        val newerTimestamp = JsonObject(ProjectPadNegotiation.wire(local, false) + ("updatedAt" to JsonPrimitive(124)))
        assertEquals(newerTimestamp, ProjectPadNegotiation.merge(local, newerTimestamp, false))
    }
    @Test fun serverViewWinsOnSupportingRuntimeAndDowngradeCannotReuseCapability() {
        val remote = ProjectPadNegotiation.wire(local, false)
        assertEquals(remote, ProjectPadNegotiation.merge(local, remote, true))
        assertEquals(local, ProjectPadNegotiation.wire(local, true))
        assertEquals(remote, ProjectPadNegotiation.wire(local, false))
        assertEquals(remote, ProjectPadNegotiation.merge(null, remote, false))
    }
}
