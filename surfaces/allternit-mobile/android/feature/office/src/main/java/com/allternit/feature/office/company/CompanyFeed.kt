package com.allternit.feature.office.company

import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.GroupNotSaid
import java.util.Locale
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.put

/*
 * The company as the 3D office may see it: names, states and short labels, never what a document, a fact or a renewal says
 * (web feed.ts, iOS CompanyFeed; contract: COMPANY-FEED.md version 2; `setup` is in CompanyDraft.kt).
 */

internal enum class FeedStatus(val id: String) { None("none"), Loading("loading"), Ready("ready") }

/** [state]: working, waiting or idle. [steps]: minutes since its first one today, and a plain label. */
internal data class FeedBot(val id: String, val name: String, val art: String, val state: String, val task: String, val steps: List<Pair<Int, String>> = emptyList())
/** [col]: its place in [FEED_COLS]. */
internal data class FeedCard(val id: String, val bot: String, val col: Int, val title: String, val status: String, val percent: Int, val need: String?)
/** [quiet]: asked in an incognito thread, so its words stay in the app. */
internal data class FeedNeed(val id: String, val bot: String?, val title: String, val mail: Boolean = false, val quiet: Boolean = false)
/** [messages]: who, what and when. [inSession]: its bots are at work on what was said last. */
internal data class FeedRoom(val id: String, val name: String, val who: List<String>, val messages: List<Triple<String, String, String>>, val inSession: Boolean = false)

/** [needs]: only the questions that wait for the owner now. */
internal class FeedSource(
    val status: FeedStatus, val company: JsonObject, val catalog: CompanyCatalog, val bots: List<FeedBot> = emptyList(),
    val cards: List<FeedCard> = emptyList(), val needs: List<FeedNeed> = emptyList(), val rooms: List<FeedRoom> = emptyList(),
)

internal val FEED_COLS = listOf("To do", "Working", "Needs you", "Done")
private const val NEEDS_YOU = 2
/** The team of bots that were made for no team. */
internal const val OTHER_BOTS = "yours"

/** What this app does when 3D asks, each with the cap of a 3D that reads its answer. */
private val ANSWERS = listOf("say" to "chats", "watch-screen" to "screen", "setup" to "setup")

internal fun texts(list: List<String>) = JsonArray(list.map { JsonPrimitive(it) })
private fun List<JsonElement>.ids(): Set<String> = mapNotNull { (it as? JsonObject)?.get("id").textOrNull() }.toSet()

/** The feed as a 3D page with these [caps] may get it. */
internal fun JsonObject.fitted(caps: Set<String>): JsonObject {
    val gone = (if ("archive" in caps) emptySet() else setOf("brains", "docs")) + (if ("chats" in caps) emptySet() else setOf("channels"))
    val can = ANSWERS.filter { it.second in caps }.map { it.first }
    val out = JsonObject(filterKeys { it !in gone })
    return if (can.isEmpty()) out else out.with("appCaps", texts(can))
}

