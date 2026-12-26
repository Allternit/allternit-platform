package com.allternit.feature.automation

import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.time.LocalDateTime
import java.time.ZoneId

class FlowTest {
    private val dir: File = generateSequence(File("").absoluteFile) { it.parentFile }.map { File(it, "docs/contracts/automation-tasks/fixtures") }.first { it.isDirectory }
    private fun fixture(name: String): JsonObject = Json.parseToJsonElement(File(dir, "$name.json").readText()).jsonObject
    private fun definition(name: String): FlowDef = fixture(name).let { FlowDef(it.child("definition") ?: it) }
    private fun step(json: String): JsonObject = Json.parseToJsonElement(json).jsonObject
    private fun ids(steps: List<JsonObject>) = steps.map { it.str("id") }

    private val odd = step("""{"id":"new_kind","kind":"hologram","title":"Later","after":["do"],"beam":{"x":[1,2.50,null]}}""")
    private val one = step("""{"id":"do","kind":"bot","title":"Do it","after":[],"botId":"b1","instructions":"Look","timeoutMinutes":45}""")

    // Nothing is dropped

    @Test fun `every definition fixture saves back as it came`() {
        listOf("definition-chase-unpaid-invoices", "definition-fix-a-bug", "definition-morning-iphone").forEach { n ->
            val d = definition(n)
            assertTrue(n, d.steps.isNotEmpty())
            assertEquals(n, d.json, d.withSteps(d.steps).json)
            assertEquals(n, emptyList<FlowProblem>(), FlowEdit.problems(d))
            assertEquals(n, ids(d.steps).toSet(), ids(FlowEdit.ordered(d.steps)).toSet())
        }
    }

    @Test fun `adding after each step keeps every other step's own fields`() {
        listOf("definition-chase-unpaid-invoices", "definition-fix-a-bug", "definition-morning-iphone").forEach { n ->
            val before = definition(n).steps
            before.forEach { at ->
                val (after, id) = FlowEdit.add(before, at.str("id"), "app")
                assertEquals(before.size + 1, after.size)
                before.forEach { s ->
                    val now = after.first { it.str("id") == s.str("id") }
                    assertEquals("$n ${s.str("id")}", s.without("after").without("branch"), now.without("after").without("branch"))
                }
                assertNotNull(after.firstOrNull { it.str("id") == id })
            }
        }
    }

    @Test fun `a step this build does not know survives add and remove`() {
        val (more, id) = FlowEdit.add(listOf(one, odd), "do", "command")
        val moved = more.first { it.str("id") == "new_kind" }
        assertEquals(listOf(id), moved.words("after"))
        assertEquals(odd["beam"], moved["beam"])
        assertEquals(listOf(one, odd), FlowEdit.remove(more, id))
    }

    @Test fun `a text brings its yes and takes it along`() {
        val (steps, id) = FlowEdit.add(listOf(one), "do", "text")
        val ask = steps.single { it.str("kind") == "ask" }
        assertEquals(listOf(id), ask.words("covers"))
        assertEquals(listOf(ask.str("id")), steps.first { it.str("id") == id }.words("after"))
        assertNotNull(FlowEdit.keepReason(steps, ask.str("id").orEmpty()))
        assertEquals(listOf(one), FlowEdit.remove(steps, id))
    }

    @Test fun `yes and no sides stay on their side`() {
        val (q, ifId) = FlowEdit.add(listOf(one), "do", "if")
        val (yes, a) = FlowEdit.add(q, ifId, "command", "yes")
        val (both, b) = FlowEdit.add(yes, ifId, "draft", "no")
        assertEquals("yes", both.first { it.str("id") == a }.child("branch").str("is"))
        assertEquals("no", both.first { it.str("id") == b }.child("branch").str("is"))
        assertNotNull(FlowEdit.keepReason(both, ifId))
        val (front, c) = FlowEdit.add(both, ifId, "app", "yes")
        assertEquals("yes", front.first { it.str("id") == c }.child("branch").str("is"))
        assertNull(front.first { it.str("id") == a }.child("branch"))
        assertEquals(listOf(c), front.first { it.str("id") == a }.words("after"))
    }

    @Test fun `a task that says more than a routine holds is not made into one`() {
        val d = FlowEdit.fresh("Look", "Look", "b1", "0 9 * * *", "America/Chicago")
        assertTrue(FlowEdit.staysRoutine(d))
        assertFalse(FlowEdit.staysRoutine(d.withSteps(d.steps.map { it.with("timeoutMinutes" to JsonPrimitive(45)) })))
        assertFalse(FlowEdit.staysRoutine(d.with("brain" to js("codex/gpt"))))
        assertFalse(FlowEdit.staysRoutine(d.with("start" to step("""{"kind":"ask"}"""))))
    }

