package com.allternit.feature.projects

import org.junit.Assert.*
import org.junit.Test
import com.allternit.core.api.ApiResult
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.*

class SpacesBoundaryTest {
    @Test fun successfulCreateDoesNotBecomeRetryableWhenShelfRefreshFails() = runBlocking {
        val state = ProjectSpacesState("owner", currentAccount = { "owner" }, request = { method, _, _, _ ->
            if (method == "POST") ApiResult.Ok(buildJsonObject { put("id", "saved-space") })
            else ApiResult.HttpError(503, "unavailable", "Retry refresh")
        })
        assertTrue(state.change("POST", "spaces", buildJsonObject { put("name", "Studio") }))
        assertEquals("saved-space", state.selected)
        assertFalse(state.ready)
        assertNotNull(state.error)
        state.load()
        assertEquals("saved-space", state.selected)
        assertNotNull(state.error)
    }
    @Test fun refreshOrRevocationRejectsTheOldShelfResponse() {
        val boundary = SpaceLoadBoundary("owner")
        val before = boundary.ticket()
        assertTrue(boundary.accepts(before, "owner"))
        boundary.invalidate()
        assertFalse(boundary.accepts(before, "owner"))
        assertTrue(boundary.accepts(boundary.ticket(), "owner"))
        assertFalse(boundary.accepts(boundary.ticket(), "different-account"))
        assertFalse(SpaceLoadBoundary(null).accepts(0, null))
    }
    @Test fun workspaceUsesCoworkRowIdAndAccountOnlyNeverUsesRuntime() {
        val workspace = LibraryProject(ProjectMode.Code, "display-alias", "Code", null, false, false, 0, 0, "", workspaceRowId = "canonical-cowork")
        assertEquals(ProjectPlacementTarget("canonical-cowork", true), ProjectPlacementTarget.forProject(workspace))
        assertEquals(ProjectPlacementTarget("cloud-project", false), ProjectPlacementTarget.forProject(workspace.copy(nativeId = "cloud-project", onAccount = true)))
        val bot = workspace.copy(mode = ProjectMode.Bot, nativeId = "cowork-bot-id", workspaceRowId = null)
        assertEquals(ProjectPlacementTarget("cowork-bot-id", true), ProjectPlacementTarget.forProject(bot))
    }
}
