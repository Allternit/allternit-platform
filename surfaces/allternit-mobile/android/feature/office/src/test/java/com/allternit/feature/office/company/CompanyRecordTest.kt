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