/** The message without `type` and `version`. */
internal fun companyFeed(src: FeedSource, scrub: CompanyScrubber): JsonObject {
    val c = src.company
    // Without a company there are no floors; the bots still go, for the lobby.
    val joined = if (src.status == FeedStatus.Ready) c.inCompany() else emptySet()
    val known = src.catalog.allTeams(c.own()).filter { it.id in joined }
    val teamOf = src.bots.associate { b -> b.id to (known.firstOrNull { c.crew(it.id).containsValue(b.id) }?.id ?: OTHER_BOTS) }
    val byId = src.bots.associateBy { it.id }

    val teams = known.map { t ->
        val own = t.own != null
        // A team of your own can do without a lead.
        val led = t.leadKey
        val lead = led?.let { c.crew(t.id)[it] }?.let { byId[it] }
        val rules = c.rules(t)
        buildJsonObject {
            // Every word of a team of your own is yours, so all of it is checked. The catalog's words are its own.
            put("id", t.id); put("name", scrub(nameOfTeam(t, c::nameOf), 40, if (own) "A team of yours" else t.name))
            put("line", if (own) scrub(t.line, 90) else t.line); put("goal", if (own) scrub(t.goal, 90) else t.goal)
            put("lead", if (led == null) "" else scrub(lead?.name ?: nameOfLead(t, c::nameOf), 40, if (own) "The lead" else t.lead))
            put("cols", texts(FEED_COLS)); put("rules", texts(rules.take(8).map { scrub(it, 90) }))
            if (lead != null) put("leadId", lead.id)
            if (led != null) put("leadArt", lead?.art ?: t.art)
            put("jobs", texts(if (own) emptyList() else t.jobs.take(12).map { it.take(60) }))
            // The one the person added last. The rules a team starts with were not learned.
            rules.lastOrNull { it !in t.rules }?.let { put("newRule", scrub.strictly(it, 90)) }
        }
    }.toMutableList()
    val loose = src.bots.firstOrNull { teamOf[it.id] == OTHER_BOTS }
    if (src.status == FeedStatus.Ready && loose != null) teams += buildJsonObject {
        put("id", OTHER_BOTS); put("name", "Your other bots"); put("line", ""); put("goal", ""); put("lead", scrub(loose.name, 40))
        put("cols", texts(FEED_COLS)); put("rules", texts(emptyList())); put("jobs", texts(emptyList()))
    }
    val floors = teams.mapNotNull { it.str("id") }

    fun title(n: FeedNeed) = when { n.mail -> "An email waits for you"; n.quiet -> "A question waits for you"; else -> scrub(n.title, 120, "A question waits for you") }
    val bots = src.bots.map { b ->
        val need = src.needs.firstOrNull { it.bot == b.id }
        // As in Right now: a bot with an open question needs you, whatever else it is doing.
        val state = if (need != null) "waiting" else b.state
        val ask = if (state != "waiting") null else need?.let(::title) ?: "Waiting for you"
        val team = teamOf[b.id] ?: OTHER_BOTS
        buildJsonObject {
            put("id", b.id); put("team", team); put("name", scrub(b.name, 40, "Bot")); put("art", b.art); put("state", state); put("app", "")
            put("task", ask ?: scrub(b.task, 90))
            put("steps", JsonArray(b.steps.takeLast(8).map { (at, text) -> JsonArray(listOf(JsonPrimitive(at), JsonPrimitive(scrub(text, 60, "Working")))) }))
            // This app does not know which files a job left behind.
            put("files", texts(emptyList()))
            if (ask != null) put("ask", ask)
            if (team == OTHER_BOTS) put("yours", true)
        }
    }

    val asked = src.needs.map { it.id }.toSet()
    val carried = mutableSetOf<String>()
    val cards = src.cards.mapNotNull { card ->
        val team = teamOf[card.bot]?.takeIf { it in floors } ?: return@mapNotNull null
        // Work that waits for an answer is under Needs you, whatever its thread last said, and it carries that question once.
        val need = card.need?.takeIf { it in asked && carried.add(it) }
        buildJsonObject {
            put("id", card.id); put("team", team); put("col", if (need != null) NEEDS_YOU else card.col); put("title", scrub(card.title, 80, "A job")); put("bot", card.bot)
            put("note", scrub(card.status, 80)); put("p", card.percent.coerceIn(0, 100))
            if (need != null) put("need", need)
        }
    }.toMutableList()
    // A question no job carries still belongs on its team's board.
    for (n in src.needs) {
        val bot = n.bot ?: continue
        val team = teamOf[bot]?.takeIf { it in floors } ?: continue
        if (n.id in carried) continue
        cards += buildJsonObject { put("id", "need:${n.id}"); put("team", team); put("col", NEEDS_YOU); put("title", title(n)); put("bot", bot); put("note", "Waiting for you"); put("p", 0); put("need", n.id) }
    }

    return buildJsonObject {
        put("status", src.status.id); put("teams", JsonArray(teams)); put("bots", JsonArray(bots)); put("cards", JsonArray(cards))
        put("rooms", JsonArray(src.rooms.map { r ->
            buildJsonObject {
                put("id", r.id); put("name", scrub(r.name, 60, "Room"))
                // A meeting is one run of a group chat: it is on while the bots talk.
                put("kind", if (r.inSession) "meeting" else "chat"); put("who", texts(r.who)); put("limit", many(r.who.size, "bot"))
                put("msgs", JsonArray(r.messages.takeLast(12).map { (from, text, at) -> texts(listOf(from, scrub(text, 160), at)) }))
                put("end", texts(if (r.inSession) listOf("", "", "") else listOf("quiet", r.messages.lastOrNull()?.let { scrub(it.second, 120) } ?: "Nothing said yet", "")))
            }
        }))
        // 3D only opens a question, so its button says that. The answer stays in the app.
        put("needs", JsonArray(src.needs.map { n ->
            buildJsonObject {
                put("id", n.id)
                if (n.bot != null) { teamOf[n.bot]?.takeIf { it in floors }?.let { put("team", it) }; put("bot", n.bot) }
                put("title", title(n)); put("yes", "Open it"); put("done", "Answered")
            }
        }))
        put("seats", JsonArray(floors.map { id ->
            val desks = known.firstOrNull { it.id == id }?.let { it.bots.size + if (it.leadKey != null) 1 else 0 } ?: 0
            buildJsonObject { put("team", id); put("count", maxOf(desks, src.bots.count { teamOf[it.id] == id })) }
        }))
        // Names and days. What they cost stays in the app.
        put("renewals", JsonArray(c.renewals().filter { it.id.isNotEmpty() }.map { r ->
            buildJsonObject {
                put("id", r.id); put("name", scrub.strictly(r.name, 60, "A renewal")); put("day", r.day.coerceIn(1, 31))
                r.month?.takeIf { m -> r.yearly && m in 1..12 }?.let { put("month", it) }
                put("yearly", r.yearly)
                r.raw["need"].textOrNull()?.takeIf { it in asked }?.let { put("need", it) }
            }
        }))
        // Seats, titles and who holds them. A seat's rule and its limits stay in the app.
        val seats = c.seats().filter { it.id.isNotEmpty() }
        put("people", JsonArray(seats.map { s ->
            val held = s.holder
            buildJsonObject {
                put("id", s.id); put("title", scrub.strictly(s.title, 60, "A seat"))
                s.boss?.takeIf { b -> b != s.id && seats.any { it.id == b } }?.let { put("boss", it) }
                put("holder", when { held == null -> "empty"; held.isBot -> "bot"; else -> "person" })
                put("name", when { held == null -> ""; held.you && !held.isBot -> "You"; else -> scrub.strictly(held.name, 40, if (held.isBot) "Bot" else "Someone") })
            }
        }))
        put("brains", JsonArray(if (src.status == FeedStatus.Loading) emptyList() else brainsOf(c, scrub)))
        put("docs", JsonArray(if (src.status == FeedStatus.Loading) emptyList() else docsOf(c, scrub)))
        // Empty until the rooms agents share have a source here.
        put("channels", JsonArray(emptyList()))
        // Only a name from the catalog: a business in the person's own words stays here.
        val kind = c.str("kind")
        if (kind != null && src.catalog.businesses.any { it.name == kind }) put("business", buildJsonObject { put("kind", kind) })
    }
}

