package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Teams of the owner's own. The cases are the ones every app shares (`own-teams.cases.json`), with the same checks as the web's own.test.ts. */
class CompanyOwnTest {
    private fun asset(name: String) = Json.parseToJsonElement(File("src/main/assets/office-company-$name.json").readText())
    private val catalog = CompanyCatalog(asset("catalog") as JsonObject, asset("roles") as JsonObject, asset("looks") as JsonArray)
    private val cases = Json.parseToJsonElement(checkNotNull(javaClass.classLoader?.getResourceAsStream("own-teams.cases.json")).use { it.readBytes().toString(Charsets.UTF_8) }) as JsonObject
    private val same: NameOf = { _, was -> was }
    private val own = cases.items("teams").map { OwnTeam(it as JsonObject) }
    private val account = rows("account").map { PlaceBot(it.str("id")!!, it.str("name")!!, it.str("team"), it.str("role")) }
    private val record = EMPTY_OBJECT.with("own", cases["teams"])

    private fun rows(key: String) = cases.items(key).map { it as JsonObject }
    private fun json(text: String) = Json.parseToJsonElement(text) as JsonObject
    private fun JsonObject.words(key: String) = items(key).mapNotNull { it.textOrNull() }
    private fun JsonObject.map() = entries.associate { it.key to it.value.textOrNull() }
    private fun team(id: String) = catalog.allTeams(own).first { it.id == id }

    @Test fun `reads saved teams, and a record from before there were any`() {
        assertEquals(own, readOwn(cases["teams"]))
        for (c in rows("read")) assertEquals(c.str("why"), c.words("ids"), readOwn(c["in"].takeIf { it != JsonNull }).map { it.id })
        val tidy = cases.section("tidy")
        assertEquals(tidy["out"], tidyOwn(OwnTeam(tidy.section("in"))).raw)
        // A record without teams of its own does not get an empty list by being read.
        assertEquals(emptyList<OwnTeam>(), EMPTY_OBJECT.own())
    }

    @Test fun `says what has to change before a team can be saved`() {
        for (t in own) assertEquals(emptyList<Wrong>(), wrongIn(t, own))
        for (c in rows("wrong")) assertEquals(
            c.str("why"), c.items("at").map { at -> (at as JsonArray).map { it.textOrNull() } }, wrongIn(OwnTeam(c.section("team")), own).map { listOf(it.at, it.field.id) },
        )
    }