    @Test fun `a moved routine keeps what the server put on its step`() {
        val moved = FlowDef(step("""{"format":1,"id":"atm_1","name":"Old","version":1,"migratedFrom":"routine:r1","steps":[]}""")).withSteps(listOf(one.with("id" to js("bot"), "workdir" to js("/w"))))
        val mine = FlowEdit.fresh("New", "Look twice", "b1", "0 9 * * *", "UTC").let { it.withSteps(FlowEdit.add(it.steps, "do", "command").first) }
        val out = FlowEdit.overMoved(moved, mine)
        assertEquals("atm_1", out.id)
        assertEquals("routine:r1", out.json.str("migratedFrom"))
        assertEquals("New", out.name)
        assertEquals("/w", out.steps[0].str("workdir"))
        assertEquals("Look twice", out.steps[0].str("instructions"))
        assertEquals("do", out.steps[0].str("id"))
        assertEquals(2, out.steps.size)
    }

    // Fixtures

    @Test fun `runs decode with their steps and holds`() {
        listOf("run-done" to "done", "run-failed" to "failed", "run-needs-you" to "needs_you", "run-result-unknown" to "needs_you", "run-running" to "running", "run-waiting" to "waiting").forEach { (n, state) ->
            val r = FlowRun.parse(fixture(n).child("run")!!)!!
            assertEquals(n, state, r.state)
            assertTrue(n, r.steps.orEmpty().isNotEmpty())
            assertEquals(n, state == "needs_you", r.needsYou != null)
            assertEquals(n, state == "waiting", r.waiting != null)
        }
        assertEquals("result_unknown", FlowRun.parse(fixture("run-result-unknown").child("run")!!)!!.needsYou!!.reason)
    }

    @Test fun `an approval shows every recipient and the whole text`() {
        val raw = fixture("approval-text-3").child("approval")!!
        val a = Approval.parse(raw)!!
        assertTrue(a.whole)
        assertEquals(raw.words("notices"), a.notices)
        assertEquals(3, a.items.size)
        raw.list("items").forEachIndexed { i, item ->
            val rows = Approval.rows(a.items[i])
            val action = item.child("action")
            assertTrue(rows.any { it.first == "To" && action.str("to").orEmpty() in it.second })
            assertTrue(rows.any { it.first == "Text" && it.second == action.str("body") })
            assertTrue(rows.any { it.first == "From" && it.second == item.child("display").str("fromLabel") })
        }
    }

    @Test fun `a call shows who, why, the longest length and its tries`() {
        val a = Approval.parse(fixture("approval-call-2-tries").child("approval")!!)!!
        assertTrue(a.whole)
        val rows = Approval.rows(a.items.single()).map { it.first }
        assertTrue(rows.containsAll(listOf("From", "To", "Why", "Longest", "Tries")))
    }

    @Test fun `an approval with a part that can't be shown can't be approved`() {
        val raw = fixture("approval-text-3").child("approval")!!
        val strange = raw.list("items").map { it.with("action" to step("""{"type":"fax","to":"+16125550141"}""")) }
        assertFalse(Approval.parse(raw.with("items" to JsonArray(strange)))!!.whole)
        assertFalse(Approval.parse(raw.without("hash"))!!.whole)
        assertFalse(Approval.parse(raw.without("notices"))!!.whole)
    }

    @Test fun `an app action shows an argument of any shape`() {
        val item = ApprovalItem("e", "app", "", emptyList(), step("""{"type":"app","connectorId":"crm","tool":"update","args":{"id":7,"tags":["a","b"],"to":{"name":"Ana"}},"extra":"x"}"""))
        val rows = Approval.rows(item).toMap()
        assertEquals("7", rows["Id"])
        assertTrue(rows["Tags"]!!.contains("a") && rows["Tags"]!!.contains("b"))
        assertTrue(rows["To"]!!.contains("Ana"))
        assertEquals("x", rows["Extra"])
    }

    private fun approval(action: String, recipients: String = "[]"): Approval = Approval.parse(
        step("""{"id":"a1","hash":"h","notices":[],"items":[{"action":$action,"display":{"recipients":$recipients}}]}"""),
    )!!