private const val MOST_THINGS = 250

/** Names and connections only. What the viewer may not read is a number, and nothing else tells it is there. */
private fun brainsOf(c: JsonObject, scrub: CompanyScrubber): List<JsonObject> {
    val reads = c.seats().filter { s -> s.holder?.let { it.raw["kind"].textOrNull() == "person" && it.you } == true }.flatMap { s -> s.raw.items("reads").mapNotNull { it.textOrNull() } }.toSet()
    // Readers that are missing or can't be read let nobody in.
    fun canSee(thing: BrainThing): Boolean = thing.raw.getOrNull(2).textOrNull()?.let { who -> who == "all" || who.split(' ').any { it in reads } } == true
    fun kindName(kind: String) = scrub.strictly(kind, 40, "Thing")
    return c.section("brains").mapNotNull { (key, raw) ->
        val b = CompanyBrain(key, raw as? JsonObject ?: return@mapNotNull null)
        val open = b.things.filter { canSee(it) }
        val ids = open.map { it.id }.toSet()
        val pairs = b.links.filter { it.from != it.to && it.from in ids && it.to in ids }.map { it.from to it.to }.distinct()
        val links = pairs.flatMap { listOf(it.first, it.second) }.groupingBy { it }.eachCount()
        // Most links first; the ones with as many keep their order.
        val sent = open.sortedByDescending { links[it.id] ?: 0 }.take(MOST_THINGS)
        val here = sent.map { it.id }.toSet()
        val kindOf = sent.map { kindName(it.type) }
        val kindLinks = b.typeLinks.filter { it.from in b.types && it.to in b.types }.map { kindName(it.from) to kindName(it.to) }.distinct()
        buildJsonObject {
            put("id", key); put("name", scrub.strictly(b.raw["name"].textOrNull(), 60, "Company brain"))
            put("kinds", JsonArray((b.types.map { kindName(it) } + kindOf).distinct().map { kind -> buildJsonObject { put("name", kind); put("count", kindOf.count { it == kind }) } }))
            put("kindLinks", JsonArray(kindLinks.map { (from, to) -> texts(listOf(from, to)) }))
            put("things", JsonArray(sent.mapIndexed { i, t -> buildJsonObject { put("id", c.outsideName(key, t.id)); put("name", scrub.strictly(t.name, 60, "Private")); put("kind", kindOf[i]) } }))
            put("links", JsonArray(pairs.filter { it.first in here && it.second in here }.map { (from, to) -> buildJsonObject { put("from", c.outsideName(key, from)); put("to", c.outsideName(key, to)) } }))
            put("hidden", b.things.size - open.size); put("more", open.size - sent.size)
        }
    }
}