    @Test fun `refuses a name other bots can't send work to, but never drops a bot that has one`() {
        fun shop(name: String, use: String = "") = OwnTeam(json("""{"id":"own-dddddd","name":"Shop","bots":[{"id":"b-dddddd","n":"$name","art":"originals/pip","job":"Sells"$use}]}"""))
        for (name in listOf("Mila/Otto", "list", "LIST", "?", "*", "Roster", " teammates ")) {
            assertEquals(name, listOf(Wrong("b-dddddd", WrongField.Name, CANT_REACH)), wrongIn(shop(name), own))
            assertEquals(name, 1, readOwn(JsonArray(listOf(shop(name).raw))).single().bots.size)
        }
        // A bot that is yours already keeps its name.
        assertEquals(emptyList<Wrong>(), wrongIn(shop("list", ""","use":"agent-shop""""), own))
        for (name in listOf("Lister", "Team mates", "Rosa")) assertEquals(name, emptyList<Wrong>(), wrongIn(shop(name), own))
    }

    @Test fun `knows for each place whether a bot is made, used, new or still a question`() {
        for (c in rows("fill")) {
            val answers = c.section("same").entries.associate { it.key to it.value.textOrNull()!! }
            val crew = c.section("crew").keys.associateWith { c.section("crew").section(it).entries.associate { e -> e.key to e.value.textOrNull()!! } }
            val filled = fillOf(buildOf(catalog.allTeams(own).filter { it.own != null }, emptySet(), answers, same), crew, account, answers)
            assertEquals(c.str("why"), c.section("out").map(), filled.associate { it.place.key to it.fill.id })
            val n = c.section("counts")
            fun count(key: String) = n.num(key)!!.toInt()
            assertEquals(c.str("why"), FillCount(count("all"), count("fresh"), count("reused"), count("open")), countOf(filled))
        }
        // A bot that has a place already can't take a second one.
        val row = fillOf(listOf(BuildTeam("x", "X", "", listOf(Place("k", "Otto", PLAIN_ART)), emptyList())), mapOf("sales" to mapOf("lead" to "agent-otto")), account).single()
        assertEquals(Triple(Fill.Clash, "agent-otto", true), Triple(row.fill, row.twin?.id, row.busy))
    }

    @Test fun `tells every bot, built-in or your own, what it owns and who has the rest`() {
        val bot = cases.section("bot")
        val want = bot.section("record")
        val otto = catalog.wordsFor(team(bot.str("team")!!), bot.str("key")!!, same)!!
        assertEquals(listOf("title", "tagline", "description", "welcomeMessage").map { want.str(it) }, listOf(otto.title, otto.tagline, otto.description, otto.welcome))
        assertEquals(want.words("owns") to want.words("starterPrompts"), otto.owns to otto.starters)
        assertTrue("Mila" in otto.prompt && "- Ordering from a supplier" in otto.prompt)
        assertEquals(otto.prompt, jobIn("Before.\n\n${otto.prompt}\n\nAfter."))
        val splitters = setOf("leadership/Chief of Staff", "own-c4k3zz/b-r0s4cc")
        for (t in catalog.allTeams(own)) for (p in placesOf(t, same)) {
            val at = placeKey(t.id, p.key)
            val words = catalog.wordsFor(t, p.key, same)!!
            assertTrue(at, words.owns.isNotEmpty())
            assertFalse(at, words.description == words.tagline)
            assertEquals(at, p.lead || at in splitters, "Split a big job" in words.prompt)
        }
    }

    @Test fun `changes its own part of the instructions and leaves the rest alone`() {
        val t = team("own-k3f9a2")
        val block = catalog.wordsFor(t, "b-0tt0bb", same)!!.prompt
        val next = catalog.wordsFor(t.copy(name = "Oven"), "b-0tt0bb", same)!!.prompt
        assertEquals("Speak softly.\n\n$block", withJob("Speak softly.", block))
        assertEquals("Speak softly.\n\n$next\n\nTEAM RULES:\n- Wash hands\n", withJob("${withJob("Speak softly.", block)}\n\nTEAM RULES:\n- Wash hands\n", next))
        // A dollar sign or a backslash in a job is plain text.
        assertEquals("OFFICE JOB:\n\$1 \\n\nEND OF OFFICE JOB", withJob(block, "OFFICE JOB:\n\$1 \\n\nEND OF OFFICE JOB"))
    }

    @Test fun `gives no two bots of a company the same name, and never renames yours`() {
        val planner = OwnTeam(json("""{"id":"own-pppppp","name":"Shop","bots":[{"id":"b-pppppp","n":"planner","art":"originals/pip","job":"Plans the shop"}]}"""))
        val names = buildOf(catalog.allTeams(listOf(planner)), emptySet(), emptyMap(), same).flatMap { t -> t.places.map { it.name } }
        assertEquals("planner", names[0])
        assertTrue("Planner (Engineering)" in names)
        assertEquals(names.size, names.map { it.lowercase() }.toSet().size)
    }

    @Test fun `offers every built-in team to every business, and keeps your own when the business changes`() {
        for (b in catalog.businesses) {
            val d = CompanyDraft(EMPTY_OBJECT.with("biz", b.id), catalog, own)
            assertEquals(b.id, catalog.teams.map { it.id }.toSet(), d.teams.filter { it.from != TeamFrom.Own }.map { it.team.id }.toSet())
        }
        val cafe = CompanyDraft(json("""{"biz":"restaurant","off":["own-c4k3zz","finance"],"more":["sales"]}"""), catalog, own)
        val dentist = cafe.choose(catalog.business("dentist")!!)
        assertEquals(setOf("own-c4k3zz"), dentist.off)
        assertEquals("own-k3f9a2", dentist.teamsOn.first().id)
        assertFalse("sales" in dentist.saved.words("more"))
        // An extra team is kept apart from the ones the business starts with.
        val extra = dentist.teams.first { it.from == TeamFrom.More }.team.id
        val on = dentist.turn(extra, true)
        assertTrue(on.teamsOn.any { it.id == extra } && extra in on.saved.words("more"))
        assertTrue(on.turn(extra, false).teamsOn.none { it.id == extra })
    }

    @Test fun `saves a team, moves a place to another bot and takes all of it out again`() {
        val made = json(
            """{"made":true,"later":{"x":1},"joined":["sales"],"crew":{"own-k3f9a2":{"b-m1l4aa":"m1","b-0tt0bb":"o1"},"sales":{"lead":"s1"}},"rules":{"own-k3f9a2":["Wash hands"]},"over":{"own-k3f9a2":"you"},
            "setup":{"off":["own-k3f9a2/b-0tt0bb","sales/Researcher"],"same":{"own-k3f9a2/b-0tt0bb":"new","sales/lead":"new"}},
            "seats":[{"id":"a","title":"Baker","holder":{"kind":"bot","name":"Mila","botId":"m1"}},{"id":"b","title":"Buyer","holder":{"kind":"bot","name":"otto"}}]}""",
        ).with("own", cases["teams"])
        val bake = made.own().first()
        val next = tidyOwn(bake.renamed("b-m1l4aa", "Mina").let { t -> t.withBots(t.bots.map { if (it.id == "b-0tt0bb") OwnBot(it.raw.with("use", "agent-otto").with("n", "Ottavio")) else it }) })
        val saved = made.saveOwn(next)
        assertEquals(mapOf("b-m1l4aa" to "m1", "b-0tt0bb" to "agent-otto"), saved.crew("own-k3f9a2"))
        assertEquals(setOf("sales/lead"), saved.section("setup").section("same").keys)
        assertEquals(listOf("Mina", "Ottavio"), saved.seats().map { it.holder?.name })
        assertEquals(made["later"], saved["later"])
        assertEquals(2, saved.own().size)
        // The place is free again: its old bot does not come back by itself.
        val back = saved.saveOwn(tidyOwn(next.withBots(next.bots.map { b -> OwnBot(b.raw.with("use", null as JsonElement?)) })))
        assertEquals(mapOf("b-m1l4aa" to "m1"), back.crew("own-k3f9a2"))

        val gone = saved.removeOwn("own-k3f9a2")
        assertEquals(listOf("own-c4k3zz"), gone.own().map { it.id })
        assertEquals(setOf("sales"), gone.section("crew").keys)
        assertEquals(listOf("sales/Researcher"), gone.section("setup").words("off"))
        for (key in listOf("rules", "over")) assertTrue(key, gone.section(key).isEmpty())
        assertFalse("own" in EMPTY_OBJECT.toggleTeam("sales", catalog))
    }

    @Test fun `a team of your own is in the company until it is turned off`() {
        assertEquals(setOf("own-k3f9a2", "own-c4k3zz"), record.inCompany())
        val less = record.toggleTeam("own-c4k3zz", catalog)
        assertEquals(setOf("own-k3f9a2"), less.inCompany())
        assertNull(less["joined"])
        assertEquals(record.inCompany(), less.toggleTeam("own-c4k3zz", catalog).inCompany())
        val more = record.toggleTeam("sales", catalog)
        assertEquals(setOf("sales"), more.joined())
        assertEquals("Make a baking plan for this Saturday", team("own-k3f9a2").jobs.single())
        assertEquals("" to null, team("own-c4k3zz").let { it.lead to it.leadKey })
        assertEquals("Mila" to "b-m1l4aa", team("own-k3f9a2").let { it.lead to it.leadKey })
    }

    @Test fun `a handle is never given twice`() {
        assertEquals("rosa", freeHandle("rosa", emptySet()))
        assertEquals("otto-3", freeHandle("otto", setOf("otto", "otto-2")))
        // A short one is longer in the account, and that name has to be free too.
        assertEquals("bo-2", freeHandle("bo", setOf("bo-bot")))
        assertEquals("bo-bot", agentName("bo"))
    }
}