    @Test fun `a chat with no name can't be approved, a named one can`() {
        val text = """{"type":"text","chatId":"chat-9","body":"Running late"}"""
        val unnamed = approval(text, """[{"address":"chat-9"}]""")
        assertFalse(unnamed.whole)
        assertTrue(unnamed.unnamedChat)
        assertFalse(Approval.rows(unnamed.items.single()).any { "chat-9" in it.second })
        val named = approval(text, """[{"name":"Ana","address":"chat-9"}]""")
        assertTrue(named.whole)
        assertFalse(named.unnamedChat)
    }

    @Test fun `a reply shows who gets it, what it says and its files`() {
        val a = approval(
            """{"type":"app","connectorId":"gmail","tool":"reply","args":{"body":"See attached","approvedReply":{"to":[{"address":"ana@x.com"}],"cc":["bo@x.com"],"bcc":[],"subject":"Re: Invoice","body":"See attached","files":[{"name":"inv.pdf","sha256":"ab"}],"threadId":"t1"}}}""",
        )
        assertTrue(a.whole)
        val rows = Approval.rows(a.items.single())
        listOf("To" to "ana@x.com", "Cc" to "bo@x.com", "Subject" to "Re: Invoice", "Text" to "See attached", "Files" to "inv.pdf").forEach { assertTrue(it.first, it in rows) }
        assertEquals(1, rows.count { it.second == "See attached" })
    }

    @Test fun `a reply with a part that can't be read can't be approved`() {
        assertFalse(approval("""{"type":"app","connectorId":"gmail","tool":"reply","args":{"approvedReply":{"to":[{"name":"Ana"}],"subject":"Re","body":"Hi"}}}""").whole)
    }

    @Test fun `the items list becomes rows, and a moved routine shows once`() {
        val items = fixture("items-list").list("items").mapNotNull { FlowItem.parse(it) }
        assertTrue(items.isNotEmpty())
        val rows = mergeRows(items, emptyList(), FlowPlace.Computer)
        assertEquals(items.count { it.source in setOf("flow", "routine", "loop", "goal") }, rows.size)
        val gone = rows.first().copy(type = TaskType.Routine, id = "moved", item = null)
        assertFalse(mergeRows(items, listOf(gone), FlowPlace.Computer).any { it.id == "moved" })
        assertEquals(listOf(gone), mergeRows(emptyList(), listOf(gone), FlowPlace.OldComputer))
    }

    // The calendar

    private fun daily(zone: String): AutoTask {
        val d = FlowEdit.fresh("Look", "Look", "b1", "0 9 * * *", zone).with("id" to js("atm_1"))
        return mergeRows(listOf(FlowItem.of(d)), emptyList(), FlowPlace.Account).single()
    }

    @Test fun `a time in another zone shows at this phone's hour`() {
        val here = ZoneId.of("America/Chicago")
        val now = LocalDateTime.of(2026, 1, 12, 0, 0)
        assertEquals(LocalDateTime.of(2026, 1, 12, 8, 0), CronWords.upcoming(daily("America/New_York"), 3, now, here).first())
        assertEquals(LocalDateTime.of(2026, 1, 12, 9, 0), CronWords.upcoming(daily("America/Chicago"), 3, now, here).first())
    }

    @Test fun `the hour stays right across a clock change`() {
        // New York is on summer time from 8 March 2026; Phoenix never changes.
        val days = CronWords.upcoming(daily("America/New_York"), 4, LocalDateTime.of(2026, 3, 7, 0, 0), ZoneId.of("America/Phoenix"))
        assertEquals(7, days.first { it.dayOfMonth == 7 }.hour)
        assertEquals(6, days.first { it.dayOfMonth == 9 }.hour)
    }

    // Numbers and plans

    @Test fun `phone numbers are read as people type them`() {
        assertEquals("+16125550142", FlowEdit.phone("(612) 555-0142"))
        assertEquals("+442079460000", FlowEdit.phone("+44 20 7946 0000"))
        assertEquals("{{item.phone}}", FlowEdit.phone("{{item.phone}}"))
        assertFalse(FlowEdit.isPhone(FlowEdit.phone("5550142")))
    }

    @Test fun `plans are told apart from chat-only ones`() {
        assertEquals("claude", planBrain("claude-cli/opus")?.vendor)
        assertEquals("chatgpt", planBrain("codex/gpt")?.vendor)
        assertNull(planBrain("allternit/glm-5.3"))
        assertTrue(isChatOnlyBrain("copilot-plan/gpt"))
        assertFalse(isChatOnlyBrain("openrouter/gpt"))
    }
}