private val DOC_KINDS = listOf(
    "Sheet" to setOf("xls", "xlsx", "csv", "tsv", "numbers", "ods"), "PDF" to setOf("pdf"), "Slides" to setOf("ppt", "pptx", "key", "odp"),
    "Picture" to setOf("png", "jpg", "jpeg", "gif", "webp", "heic", "svg", "tif", "tiff"), "Document" to setOf("doc", "docx", "pages", "odt", "rtf", "txt", "md"),
)

/** A document's name, its kind and how many parts were read. What it says stays in the app. */
private fun docsOf(c: JsonObject, scrub: CompanyScrubber): List<JsonObject> = c.docs().filter { it.id.isNotEmpty() }.map { doc ->
    val ending = doc.name.substringAfterLast('.', "").lowercase(Locale.ROOT)
    buildJsonObject {
        put("id", doc.id); put("name", scrub.strictly(doc.name, 80, "A document"))
        put("kind", DOC_KINDS.firstOrNull { ending in it.second }?.first ?: "File"); put("parts", doc.raw.items("b").size)
    }
}

private val PACK = Regex("avatar-packs/([A-Za-z0-9][A-Za-z0-9_-]*/[A-Za-z0-9][A-Za-z0-9_-]*)")
/** A picture's path in the avatar packs. One with its own picture has none, so it wears the plain one. */
internal fun artOf(picture: String?): String = picture?.let { PACK.find(it) }?.groupValues?.get(1)?.removeSuffix("-sheet") ?: "originals/pip"

/** A place in the 3D office (`company-go`). */
internal data class OfficePlace(val kind: String, val id: String? = null) {
    fun json(): JsonObject = buildJsonObject { put("kind", kind); if (id != null) put("id", id) }

    /** The place as 3D may hear it. A thing it was not sent, because this person may not read it, is not named: they arrive at the archive. */
    fun within(sent: JsonObject?): OfficePlace =
        if (kind != "thing" || sent?.items("brains").orEmpty().any { b -> id in (b as? JsonObject)?.items("things").orEmpty().ids() }) this else OfficePlace("archive")

