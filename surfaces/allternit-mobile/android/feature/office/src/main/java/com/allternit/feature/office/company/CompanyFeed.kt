package com.allternit.feature.office.company

import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * The company as the 3D office may see it: names, states and short labels, never what a document, a fact or a renewal says
 * (web feed.ts, iOS CompanyFeed; contract: COMPANY-FEED.md version 2, the `company` and `places` groups).
 */

internal enum class FeedStatus(val id: String) { None("none"), Loading("loading"), Ready("ready") }

/** [state]: working, waiting or idle. [steps]: minutes since its first one today, and a plain label. */
internal data class FeedBot(val id: String, val name: String, val art: String, val state: String, val task: String, val steps: List<Pair<Int, String>> = emptyList())
/** [col]: its place in [FEED_COLS]. */
internal data class FeedCard(val id: String, val bot: String, val col: Int, val title: String, val status: String, val percent: Int, val need: String?)
/** [quiet]: asked in an incognito thread, so its words stay in the app. */
internal data class FeedNeed(val id: String, val bot: String?, val title: String, val mail: Boolean = false, val quiet: Boolean = false)
/** [messages]: who, what and when. */
internal data class FeedRoom(val id: String, val name: String, val who: List<String>, val messages: List<Triple<String, String, String>>)

/** [needs]: only the questions that wait for the owner now. */
internal class FeedSource(
    val status: FeedStatus, val company: JsonObject, val catalog: CompanyCatalog, val bots: List<FeedBot> = emptyList(),
    val cards: List<FeedCard> = emptyList(), val needs: List<FeedNeed> = emptyList(), val rooms: List<FeedRoom> = emptyList(),
)

internal val FEED_COLS = listOf("To do", "Working", "Needs you", "Done")
/** The team of bots that were made for no team. */
internal const val OTHER_BOTS = "yours"

private fun texts(list: List<String>) = JsonArray(list.map { JsonPrimitive(it) })

