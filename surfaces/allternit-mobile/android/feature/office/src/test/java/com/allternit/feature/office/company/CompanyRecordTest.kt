package com.allternit.feature.office.company

import com.allternit.feature.artifacts.str
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The company record is shared by the web, both phones and Gizzi Code: a lost field or a lost save loses someone's company. */
class CompanyRecordTest {
    private fun resource(name: String) = checkNotNull(javaClass.classLoader?.getResourceAsStream(name)) { name }.use { it.readBytes().toString(Charsets.UTF_8) }
    private val packed get() = resource("office-company-packed.txt").trim()
    private val company get() = Json.parseToJsonElement(resource("office-company.json")) as JsonObject

    /** The cloud, holding rows the way cloud-api answers them. */
    private class Cloud(var rows: List<JsonObject> = emptyList(), private val asText: Boolean = false, var status: Int = 200) : AccountCalls {
        val writes = mutableListOf<Triple<String, String, JsonObject>>()
        override suspend fun call(method: String, path: String, body: JsonObject?): AccountReply {
            if (status != 200) return AccountReply(status)
            if (method == "GET") return AccountReply(200, buildJsonObject { put("projects", JsonArray(rows)) })
            val sent = checkNotNull(body)
            writes += Triple(method, path, sent)
            val meta = sent.getValue("metadata")
            val row = buildJsonObject { put("id", if (method == "POST") "row-new" else path.removePrefix("/")); put("title", sent.str("title")); put("metadata", if (asText) JsonPrimitive(meta.toString()) else meta) }
            rows = rows.filter { it.str("id") != row.str("id") } + row
            return AccountReply(200, buildJsonObject { put("project", row) })
        }
    }

    private fun row(id: String, org: String, rev: String, data: String = packed, asText: Boolean = false, deleted: Boolean = false): JsonObject {
        val meta = buildJsonObject { put("officeCompany", org); put("officeRev", rev); put("officeData", data); put("archived", true) }
        return buildJsonObject { put("id", id); put("metadata", if (asText) JsonPrimitive(meta.toString()) else meta); if (deleted) put("deleted_at", "2026-12-01") }
    }

    @Test fun `one change keeps every other field, unknown ones too`() {
        val opened = CompanyPack.unpack(packed)
        assertEquals(company, opened)
        val changed = CompanyPack.unpack(CompanyPack.pack(opened.with("name", "Harbor Bakery")))
        assertEquals("Harbor Bakery", changed.str("name"))
        assertEquals(company, changed.with("name", "Corner Bakery"))
        assertEquals(company["futureField"], changed["futureField"])
    }

    @Test fun `edits to seats, brain and docs keep fields this app does not know`() {
        val extra = JsonPrimitive("keep me")
        val seat = (company.items("seats")[1] as JsonObject).with("later", extra)
        val start = company.with("seats", listOf(company.items("seats")[0], seat).toJson())
        val out = start.changeSeat("s2") { it.with("title", "CFO") }
        assertEquals(extra, (out.items("seats")[1] as JsonObject)["later"])
        assertEquals("CFO", (out.items("seats")[1] as JsonObject).str("title"))
        assertEquals(start["futureField"], out["futureField"])
        assertEquals(start["docs"], out["docs"])

        val blank = blankCompany("Sam").with("later", extra)
        val (learned, id) = blank.addFacts(listOf(Found("Oven", "Thing", "Serviced in May")), null)
        assertEquals("Serviced in May", learned.brain()?.thing(id.first())?.facts?.single()?.text)
        assertEquals(extra, learned["later"])
    }

    @Test fun `a newer revision in the account is never written over`() = runBlocking {
        val cloud = Cloud(listOf(row("r1", "personal", "rev-2")))
        val account = CompanyAccount("personal", cloud)
        assertEquals(CompanySave.Failed(SaveProblem.Changed), account.save(Kept("r1", "rev-1", true, company)))
        assertTrue(cloud.writes.isEmpty())
        assertEquals("rev-2", (account.load() as CompanyLoad.Ok).kept?.rev)
    }

    @Test fun `saving keeps the row, moves the revision and can be opened again`() = runBlocking {
        val cloud = Cloud(listOf(row("other", "org_9", "x"), row("gone", "personal", "y", deleted = true), row("r1", "personal", "rev-1", asText = true)), asText = true)
        val account = CompanyAccount("personal", cloud)
        val opened = checkNotNull((account.load() as CompanyLoad.Ok).kept)
        assertEquals("r1", opened.id)
        val saved = account.save(opened.copy(company = opened.company.with("name", "Harbor Bakery"))) as CompanySave.Ok
        assertEquals("r1", saved.id)
        val (method, path, body) = cloud.writes.single()
        assertEquals("PATCH", method); assertEquals("/r1", path); assertEquals("Harbor Bakery (Office)", body.str("title"))
        val again = checkNotNull((account.load() as CompanyLoad.Ok).kept)
        assertEquals(saved.rev, again.rev)
        assertEquals(company, again.company.with("name", "Corner Bakery"))
    }