    companion object {
        val LOBBY = OfficePlace("lobby")

        /** Where a page of the company is in 3D, which knows a thing by its name outside its brain. */
        fun of(page: CompanyPlace?, company: JsonObject): OfficePlace {
            val item = page?.item
            return when (val name = page?.page) {
                // 3D's name for "Right now" in People and teams.
                "people" -> OfficePlace(if (item == RIGHT_NOW) "map" else "people")
                "today", "rooms", "computers", "renewals", "business", "setup" -> OfficePlace(name.orEmpty())
                "team" -> OfficePlace("team", item)
                "thing" -> OfficePlace("thing", company.findThing(item.orEmpty())?.let { (brain, thing) -> company.outsideName(brain.key, thing.id) } ?: item)
                "bot" -> OfficePlace("bot", item.orEmpty().substringAfter('/'))
                "seat" -> OfficePlace("people", item)
                "brain", "ontology" -> OfficePlace("archive")
                "documents" -> OfficePlace("docs")
                "document" -> OfficePlace("doc", item)
                "kind" -> OfficePlace("business")
                else -> LOBBY
            }
        }
    }
}

/** Why words did not go into a room, or that they did (`said`). */
internal data class OfficeSaid(val n: Long, val ok: Boolean = false, val reason: GroupNotSaid.Reason? = null) {
    fun json(): JsonObject = buildJsonObject { put("type", "said"); put("n", n); put("ok", ok); if (reason != null) put("reason", reason.id) }
}

/**
 * Keeps one 3D page's words from going out twice. Only what was sent is remembered: a refused one never went out, so its
 * number may try again. A new page, or a page that says it is ready again, counts from 1 and gets a new one.
 */
internal class OfficeSayBook {
    sealed interface Turn {
        data object Send : Turn
        /** On its way; its answer is still to come. */
        data object Wait : Turn
        data class Answer(val said: OfficeSaid) : Turn
    }
    private val answers = HashMap<Long, OfficeSaid>()
    private var open: Long? = null

    fun take(n: Long): Turn {
        if (open == n) return Turn.Wait
        answers[n]?.let { return Turn.Answer(it) }
        if (open != null) return Turn.Answer(OfficeSaid(n, reason = GroupNotSaid.Reason.Busy))
        open = n
        return Turn.Send
    }

    fun done(said: OfficeSaid) {
        if (said.ok) answers[said.n] = said
        if (open == said.n) open = null
    }
}

/** What 3D says. Everything it may ask opens something here, except for words in a room, looking at a bot's screen and choices for Set up. */
internal sealed interface OfficeWord {
    data class OpenBot(val id: String) : OfficeWord
    data class OpenRoom(val id: String) : OfficeWord
    data class OpenPage(val page: CompanyPlace) : OfficeWord
    /** Its answer to the `company-go` with that number. */
    data class Arrived(val n: Int, val ok: Boolean) : OfficeWord
    /** The bot whose screen it shows, or null for none. */
    data class Watch(val bot: String?) : OfficeWord
    /** Words for a room. [wrong]: they can't go, and why. */
    data class Say(val n: Long, val room: String, val text: String, val wrong: GroupNotSaid.Reason?) : OfficeWord
    /** Choices for Set up's draft, from the lists it was sent. */
    data class Choose(val key: SetupKey, val value: List<String>) : OfficeWord
    /** Shows the app's own Create question. It never creates. */
    data object AskToCreate : OfficeWord
    /** Makes one part again that could not be made. */
    data class MakeAgain(val id: String) : OfficeWord