/** The message without `type` and `version`. */
internal fun companyFeed(src: FeedSource, scrub: CompanyScrubber): JsonObject {
    val c = src.company
    // Without a company there are no floors; the bots still go, for the lobby.
    val joined = if (src.status == FeedStatus.Ready) c.joined() else emptySet()
    val known = src.catalog.teams.filter { it.id in joined }
    val teamOf = src.bots.associate { b -> b.id to (known.firstOrNull { c.crew(it.id).containsValue(b.id) }?.id ?: OTHER_BOTS) }
    val byId = src.bots.associateBy { it.id }

    val teams = known.map { t ->
        val lead = byId[c.crew(t.id)["lead"]]
        val rules = c.rules(t)
        buildJsonObject {
            put("id", t.id); put("name", scrub(c.nameOf("team:${t.id}", t.name), 40, t.name)); put("line", t.line); put("goal", t.goal)
            put("lead", scrub(lead?.name ?: c.nameOf("bot:${t.lead}", t.lead), 40, t.lead)); put("cols", texts(FEED_COLS)); put("rules", texts(rules.take(8).map { scrub(it, 90) }))
            if (lead != null) put("leadId", lead.id)
            put("leadArt", lead?.art ?: t.art)
            put("jobs", texts(t.jobs.take(12).map { it.take(60) }))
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
        // As on the Map: a bot with an open question needs you, whatever else it is doing.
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
        buildJsonObject {
            put("id", card.id); put("team", team); put("col", card.col); put("title", scrub(card.title, 80, "A job")); put("bot", card.bot)
            put("note", scrub(card.status, 80)); put("p", card.percent.coerceIn(0, 100))
            if (card.need != null && card.need in asked) { carried += card.need; put("need", card.need) }
        }
    }.toMutableList()
    // A question no job carries still belongs on its team's board.
    for (n in src.needs) {
        val bot = n.bot ?: continue
        val team = teamOf[bot]?.takeIf { it in floors } ?: continue
        if (n.id in carried) continue
        cards += buildJsonObject { put("id", "need:${n.id}"); put("team", team); put("col", 2); put("title", title(n)); put("bot", bot); put("note", "Waiting for you"); put("p", 0); put("need", n.id) }
    }

    return buildJsonObject {
        put("status", src.status.id); put("teams", JsonArray(teams)); put("bots", JsonArray(bots)); put("cards", JsonArray(cards))
        put("rooms", JsonArray(src.rooms.map { r ->
            buildJsonObject {
                put("id", r.id); put("name", scrub(r.name, 60, "Room")); put("kind", "chat"); put("who", texts(r.who)); put("limit", many(r.who.size, "bot"))
                put("msgs", JsonArray(r.messages.takeLast(12).map { (from, text, at) -> texts(listOf(from, scrub(text, 160), at)) }))
                put("end", texts(listOf("quiet", r.messages.lastOrNull()?.let { scrub(it.second, 120) } ?: "Nothing said yet", "")))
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
            buildJsonObject { put("team", id); put("count", maxOf(src.catalog.team(id)?.let { it.bots.size + 1 } ?: 0, src.bots.count { teamOf[it.id] == id })) }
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
        // Only a name from the catalog: a business in the person's own words stays here.
        val kind = c.str("kind")
        if (kind != null && src.catalog.businesses.any { it.name == kind }) put("business", buildJsonObject { put("kind", kind) })
    }
}

private val PACK = Regex("avatar-packs/([A-Za-z0-9][A-Za-z0-9_-]*/[A-Za-z0-9][A-Za-z0-9_-]*)")
/** A picture's path in the avatar packs. One with its own picture has none, so it wears the plain one. */
internal fun artOf(picture: String?): String = picture?.let { PACK.find(it) }?.groupValues?.get(1)?.removeSuffix("-sheet") ?: "originals/pip"

/** A place in the 3D office (`company-go`). */
internal data class OfficePlace(val kind: String, val id: String? = null) {
    fun json(): JsonObject = buildJsonObject { put("kind", kind); if (id != null) put("id", id) }

    companion object {
        val LOBBY = OfficePlace("lobby")

        /** Where a page of the company is in 3D. */
        fun of(page: CompanyPlace?): OfficePlace {
            val item = page?.item
            return when (val name = page?.page) {
                "today", "map", "rooms", "computers", "people", "renewals", "business", "setup" -> OfficePlace(name.orEmpty())
                "team", "thing" -> OfficePlace(name.orEmpty(), item)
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

/** What 3D says. Everything it may ask only opens something here. */
internal sealed interface OfficeWord {
    data class OpenBot(val id: String) : OfficeWord
    data class OpenRoom(val id: String) : OfficeWord
    data class OpenPage(val page: CompanyPlace) : OfficeWord
    /** Its answer to the `company-go` with that number. */
    data class Arrived(val n: Int, val ok: Boolean) : OfficeWord

    companion object {
        private val PAGES = mapOf(
            "today" to "today", "map" to "map", "computers" to "computers", "people" to "people", "renewals" to "renewals", "rooms" to "rooms",
            "brain" to "brain", "ontology" to "ontology", "documents" to "documents", "business" to "business", "setup" to "setup",
        ).mapValues { CompanyPlace(it.value) } + ("teams" to CompanyPlace("people", "teams"))

        /**
         * Reads a message from 3D. An id that was not in the last send, a page this app doesn't know, or any other request
         * (such as `answer`) is null.
         */
        fun read(d: JsonObject, sent: JsonObject?): OfficeWord? {
            when (d["type"].textOrNull()) {
                "company-at" -> return Arrived(d.num("n")?.toInt() ?: return null, d.bool("ok") ?: return null)
                "company-action" -> Unit
                else -> return null
            }
            if (sent == null) return null
            fun known(key: String, list: List<JsonElement>): String? = d[key].textOrNull()?.takeIf { id -> list.any { (it as? JsonObject)?.get("id").textOrNull() == id } }
            fun page(name: String, item: String? = null) = OpenPage(CompanyPlace(name, item))
            return when (d["action"].textOrNull()) {
                "open-bot" -> known("botId", sent.items("bots"))?.let(::OpenBot)
                "open-need" -> known("needId", sent.items("needs"))?.let { page("today") }
                "open-room" -> known("roomId", sent.items("rooms"))?.let(::OpenRoom)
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
