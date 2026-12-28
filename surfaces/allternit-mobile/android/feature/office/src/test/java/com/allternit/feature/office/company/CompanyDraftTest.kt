package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Set up's one draft on the pages and in 3D. The same cases as the web's setup-link.test.ts and iOS. */
class CompanyDraftTest {
    private val catalog = CompanyCatalog(Json.parseToJsonElement(File("src/main/assets/office-company-catalog.json").readText()) as JsonObject)
    private val nothing = CompanyScrubber(EMPTY_OBJECT, emptyList())
    private fun draft(json: String) = CompanyDraft(Json.parseToJsonElement(json) as JsonObject, catalog)
    private val cafe = draft("""{"biz":"restaurant","step":4,"far":4}""")
    private fun steps(d: CompanyDraft, asking: Boolean = false) = setupFor(d, nothing, asking = asking).let { it.num("step")?.toInt() to it.num("far")?.toInt() }
    private fun CompanyDraft.said(key: String) = saved.str(key)

    @Test fun `goes on in 3D at the step the page was on, and on the page at the step of the last choice`() {
        assertEquals(0 to 0, steps(draft("{}")))
        assertEquals(1 to 1, steps(draft("""{"step":0}""")))
        assertEquals(5 to 5, steps(cafe))
        assertEquals(2 to 5, steps(draft("""{"biz":"restaurant","step":1,"far":4}""")))
        assertEquals(9 to 9, steps(cafe, asking = true))
        val placed = cafe.apply(SetupKey.Where, listOf("here"))
        assertEquals(Triple("here", 6, 6), Triple(placed.said("place"), placed.step, placed.far))
        val read = cafe.apply(SetupKey.Read, listOf("deep"))
        assertEquals(Triple("deep", 3, 4), Triple(read.said("depth"), read.step, read.far))
        assertEquals(JsonObject(mapOf("step" to JsonNull)), setupFor(cafe, nothing, made = true))
    }

    @Test fun `refuses a value that is not on its lists`() {
        for ((key, value) in listOf(
            SetupKey.Business to listOf("nope"), SetupKey.Read to listOf("Read it all"), SetupKey.Size to listOf("me", "few"), SetupKey.Where to emptyList(),
            SetupKey.Decide to listOf("5000"), SetupKey.Types to listOf("dish", "made-up"), SetupKey.Teams to listOf("field", "engineering"),
        )) assertEquals(key.id, cafe.saved, cafe.apply(key, value).saved)
    }

    @Test fun `keeps the draft when the same business is picked again, and starts over for another`() {
        val less = cafe.apply(SetupKey.Teams, listOf("field"))
        assertEquals(listOf("field"), less.apply(SetupKey.Business, listOf("restaurant")).teamsOn.map { it.id })
        val other = less.apply(SetupKey.Business, listOf("dentist"))
        assertEquals("dentist", other.business.id)
        assertTrue(other.teamsOn.size > 1)
    }

    @Test fun `gives a type back with its relationships, and leaves a bot out that was left out`() {
        val ids = cafe.choices.map { it.id }
        val less = cafe.apply(SetupKey.Types, ids.drop(1))
        assertTrue(less.links.size < cafe.links.size)
        val back = less.apply(SetupKey.Types, ids)
        assertEquals(cafe.links.toSet(), back.links.toSet())
        assertEquals(cafe.types, back.types)
        val alone = draft("""{"biz":"restaurant","off":["field/Booking Desk"]}""").apply(SetupKey.Teams, listOf("field"))
        assertTrue("field/Booking Desk" in alone.off)
        assertEquals(listOf("field"), alone.teamsOn.map { it.id })
    }

    @Test fun `never puts a private word of yours in a message, not even in an id`() {
        val mine = cafe.addType("Heron deal").set("name", "Heron deal").set("have", Json.parseToJsonElement("""{"${cafe.knowledge[0].name}":{"from":"Heron salaries.pdf"}}"""))
        // A mail that says it makes it private.
        val scrub = CompanyScrubber(EMPTY_OBJECT, listOf("Heron deal"))
        val parts = listOf(MakePart(MakeKind.Type, "own-1", "Heron deal", MakeState.Failed("Heron deal")), MakePart(MakeKind.File, mine.files[0].name, mine.files[0].name, MakeState.Waiting))
        val sent = setupFor(mine, scrub, parts = parts)
        assertFalse(sent.toString(), "heron" in sent.toString().lowercase())
        val ids = sent.section("draft").items("types").mapNotNull { it.textOrNull() }
        assertEquals(cafe.types.size + 1, ids.size)
        // The code the web gives the same name, so a choice made there is known here.
        assertEquals("own-tjnlef", ids.last())
        assertEquals(listOf("Heron deal"), mine.apply(SetupKey.Types, listOf(ids.last())).types.map { it.name })
    }

    @Test fun `tries only failed parts again`() {
        fun part(key: String, state: MakeState) = MakePart(MakeKind.Team, key, key, state)
        val parts = listOf(part("field", MakeState.Ready), part("buying", MakeState.Failed("Busy")), part("finance", MakeState.Failed("Busy")), part("hiring", MakeState.Making))
        fun states(list: List<MakePart>) = setupFor(cafe, nothing, made = true, parts = list).items("build").map { (it as JsonObject).str("state") }
        assertEquals(listOf("done", "failed", "failed", "doing"), states(parts.again("team:field")))
        assertEquals(listOf("done", "failed", "wait", "doing"), states(parts.again("team:finance")))
        assertEquals(listOf("done", "wait", "wait", "doing"), states(parts.again(null)))
    }

    @Test fun `a bot that gets a seat after Create follows the answer from Set up`() {
        fun company(made: Boolean) = Json.parseToJsonElement("""{"made":$made,"setup":{"decide":"person"},"seats":[{"id":"a","title":"CTO"},{"id":"b","title":"CMO","yes":"same"}]}""") as JsonObject
        val (open, ruled) = company(true).seats()
        assertEquals("person", company(true).startingRule(open))
        assertEquals(null, company(true).startingRule(ruled))
        assertEquals(null, company(false).startingRule(open))
    }
}