    @Test fun `the first save makes one bot row, and an unreachable account makes none`() = runBlocking {
        val cloud = Cloud()
        val account = CompanyAccount("org_1", cloud)
        assertNull((account.load() as CompanyLoad.Ok).kept)
        assertEquals("row-new", (account.save(Kept(null, null, true, company)) as CompanySave.Ok).id)
        assertEquals("POST", cloud.writes.single().first)
        assertEquals("bot", cloud.writes.single().third.str("kind"))
        cloud.status = 0
        assertEquals(CompanySave.Failed(SaveProblem.Offline), account.save(Kept(null, null, true, company)))
        cloud.status = 401
        assertEquals(CompanySave.Failed(SaveProblem.SignIn), account.save(Kept(null, null, true, company)))
        assertEquals(1, cloud.writes.size)
    }

    @Test fun `a record too big for the account is refused before anything is sent`() = runBlocking {
        val cloud = Cloud()
        val noise = java.util.Random(7).let { r -> CharArray(120_000) { ('!'.code + r.nextInt(90)).toChar() }.concatToString() }
        assertEquals(CompanySave.Failed(SaveProblem.Big), CompanyAccount("personal", cloud).save(Kept(null, null, true, company.with("name", noise))))
        assertTrue(cloud.writes.isEmpty())
    }

    @Test fun `the device copy keeps the record and that it is unsaved`() {
        val kept = Kept("r1", null, true, company)
        assertEquals(kept, Kept.from(kept.json().toString()))
        assertNull(Kept.from("not json"))
    }

    private fun seat(json: String) = Seat(Json.parseToJsonElement(json) as JsonObject)
    private fun limit(item: Long, day: Long?) = SeatCap(CapMode.Limit, item, day)

    @Test fun `a seat's rule becomes the cap the computer keeps`() {
        assertEquals(SeatCap(CapMode.Ask), SeatCap.of(seat("""{"id":"a"}""")))
        assertEquals(SeatCap(CapMode.Ask), SeatCap.of(seat("""{"id":"a","yes":"person","limit":50}""")))
        assertEquals(SeatCap(CapMode.Ask), SeatCap.of(seat("""{"id":"a","yes":"a later rule"}""")))
        assertEquals(SeatCap.NONE, SeatCap.of(seat("""{"id":"a","yes":"same","limit":50}""")))
        assertEquals(limit(1999, null), SeatCap.of(seat("""{"id":"a","yes":"limit","limit":19.99,"limitDay":null}""")))
        assertEquals(limit(20_000, 50_000), SeatCap.of(seat("""{"id":"a","yes":"limit","limit":200,"limitDay":500}""")))
        // Nothing readable allows nothing.
        assertEquals(limit(0, 0), SeatCap.of(seat("""{"id":"a","yes":"limit","limitDay":"lots"}""")))
        // A bot in two seats is held to the tighter one.
        val two = Json.parseToJsonElement("""{"seats":[{"id":"a","yes":"same","holder":{"kind":"bot","name":"Ada","botId":"b1"}},{"id":"b","yes":"limit","limit":5,"holder":{"kind":"bot","name":"Ada","botId":"b1"}}]}""") as JsonObject
        assertEquals("b" to limit(500, null), two.capFor("b1")?.let { it.first.id to it.second })
        assertNull(two.capFor("b2"))
    }

    @Test fun `a cap tighter on the computer is loosened only by the person's own edit`() {
        val ask = SeatCap(CapMode.Ask)
        assertEquals(ask, SeatCap.next(SeatCap.NONE, ask, emptySet()))
        assertEquals(ask, SeatCap.next(limit(500, null), ask, setOf(CapPart.Item, CapPart.Day)))
        assertEquals(SeatCap.NONE, SeatCap.next(SeatCap.NONE, ask, setOf(CapPart.Mode)))
        // Only the part that was changed may get looser.
        assertEquals(limit(900, 1000), SeatCap.next(limit(900, null), limit(100, 1000), setOf(CapPart.Item)))
        assertEquals(limit(100, null), SeatCap.next(limit(900, null), limit(100, 1000), setOf(CapPart.Day)))
        // Tighter always goes through.
        assertEquals(limit(100, 300), SeatCap.next(limit(100, 300), limit(900, null), emptySet()))
        assertEquals(ask, SeatCap.next(ask, SeatCap.NONE, emptySet()))
        // A cap that can't be read counts as ask, and a broken answer is not "no caps".
        val book = CapBook.from(Json.parseToJsonElement("""{"caps":[{"botId":"b1","mode":"later","version":3}]}"""))
        assertEquals(ask, book?.rows?.get("b1")?.cap)
        assertNull(CapBook.from(Json.parseToJsonElement("""{"error":"x"}""")))
    }

    @Test fun `private details are taken out before a document is saved or read`() {
        val all = mapOf("bank" to true, "id" to true, "pay" to true, "health" to true)
        val text = "Bread is \$4.\nPassword: hunter2\nCard 4111 1111 1111 1111\nSSN 123-45-6789\nAna's salary is 900\nDiagnosis: flu"
        val out = clean(text, all)
        assertTrue(out.startsWith("Bread is \$4."))
        listOf("hunter2", "4111", "6789", "900", "flu").forEach { assertTrue(it, it !in out) }
        val open = clean(text, emptyMap())
        assertTrue("hunter2" !in open)
        assertTrue("4111 1111 1111 1111" in open)
    }
}
