package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.GroupNotSaid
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
    private val ALL_CAPS = setOf("company", "places", "archive", "screen", "chats", "setup")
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
    }

    @Test fun `nothing private leaves in any field`() {
        val dirty = lines("texts").mapNotNull { it.str("text") }.filter { "Refund $90" !in it }
        fun thing(name: String, readers: String, vararg facts: String) = JsonArray(listOf(JsonPrimitive(name), JsonPrimitive(name), JsonPrimitive(readers), JsonArray(facts.map { texts(listOf(it)) })))
        val film = obj(
            "name" to dirty[0], "kinds" to JsonObject(dirty.associateWith { EMPTY_OBJECT }), "s" to JsonArray(listOf(texts(listOf(dirty[0], "owns heron", dirty[1])))),
            "n" to JsonObject(dirty.mapIndexed { i, t -> "f$i" to thing(t, "all", "heron fact") }.toMap() + ("secret" to thing("Heron plan", "hiring"))),
            "l" to JsonArray(listOf(texts(listOf("f0", "f1", "owns heron")), texts(listOf("f0", "secret", "owns heron")))),
        )
        val files = dirty.mapIndexed { i, t -> obj("id" to "x$i", "n" to t, "b" to JsonArray(listOf(texts(listOf("p1", "Heron part", "heron text"))))) }
        val company = words.section("company").with("joined", texts(listOf("engineering")))
            .with("brains", words.section("company").section("brains").with("film", film)).with("docs", JsonArray(words.section("company").items("docs") + files))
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

    @Test fun `the archive names only what the person may read`() {
        fun thing(name: String, readers: String?) = JsonArray(listOf(JsonPrimitive(name), JsonPrimitive("Customer"), JsonPrimitive(readers), JsonArray(emptyList())))
        fun links(vararg l: List<String>) = JsonArray(l.map { texts(it) })
        val company = obj(
            "seats" to list(
                obj("id" to "you", "title" to "Owner", "reads" to texts(listOf("support")), "holder" to obj("kind" to "person", "name" to "Joe").with("you", JsonPrimitive(true))),
                obj("id" to "s2", "title" to "Hiring", "reads" to texts(listOf("hiring")), "holder" to obj("kind" to "person", "name" to "Ann")),
            ),
            "brains" to obj(
                "main" to obj(
                    "name" to "Company brain", "kinds" to obj("Customer" to EMPTY_OBJECT), "s" to links(listOf("Customer", "knows", "Customer"), listOf("Customer", "has", "Gone")),
                    "n" to obj("a" to thing("Alone", "all"), "co" to thing("Harbor", "support office"), "b" to thing("Bakery", "all"), "no" to thing("Not yours", "hiring"), "bad" to thing("No readers", null)),
                    "l" to links(listOf("co", "b", "sells to"), listOf("co", "b", "again"), listOf("co", "no", "x"), listOf("b", "b", "x")),
                ),
                "film" to obj("name" to "Film", "n" to obj("co" to thing("Studio", "all"), "cut" to thing("Cut", "all")), "l" to links(listOf("cut", "co", "of"))),
            ),
            "docs" to list(obj("id" to "d1", "n" to "Prices.XLSX", "b" to JsonArray(listOf(JsonArray(emptyList()), JsonArray(emptyList())))), obj("id" to "d2", "n" to "notes")),
        )
        fun make(status: FeedStatus) = companyFeed(FeedSource(status, company, catalog), CompanyScrubber(company, emptyList()))
        val feed = make(FeedStatus.Ready)
        val (main, film) = feed.items("brains").map { it as JsonObject }
        // Most links first. An id two brains share goes out with its brain in front.
        assertEquals(listOf("main/co", "b", "a"), main.items("things").map { (it as JsonObject).str("id") })
        assertEquals("""[{"from":"main/co","to":"b"}]""", main["links"].toString())
        assertEquals("""[{"name":"Customer","count":3}]""", main["kinds"].toString())
        assertEquals("""[["Customer","Customer"]]""", main["kindLinks"].toString())
        assertEquals(2, main.num("hidden")?.toInt())
        assertFalse("Not yours" in feed.toString() || "No readers" in feed.toString())
        assertEquals("""[{"from":"cut","to":"film/co"}]""", film["links"].toString())
        assertEquals("""[{"id":"d1","name":"Prices.XLSX","kind":"Sheet","parts":2},{"id":"d2","name":"notes","kind":"File","parts":0}]""", feed["docs"].toString())
        assertEquals(JsonArray(emptyList()), make(FeedStatus.Loading)["brains"])

        // Back from 3D: each name finds its own thing, and a change lands in the brain it is in.
        for ((name, at) in listOf("film/co" to ("film" to "co"), "main/co" to ("main" to "co"), "cut" to ("film" to "cut"), "co" to ("main" to "co"))) {
            assertEquals(name, at, company.findThing(name)?.let { (brain, thing) -> brain.key to thing.id })
        }
        assertNull(company.findThing("film/b"))
        val changed = company.addFact("co", "Opens at nine", "film")
        assertEquals(listOf("Opens at nine"), changed.findThing("film/co")?.second?.facts?.map { it.text })
        assertEquals(company.findThing("main/co"), changed.findThing("main/co"))
        // A thing this person may not read has no place in 3D.
        assertEquals(OfficePlace("archive"), OfficePlace("thing", "no").within(feed))
        assertEquals(OfficePlace("thing", "film/co"), OfficePlace.of(CompanyPlace("thing", "film/co"), company).within(feed))
    }

    @Test fun `offers only what this page can show`() {
        val feed = companyFeed(FeedSource(FeedStatus.None, EMPTY_OBJECT, catalog), CompanyScrubber(EMPTY_OBJECT, emptyList()))
        val old = feed.fitted(setOf("company", "places"))
        for (key in listOf("brains", "docs", "channels", "appCaps")) assertNull(key, old[key])
        assertEquals(texts(listOf("watch-screen")), feed.fitted(setOf("company", "places", "screen"))["appCaps"])
        assertEquals(texts(listOf("say", "watch-screen", "setup")), feed.fitted(ALL_CAPS)["appCaps"])
    }

    @Test fun `a room is a meeting while its bots talk`() {
        fun room(live: Boolean) = companyFeed(
            FeedSource(FeedStatus.None, EMPTY_OBJECT, catalog, rooms = listOf(FeedRoom("r", "launch", listOf("b"), listOf(Triple("b", "Friday works", "9:41")), live))), CompanyScrubber(EMPTY_OBJECT, emptyList()),
        ).items("rooms")[0] as JsonObject
        assertEquals("meeting", room(true).str("kind"))
        assertEquals(texts(listOf("", "", "")), room(true)["end"])
        assertEquals("chat", room(false).str("kind"))
        assertEquals(texts(listOf("quiet", "Friday works", "")), room(false)["end"])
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

    @Test fun `sends a team of your own like any other, with private words taken out and no lead when it has none`() {
        val teams = read("own-teams.cases.json").items("teams").map { it as JsonObject }
        val own = list(teams[0].with("goal", "Answer rosa@bakery.example the same day"), teams[1])
        val written = obj("own" to own)
        val company = written.with("crew", obj("own-k3f9a2" to obj("b-m1l4aa" to "mila")))
        fun make(status: FeedStatus, c: JsonObject) = companyFeed(FeedSource(status, c, catalog, listOf(FeedBot("mila", "Mila", "originals/pip", "idle", ""))), CompanyScrubber(c, emptyList()))
        val feed = make(FeedStatus.Ready, company)
        val (bake, orders) = feed.items("teams").map { it as JsonObject }
        assertEquals(listOf("own-k3f9a2", "Morning bake", "Mila", "mila"), listOf("id", "name", "lead", "leadId").map { bake.str(it) })
        assertEquals(JsonArray(emptyList()), bake["jobs"])
        assertFalse("bakery.example" in feed.toString())
        assertEquals(listOf("own-c4k3zz", "Cake orders", ""), listOf("id", "name", "lead").map { orders.str(it) })
        assertFalse("leadArt" in orders || "leadId" in orders)
        assertEquals("""[{"team":"own-k3f9a2","count":2},{"team":"own-c4k3zz","count":2}]""", feed["seats"].toString())
    }

    @Test fun `a job whose question is open waits for you, and the question goes out once`() {
        val company = obj("joined" to texts(listOf("support")), "crew" to obj("support" to obj("lead" to "kai")))
        val cards = companyFeed(
            FeedSource(
                FeedStatus.Ready, company, catalog, listOf(FeedBot("kai", "Kai", "originals/pip", "working", "Fixing")),
                listOf(FeedCard("t1", "kai", 1, "Sign-in", "", 0, "q1"), FeedCard("t2", "kai", 1, "Export", "", 0, "q1")), listOf(FeedNeed("q1", "kai", "Release it?")),
            ), CompanyScrubber(company, emptyList()),
        ).items("cards").map { it as JsonObject }
        assertEquals(listOf("q1", null), cards.map { it.str("need") })
        assertEquals(listOf(2, 1), cards.map { it.num("col")?.toInt() })
    }

    @Test fun `does only what was sent`() {
        val asks = cases.section("toApp")
        val sent = cases.items("company").map { it as JsonObject }.first { it.str("name") == asks.str("after") }.section("message")
        val setup = cases.section("toFloor").items("company-setup").map { it as JsonObject }.first { it["build"] is JsonArray }
        for (ask in asks.items("ok")) {
            val word = OfficeWord.read(ask as JsonObject, sent, ALL_CAPS, setup)
            assertTrue(ask.toString(), word != null)
            if (word is OfficeWord.Say) assertNull(ask.toString(), word.wrong)
        }
        val dropped = asks.items("dropped").map { it as JsonObject }
        for (ask in dropped.filter { it.str("type") != "say" }) assertNull(ask.toString().take(200), OfficeWord.read(ask, sent, ALL_CAPS, setup))
        // Words always get an answer, also when they can't go.
        val refused = dropped.filter { it.str("type") == "say" }.mapNotNull { OfficeWord.read(it, sent, ALL_CAPS) as? OfficeWord.Say }.map { it.wrong }
        assertEquals(listOf(GroupNotSaid.Reason.Room, GroupNotSaid.Reason.Empty, GroupNotSaid.Reason.TooLong), refused.take(3))
        assertFalse(null in refused)

        fun say(text: String, n: Number = 1) = obj("type" to "say", "n" to n, "roomId" to "chat1", "text" to text)
        fun wrong(text: String) = (OfficeWord.read(say(text), sent, ALL_CAPS) as OfficeWord.Say).wrong
        assertEquals(OfficeWord.Say(1, "chat1", "/delete", null), OfficeWord.read(say("  /delete \n"), sent, ALL_CAPS))
        assertNull(wrong("x".repeat(4000)))
        assertEquals(GroupNotSaid.Reason.TooLong, wrong("\uD83D\uDE00".repeat(2001)))
        assertNull(OfficeWord.read(say("Hi", 1.5), sent, ALL_CAPS))
        assertNull(OfficeWord.read(say("Hi"), sent, setOf("company", "places")))
        assertEquals(OfficeWord.Say(1, "chat1", "Hi", GroupNotSaid.Reason.Room), OfficeWord.read(say("Hi"), null, ALL_CAPS))

        fun watch(bot: String?) = obj("type" to "watch-screen", "botId" to bot)
        assertEquals(OfficeWord.Watch("planner"), OfficeWord.read(watch("planner"), sent, ALL_CAPS))
        assertEquals(OfficeWord.Watch(null), OfficeWord.read(watch(null), sent, ALL_CAPS))
        assertNull(OfficeWord.read(watch("nobody"), sent, ALL_CAPS))
        assertNull(OfficeWord.read(watch("planner"), sent, setOf("company", "places", "chats")))
        assertNull(OfficeWord.read(buildJsonObject { put("type", "company-action"); put("action", "open-bot"); put("botId", "planner") }, null, ALL_CAPS))
    }

    /** 3D still says `map` for what the pages call "Right now" in People and teams. */
    @Test fun `the map of 3D is Right now`() {
        val ask = obj("type" to "company-action", "action" to "open-page", "page" to "map")
        val now = CompanyPlace("people", "now")
        assertEquals(OfficeWord.OpenPage(now), OfficeWord.read(ask, EMPTY_OBJECT, setOf("company", "places")))
        assertEquals(OfficePlace("map"), OfficePlace.of(now, EMPTY_OBJECT))
        assertEquals(OfficePlace("people"), OfficePlace.of(CompanyPlace("people"), EMPTY_OBJECT))
        assertEquals(OfficePlace("people"), OfficePlace.of(CompanyPlace("people", "teams"), EMPTY_OBJECT))
    }

    @Test fun `takes only choices the open setup was sent`() {
        val (open, building, closed) = cases.section("toFloor").items("company-setup").map { it as JsonObject }
        fun set(key: String, value: Any?) = obj("type" to "setup-set", "key" to key, "value" to value)
        fun reads(ask: JsonObject, setup: JsonObject? = open, caps: Set<String> = ALL_CAPS) = OfficeWord.read(ask, null, caps, setup)
        assertEquals(OfficeWord.Choose(SetupKey.Business, listOf("shop")), reads(set("business", "shop")))
        assertEquals(OfficeWord.Choose(SetupKey.Types, listOf("dish", "booking")), reads(set("types", texts(listOf("dish", "booking", "dish")))))
        assertEquals(OfficeWord.Choose(SetupKey.Teams, emptyList()), reads(set("teams", texts(emptyList()))))
        for (bad in listOf(set("name", "Evil"), set("business", "not-in-options"), set("business", texts(listOf("shop"))), set("types", "dish"), set("types", texts(listOf("dish", "made-up"))), set("size", null), set("limit", "5000"))) {
            assertNull(bad.toString(), reads(bad))
        }
        val create = obj("type" to "setup-ask-create")
        assertEquals(OfficeWord.AskToCreate, reads(create))
        for (ask in listOf(create, set("business", "shop"))) {
            assertNull(reads(ask, closed)); assertNull(reads(ask, null)); assertNull(reads(ask, caps = setOf("company", "places")))
        }
        fun retry(id: String) = reads(obj("type" to "setup-retry", "id" to id), building)
        assertEquals(OfficeWord.MakeAgain("brain"), retry("brain"))
        assertNull(retry("hiring"))
        assertNull(retry("nobody"))
    }

    @Test fun `the same words never go out twice`() {
        val book = OfficeSayBook()
        assertEquals(OfficeSayBook.Turn.Send, book.take(1))
        assertEquals(OfficeSayBook.Turn.Wait, book.take(1))
        assertEquals(OfficeSayBook.Turn.Answer(OfficeSaid(2, reason = GroupNotSaid.Reason.Busy)), book.take(2))
        book.done(OfficeSaid(1, ok = true))
        assertEquals(OfficeSayBook.Turn.Answer(OfficeSaid(1, ok = true)), book.take(1))
        // A refused one never went out, so its number may try again.
        assertEquals(OfficeSayBook.Turn.Send, book.take(2))
        book.done(OfficeSaid(2, reason = GroupNotSaid.Reason.Offline))
        assertEquals(OfficeSayBook.Turn.Send, book.take(2))
        assertEquals("""{"type":"said","n":2,"ok":false,"reason":"offline"}""", OfficeSaid(2, reason = GroupNotSaid.Reason.Offline).json().toString())
    }
}