    companion object {
        /** As the web counts. */
        const val LONGEST = 4000
        private const val BIGGEST_NUMBER = 9_007_199_254_740_991.0

        private val PAGES = mapOf(
            "today" to "today", "computers" to "computers", "people" to "people", "renewals" to "renewals", "rooms" to "rooms",
            "brain" to "brain", "ontology" to "ontology", "documents" to "documents", "business" to "business", "setup" to "setup",
        ).mapValues { CompanyPlace(it.value) } + mapOf("teams" to CompanyPlace("people", "teams"), "map" to CompanyPlace("people", RIGHT_NOW))

        /**
         * Reads a message from 3D. An id that was not in the last send, a page this app doesn't know, a request whose cap this 3D
         * doesn't have, or any other request (such as `answer`) is null. Only `say` always gets an answer. [setup] is the last
         * `company-setup` this page was sent.
         */
        fun read(d: JsonObject, sent: JsonObject?, caps: Set<String>, setup: JsonObject? = null): OfficeWord? {
            val open = setup?.takeIf { "setup" in caps && it.num("step") != null }
            when (d["type"].textOrNull()) {
                "setup-set" -> {
                    val key = SetupKey.of(d["key"].textOrNull()) ?: return null
                    val known = open?.section("options")?.items(key.id)?.ids() ?: return null
                    val value = d["value"]
                    val picked = if (key.list) (value as? JsonArray ?: return null).map { it.textOrNull() } else listOf(value.textOrNull())
                    val ids = picked.map { id -> if (id != null && id in known) id else return null }
                    return Choose(key, ids.distinct())
                }
                "setup-ask-create" -> return if (open != null) AskToCreate else null
                "setup-retry" -> {
                    val id = d["id"].textOrNull() ?: return null
                    val failed = open?.items("build").orEmpty().any { p -> (p as? JsonObject).let { it.str("id") == id && it.str("state") == "failed" } }
                    return if (failed) MakeAgain(id) else null
                }
                "company-at" -> return Arrived(d.num("n")?.toInt() ?: return null, d.bool("ok") ?: return null)
                "watch-screen" -> {
                    if ("screen" !in caps) return null
                    if (d["botId"] is JsonNull) return Watch(null)
                    return d["botId"].textOrNull()?.takeIf { it in sent?.items("bots").orEmpty().ids() }?.let(::Watch)
                }
                "say" -> {
                    val n = (d["n"] as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull
                    if ("chats" !in caps || n == null || n < 0 || n != Math.floor(n) || n > BIGGEST_NUMBER) return null
                    val room = d["roomId"].textOrNull()
                    val text = d["text"].textOrNull().orEmpty().trim()
                    val wrong = when {
                        room == null || room !in (sent?.items("rooms").orEmpty() + sent?.items("channels").orEmpty()).ids() -> GroupNotSaid.Reason.Room
                        text.isEmpty() -> GroupNotSaid.Reason.Empty
                        text.length > LONGEST -> GroupNotSaid.Reason.TooLong
                        else -> null
                    }
                    return Say(n.toLong(), room.orEmpty(), text, wrong)
                }
                "company-action" -> Unit
                else -> return null
            }
            if (sent == null) return null
            fun known(key: String, list: List<JsonElement>): String? = d[key].textOrNull()?.takeIf { it in list.ids() }
            fun page(name: String, item: String? = null) = OpenPage(CompanyPlace(name, item))
            return when (d["action"].textOrNull()) {
                "open-bot" -> known("botId", sent.items("bots"))?.let(::OpenBot)
                "open-need" -> known("needId", sent.items("needs"))?.let { page("today") }
                "open-room" -> known("roomId", sent.items("rooms") + sent.items("channels"))?.let(::OpenRoom)
                // Bots without a team have no team page.
                "open-team" -> known("teamId", sent.items("teams"))?.let { if (it == OTHER_BOTS) page("computers") else page("team", it) }
                "open-thing" -> known("thingId", sent.items("brains").flatMap { (it as? JsonObject)?.items("things").orEmpty() })?.let { page("thing", it) }
                "open-doc" -> known("docId", sent.items("docs"))?.let { page("document", it) }
                "open-renewal" -> known("renewalId", sent.items("renewals"))?.let { page("renewals") }
                "open-seat" -> known("seatId", sent.items("people"))?.let { page("seat", it) }
                "open-page" -> PAGES[d["page"].textOrNull()]?.let(::OpenPage)
                else -> null
            }
        }
    }
}
