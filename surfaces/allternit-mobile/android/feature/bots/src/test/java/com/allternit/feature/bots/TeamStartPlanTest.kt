package com.allternit.feature.bots

import org.junit.Assert.assertEquals
import org.junit.Test

class TeamStartPlanTest {
    private fun step(id: String, deps: List<String> = emptyList(), gate: Boolean = false, out: String? = null, list: List<String> = emptyList()) =
        BundledPlanStep(id, "T$id", "b", gate, "obj$id", deps, out, list)

    private val team = TeamTemplate("t", "Team", "", "", listOf("b"), emptyList(), emptyList(), null, briefLabel = "Goal?")

    @Test fun ordersDependenciesFirst() {
        val plan = listOf(step("c", listOf("b")), step("a"), step("b", listOf("a")))
        assertEquals(listOf("a", "b", "c"), TeamStartPlan.ordered(plan).map { it.id })
    }

    @Test fun reusesBotByTemplateIdOnce() {
        val m = TeamStartPlan.matchBots(listOf("x", "y", "x"), listOf("1" to "x", "2" to null, "3" to "x"))
        assertEquals(mapOf("x" to "1"), m)
    }

    @Test fun kickoffMatchesWeb() {
        val msg = TeamStartPlan.kickoffMessage(team, step("a", gate = true, out = "notes", list = listOf("one", "two")), " build it ")
        assertEquals(
            "Ta: obja\n\nGoal? build it\n\nHand on: notes.\n\nStop and ask me to approve before this result moves on.\n\n" +
                "End your report with this checklist, marking [x] only for steps you actually finished:\nChecklist:\n[ ] 1. one\n[ ] 2. two", msg,
        )
    }

    @Test fun failureNamesWhatWasMade() {
        assertEquals("Nope. Already made, and left in place: bot A, the project \"P\".", TeamStartPlan.failureMessage("Nope.", listOf("bot A", "the project \"P\"")))
        assertEquals("Nope.", TeamStartPlan.failureMessage("Nope.", emptyList()))
    }
}
