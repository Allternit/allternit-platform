package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import java.io.File
import java.util.Locale
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What leaves the app for the 3D office, and what 3D may ask for. The cases are shared with the web, iOS and the 3D page (COMPANY-FEED.md). */
class CompanyFeedTest {
    private fun read(name: String) = Json.parseToJsonElement(checkNotNull(javaClass.classLoader?.getResourceAsStream(name)) { name }.use { it.readBytes().toString(Charsets.UTF_8) }) as JsonObject
    private val catalog = CompanyCatalog(Json.parseToJsonElement(File("src/main/assets/office-company-catalog.json").readText()) as JsonObject)
    private val cases = read("company-feed.cases.json")
    private val words = read("office-scrub.cases.json")
    private val mail = words.items("needs").flatMap { listOfNotNull((it as JsonObject).str("mail"), it.str("draft")) }
    private fun lines(key: String) = words.items(key).map { it as JsonObject }
    private fun obj(vararg pairs: Pair<String, Any?>): JsonObject = JsonObject(pairs.associate { (k, v) -> k to when (v) { null -> JsonNull; is JsonObject -> v; is JsonArray -> v; is Number -> JsonPrimitive(v); else -> JsonPrimitive(v.toString()) } })
    private fun list(vararg o: JsonObject) = JsonArray(o.toList())
    private fun texts(o: List<String>) = JsonArray(o.map { JsonPrimitive(it) })

    /** `office-scrub.cases.json` holds what the web's own scrubber answered. */
    @Test fun `takes out what the web takes out`() {
        val scrub = CompanyScrubber(words.section("company"), mail)
        assertTrue(lines("texts").size > 40 && lines("strict").size > 10)
        for (l in lines("texts")) assertEquals(l.str("text"), l.str("out"), scrub(l.str("text"), l.num("max")!!.toInt()))
        for (l in lines("strict")) assertEquals(l.str("text"), l.str("out"), scrub.strictly(l.str("text"), l.num("max")!!.toInt()))
        // The web leaves these in; an amount or an address is private however it is written.
        assertEquals("The oven plan is [left out] now", scrub("The oven plan is 14.50 now", 80))
        assertEquals("Write to [left out]", scrub("Write to josé@harbor.test", 80))
    }

    @Test fun `nothing private leaves in any field`() {
        val dirty = lines("texts").mapNotNull { it.str("text") }.filter { "Refund $90" !in it }
        val company = words.section("company").with("joined", texts(listOf("engineering")))
            .with("crew", obj("engineering" to JsonObject(dirty.indices.associate { "r$it" to JsonPrimitive("b$it") })))
            .with("rules", obj("engineering" to texts(dirty))).with("kind", "A bakery that pays late")
            .with("seats", JsonArray(dirty.mapIndexed { i, t -> obj("id" to "s$i", "title" to t, "limit" to 98765, "holder" to obj("kind" to "person", "name" to t)) }))
        val feed = companyFeed(
            FeedSource(
                FeedStatus.Ready, company, catalog, dirty.mapIndexed { i, t -> FeedBot("b$i", t, "originals/pip", "working", t, listOf(0 to t)) },
                dirty.mapIndexed { i, t -> FeedCard("c$i", "b$i", 1, t, t, 0, null) },
                dirty.mapIndexed { i, t -> FeedNeed("n$i", "b$i", t) } + FeedNeed("mail", "b0", "Offer for Pine Street", mail = true) + FeedNeed("quiet", "b0", "Project Heron?", quiet = true),
                dirty.mapIndexed { i, t -> FeedRoom("r$i", t, listOf("b0"), listOf(Triple("b0", t, "2:01"))) },
            ),
            CompanyScrubber(company, mail),
        ).toString().lowercase(Locale.ROOT)
        for (secret in listOf(
            "landlord wants twelve percent more", "pine street", "pays late", "4417", "$45", "14.5", "hunter2", "abc def", "4111", "6789", "x1234567",
            "12345678", "salary", "prescription", "joe@", "x.test", "base64", "heron", "98765", "bakery",
        )) assertFalse(secret, secret in feed)
        assertTrue("What isn't private still reads normally", "writing the export" in feed)
    }

    @Test fun `questions, teams and seats as the pages show them`() {
        val company = obj(
            "joined" to texts(listOf("support", "engineering")), "crew" to obj("engineering" to obj("lead" to "kai")),
            "renewals" to list(obj("id" to "r1", "n" to "Domain", "d" to 14, "a" to 12, "year" to 1, "m" to 3)),
            "seats" to list(obj("id" to "you", "title" to "Owner", "boss" to null)),
        )
        fun make(status: FeedStatus) = companyFeed(
            FeedSource(
                status, company, catalog, listOf(FeedBot("kai", "Kai", "originals/lovo#2", "working", "Fixing"), FeedBot("pal", "Pal", "originals/pip", "idle", "")),
                listOf(FeedCard("t1", "kai", 2, "Sign-in", "", 140, "q1")), listOf(FeedNeed("q1", "kai", "Release it?"), FeedNeed("q2", "kai", "Which name?")),
            ), CompanyScrubber(company, emptyList()),
        )
        val feed = make(FeedStatus.Ready)
        fun rows(key: String) = feed.items(key).map { it as JsonObject }
        // The catalog's order, whatever order the teams were added in, and bots without a team last.
        assertEquals(catalog.teams.map { it.id }.filter { it == "support" || it == "engineering" } + "yours", rows("teams").map { it.str("id") })
        assertEquals("waiting", rows("bots")[0].str("state"))
        // The question no job carries is on the board too, once, under "Needs you".
        assertEquals(listOf("q1", "q2"), rows("cards").map { it.str("need") })
        assertEquals(listOf(2, 2), rows("cards").map { it.num("col")?.toInt() })
        assertEquals(100, rows("cards")[0].num("p")?.toInt())
        assertEquals("""[{"id":"r1","name":"Domain","day":14,"month":3,"yearly":true}]""", feed["renewals"].toString())
        assertEquals("""[{"id":"you","title":"Owner","holder":"empty","name":""}]""", feed["people"].toString())
        // No company: no floors, but its bots still go.
        assertEquals(JsonArray(emptyList()), make(FeedStatus.None)["teams"])
        assertEquals(2, make(FeedStatus.None).items("bots").size)

        // Every field is one the contract names, in a list the contract names.
        val messages = cases.items("company").map { (it as JsonObject).section("message") }
        for ((key, value) in feed) {
            assertTrue(key, messages.any { key in it })
            val allowed = messages.flatMap { it.items(key) }.flatMap { (it as? JsonObject)?.keys.orEmpty() }.toSet()
            (value as? JsonArray).orEmpty().forEach { item -> assertTrue("$key: $item", allowed.containsAll((item as? JsonObject)?.keys.orEmpty())) }
        }
    }

    @Test fun `opens only what was sent`() {
        val asks = cases.section("toApp")
        val sent = cases.items("company").map { it as JsonObject }.first { it.str("name") == asks.str("after") }.section("message")
        // Typing and setup need caps this app doesn't answer to yet, so those requests are dropped as well.
        for (ask in asks.items("ok")) assertEquals(ask.toString(), (ask as JsonObject).str("type") in setOf("say", "setup-set"), OfficeWord.read(ask, sent) == null)
        for (ask in asks.items("dropped")) assertNull(ask.toString().take(200), OfficeWord.read(ask as JsonObject, sent))
        assertNull(OfficeWord.read(buildJsonObject { put("type", "company-action"); put("action", "open-bot"); put("botId", "planner") }, null))
    }
}
