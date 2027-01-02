package com.allternit.feature.office.company

import android.content.Context
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import java.util.Locale
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/*
 * The businesses, teams and titles a company starts from: `office-company-catalog.json`, a copy of the web's
 * src/views/office/company/catalog.json, and the seat rules of its seats.ts. What each kind of bot does and owns is in
 * `office-company-roles.json`, a copy of its roles.json.
 */

/** One team. [own]: it is one of the owner's own ([OwnTeam]), and then [lead] is empty when nobody leads. */
internal data class CatalogTeam(
    val id: String, val name: String, val line: String, val goal: String, val lead: String, val group: String, val rules: List<String>,
    val jobs: List<String>, val alone: List<String>, val asks: List<String>, val art: String, val bots: List<Pair<String, String>>, val own: OwnTeam? = null,
)

internal data class Business(val id: String, val name: String, val kind: String, val industry: Int, val group: String, val words: String, val own: List<Triple<String, String, List<String>>>)
internal data class SeatTitle(val name: String, val long: String, val level: String, val does: String)
internal data class FlowStep(val team: String, val does: String, val asks: Boolean)
internal data class CompanyFlow(val id: String, val name: String, val line: String, val steps: List<FlowStep>)
internal data class Knowledge(val name: String, val team: String)

internal val SEAT_LEVELS = listOf("board" to "Board", "owner" to "Owners", "exec" to "Executives", "mgr" to "Managers", "staff" to "Employees", "out" to "Outside help")
internal val BUSINESS_GROUPS = listOf("biz" to "Businesses", "make" to "Projects and crews", "life" to "Personal")

/** What a bot in a seat may decide. The person's computer holds the bot to it ([SeatCap]). */
internal val YES_RULES = listOf(
    Triple("same", "On its own", "This seat adds no limit. The bot follows its own settings."),
    Triple("limit", "Up to a limit", "It can spend up to the amount you set. Everything else asks you first."),
    Triple("person", "Ask first", "It prepares the answer and asks you first."),
)

/** Who a question reaches first; the amount marks the money questions. */
internal val SEAT_QUESTIONS: List<Pair<String, List<Pair<String, Int?>>>> = listOf(
    "Release software" to listOf("cto" to null),
    "Publish posts and pages" to listOf("cmo" to null),
    "Answer customers by email" to listOf("sup" to null),
    "Special deals and discounts" to listOf("sal" to null),
    "Refunds" to listOf("sup" to 200, "cfo" to 5000, "ceo" to null),
    "Spend money" to listOf("fin" to 500, "cfo" to 10000, "ceo" to null),
    "Sign contracts" to listOf("clo" to null),
    "Change your prices" to listOf("ceo" to null),
    "Add people and bots" to listOf("ceo" to null),
    "Change facts in the company brain" to listOf("ceo" to null),
)
private val SEAT_TITLE = mapOf("ceo" to "CEO", "cto" to "CTO", "cmo" to "CMO", "cfo" to "CFO", "sup" to "Support manager", "sal" to "Sales manager", "fin" to "Finance manager", "clo" to "General counsel")

private val LOOKS = listOf("host", "rimraf", "goldie", "modem", "moon", "gem", "drop", "acolyte", "yessir", "spicy", "ini")
private val RUNS = mapOf(
    "engineering" to listOf("Engineering manager", "VP of Engineering", "CTO"), "support" to listOf("Support manager", "CCO"), "marketing" to listOf("Marketing manager", "VP of Marketing", "CMO"),
    "sales" to listOf("Sales manager", "VP of Sales", "CRO"), "finance" to listOf("Finance manager", "Controller", "VP of Finance", "CFO"), "operations" to listOf("Operations manager", "VP of Operations", "COO"),
    "product" to listOf("Product manager", "CPO", "CTO"), "design" to listOf("Creative director", "CPO", "CMO"), "data" to listOf("CDO", "CIO", "CTO"), "it" to listOf("IT manager", "CIO", "CTO"),
    "security" to listOf("CISO", "CIO", "CTO"), "success" to listOf("Account director", "CCO", "COO"), "projects" to listOf("Project manager", "COO"), "stock" to listOf("Warehouse manager", "COO"),
    "delivery" to listOf("Account director", "COO"), "field" to listOf("Operations manager", "COO"), "legal" to listOf("Legal manager", "CLO", "General counsel"), "buying" to listOf("CFO", "COO"),
    "compliance" to listOf("Chief compliance officer", "CLO"), "people" to listOf("HR manager", "VP of People", "CHRO"), "hiring" to listOf("HR manager", "VP of People", "CHRO"), "training" to listOf("HR manager", "CHRO"),
    "leadership" to listOf("Chief of staff"), "newsroom" to listOf("Editor in chief"),
)
internal val POPULAR_BUSINESSES = listOf("software-company", "restaurant", "online-store", "cleaning", "marketing-agency", "dentist", "builder", "law-office", "accounting-firm", "hair-salon", "property-manager", "consulting")

/** A bot's steady look, the same pick as the web's `botHolder`. */
internal fun lookOf(name: String): String = LOOKS[name.codePoints().sum() % LOOKS.size]

/** One set of characters the picture picker offers: each one's file name and its name. */
internal data class LookPack(val id: String, val name: String, val looks: List<Pair<String, String>>)

internal class CompanyCatalog(raw: JsonObject, private val roles: JsonObject = EMPTY_OBJECT, pictures: JsonArray = JsonArray(emptyList())) {
    private fun strings(o: JsonObject, key: String) = o.items(key).mapNotNull { it.textOrNull() }
    private fun rows(o: JsonObject, key: String) = o.items(key).mapNotNull { it as? JsonObject }

    val titles: List<SeatTitle> = rows(raw, "titles").map { SeatTitle(it.str("n").orEmpty(), it.str("l").orEmpty(), it.str("lv") ?: "staff", it.str("d").orEmpty()) }
    /** Name and group. */
    val industries: List<Pair<String, String>> = rows(raw, "ind").map { it.str("n").orEmpty() to it.str("g").orEmpty() }
    val businesses: List<Business> = rows(raw, "biz").map { b ->
        Business(b.str("id").orEmpty(), b.str("n").orEmpty(), b.str("k").orEmpty(), b.num("gi")?.toInt() ?: 0, b.str("g").orEmpty(), b.str("w").orEmpty(), b.items("o").mapNotNull { e ->
            val a = e as? JsonArray ?: return@mapNotNull null
            Triple(a.getOrNull(0).textOrNull() ?: return@mapNotNull null, a.getOrNull(1).textOrNull().orEmpty(), (a.getOrNull(2) as? JsonArray).orEmpty().mapNotNull { it.textOrNull() })
        })
    }
    val teams: List<CatalogTeam> = rows(raw, "teams").map { t ->
        CatalogTeam(
            t.str("id").orEmpty(), t.str("name").orEmpty(), t.str("line").orEmpty(), t.str("goal").orEmpty(), t.str("ln").orEmpty(), t.str("grp").orEmpty(), strings(t, "rules"),
            t.items("jobs").mapNotNull { (it as? JsonArray)?.getOrNull(0).textOrNull() }, strings(t, "alone"), strings(t, "you"), t.str("art").orEmpty(),
            t.items("bots").mapNotNull { b -> (b as? JsonArray)?.let { (it.getOrNull(0).textOrNull() ?: return@mapNotNull null) to it.getOrNull(1).textOrNull().orEmpty() } },
        )
    }
    val groups: List<Pair<String, String>> = raw.items("grp").mapNotNull { g -> (g as? JsonArray)?.let { it.getOrNull(0).textOrNull().orEmpty() to it.getOrNull(1).textOrNull().orEmpty() } }
    val flows: List<CompanyFlow> = raw.items("flows").mapNotNull { f ->
        val a = f as? JsonArray ?: return@mapNotNull null
        CompanyFlow(a.getOrNull(0).textOrNull().orEmpty(), a.getOrNull(1).textOrNull().orEmpty(), a.getOrNull(2).textOrNull().orEmpty(), (a.getOrNull(3) as? JsonArray).orEmpty().mapNotNull { s ->
            val b = s as? JsonArray ?: return@mapNotNull null
            FlowStep(b.getOrNull(0).textOrNull().orEmpty(), b.getOrNull(1).textOrNull().orEmpty(), (b.getOrNull(2) as? JsonPrimitive)?.contentOrNull == "1")
        })
    }
    val looks: List<LookPack> = pictures.mapNotNull { p ->
        val pack = p as? JsonObject ?: return@mapNotNull null
        LookPack(pack.str("id").orEmpty(), pack.str("name").orEmpty(), pack.items("looks").mapNotNull { e -> (e as? JsonArray)?.let { it.getOrNull(0).textOrNull().orEmpty() to it.getOrNull(1).textOrNull().orEmpty() } })
    }
    private val drawn: Set<String> = (looks.flatMap { p -> p.looks.map { "${p.id}/${it.first}" } } + teams.flatMap { t -> t.bots.map { it.second } + t.art }).map { it.substringBefore('#') }.toSet()
    /** The picture that is saved with a bot. One this app has no file for becomes the plain one. */
    fun artOf(art: String): String = if (looks.isEmpty() || art.substringBefore('#') in drawn) art else PLAIN_ART

    private val words = raw.section("words")
    private val know = raw.section("know")
    private val teamsByKind: Map<String, List<String>> = rows(raw, "kinds").associate { it.str("id").orEmpty() to strings(it, "teams") }

    /** A built-in team. One of the owner's own is in the record: [allTeams]. */
    fun team(id: String?): CatalogTeam? = teams.firstOrNull { it.id == id }

    /** What this built-in bot does: as it is in this team, else in any. */
    fun roleOf(team: String, bot: String): BotRole? = ((roles[placeKey(team, bot)] ?: roles[bot]) as? JsonObject)?.let { BotRole(it["does"].textOrNull().orEmpty(), strings(it, "owns"), it.flag("splits")) }
    fun business(id: String?): Business? = businesses.firstOrNull { it.id == id }
    fun teamsOf(b: Business): List<CatalogTeam> = teamsByKind[b.kind].orEmpty().mapNotNull { team(it) }
    fun knowledgeOf(b: Business): List<Knowledge> = rows(know, b.kind).map { Knowledge(it.str("n").orEmpty(), it.str("m").orEmpty()) }

    /** The types and relationships a business starts with, in its own words. */
    fun ontologyOf(b: Business): Pair<List<OntoType>, List<TypeLink>> {
        val w = words.section(b.kind)
        fun name(t: String) = b.own.firstOrNull { it.first == t }?.second ?: t
        val types = rows(w, "ks").map { k -> val n = k.str("n").orEmpty(); OntoType(name(n), b.own.firstOrNull { it.first == n }?.third ?: strings(k, "e"), strings(k, "p")) }
        val links = w.items("ls").mapNotNull { e -> (e as? JsonArray)?.let { TypeLink(name(it.getOrNull(0).textOrNull().orEmpty()), it.getOrNull(1).textOrNull().orEmpty(), name(it.getOrNull(2).textOrNull().orEmpty())) } }
        return types to links
    }

    /** The plain word for each of those types, in the same order. */
    fun typeWords(b: Business): List<String> = rows(words.section(b.kind), "ks").map { it.str("n").orEmpty() }

    /** "I run a bakery": the businesses whose name or words match what was said. */
    fun searchBusinesses(text: String): List<Business> {
        val said = text.lowercase(Locale.ROOT).split(Regex("[^a-zé]+")).filter { it.length > 2 && it !in setOf("run", "own", "have", "the", "and", "for", "our", "shop") }
        return businesses.filter { b -> said.any { it in "${b.name} ${b.words}".lowercase(Locale.ROOT) } }
    }

    // Seats (web seats.ts)

    private fun plain(s: String) = s.lowercase(Locale.ROOT).replace(Regex("[^a-z ]"), "").replace(Regex("\\s+"), " ").trim()

    /** The catalog title someone typed, by its short or long name. */
    fun findTitle(text: String): SeatTitle? = plain(text).takeIf { it.isNotEmpty() }?.let { q -> titles.firstOrNull { plain(it.name) == q || (it.long.isNotEmpty() && plain(it.long) == q) } }

    /** The level a title belongs to. A title of their own is read by its words. */
    fun levelOf(title: String): String = findTitle(title)?.level ?: when {
        Regex("\\b(board|trustee)\\b", RegexOption.IGNORE_CASE).containsMatchIn(title) -> "board"
        Regex("^(founder|owner)\\b", RegexOption.IGNORE_CASE).containsMatchIn(title) -> "owner"
        Regex("^(chief|vp|vice president|head of)\\b", RegexOption.IGNORE_CASE).containsMatchIn(title) -> "exec"
        Regex("\\b(manager|director|lead|supervisor)\\b", RegexOption.IGNORE_CASE).containsMatchIn(title) -> "mgr"
        else -> "staff"
    }

    /** One line adds someone: "Priya Shah, CTO". The name, then the title (empty until there is one). */
    fun readLine(line: String): Pair<String, String>? {
        val parts = line.split(Regex(",| - | – | as (?:our |the |a |an )?", RegexOption.IGNORE_CASE)).map { it.trim() }.filter { it.isNotEmpty() }
        val name = parts.firstOrNull() ?: return null
        val said = parts.drop(1).joinToString(", ")
        return name to (findTitle(said)?.name ?: said.replaceFirstChar { it.uppercase() })
    }

    /** Who a new title reports to: you, or the board for an owner. */
    fun bossFor(seats: List<Seat>, title: String): String? {
        val order = SEAT_LEVELS.map { it.first }
        val at = order.indexOf(levelOf(title))
        val you = yourSeat(seats) ?: return null
        if (at <= 0) return null
        return if (at > order.indexOf("owner")) you.id else seats.firstOrNull { levelOf(it.title) == "board" }?.id
    }

    /** The seat that oversees a team until you choose one: the team's own lead, else the closest filled title, else you. */
    fun overseerOf(company: JsonObject, team: CatalogTeam): String? {
        val seats = company.seats()
        company.section("over").str(team.id)?.let { id -> if (seats.any { it.id == id }) return id }
        val lead = nameOfLead(team, company::nameOf)
        if (lead.isNotEmpty()) seats.firstOrNull { it.holder?.isBot == true && it.holder?.name == lead }?.let { return it.id }
        for (t in RUNS[team.id].orEmpty()) seats.firstOrNull { it.holder != null && it.title == t }?.let { return it.id }
        return yourSeat(seats)?.id
    }

    companion object {
        @Volatile private var cached: CompanyCatalog? = null

        /** Blocking file work the first time: call off the main thread. */
        fun load(context: Context): CompanyCatalog = cached ?: synchronized(this) {
            fun read(name: String) = Json.parseToJsonElement(context.assets.open("office-company-$name.json").bufferedReader().use { it.readText() })
            cached ?: CompanyCatalog(read("catalog") as JsonObject, read("roles") as JsonObject, read("looks") as JsonArray).also { cached = it }
        }
    }
}

internal fun yourSeat(seats: List<Seat>): Seat? = seats.firstOrNull { it.holder?.you == true } ?: seats.firstOrNull()

/** Everyone under a seat, so nobody can report to their own team. */
internal fun seatsUnder(seats: List<Seat>, id: String): Set<String> {
    val out = mutableSetOf<String>()
    fun walk(x: String) { seats.forEach { if (it.boss == x && out.add(it.id)) walk(it.id) } }
    walk(id)
    return out
}

internal fun seatAt(seats: List<Seat>, id: String): Seat? = seats.firstOrNull { it.id == id } ?: seats.firstOrNull { it.holder != null && it.title == SEAT_TITLE[id] }

/** Climbs from a seat to whoever can really answer, and the amount they can answer up to. */
internal fun decider(seats: List<Seat>, from: String, limit: Int?): Pair<Seat?, Int?> {
    var s = seatAt(seats, from)
    var steps = 0
    while (s != null && steps < 9) {
        val here: Seat = s
        val holder = here.holder
        if ((holder != null && !holder.isBot) || here.boss == null) return here to limit
        if (holder != null && here.rule == "same") return here to limit
        if (holder != null && here.rule == "limit" && limit != null && (here.limit ?: 0.0) >= 1.0) return here to minOf(limit, here.limit?.toInt() ?: 0)
        s = seats.firstOrNull { it.id == here.boss }
        steps++
    }
    return (s ?: yourSeat(seats)) to limit
}

internal fun who(h: Holder?): String = when { h == null -> "Empty seat"; h.you -> "You"; else -> h.name }

internal fun money(n: Double): String = if (n == Math.floor(n)) String.format(Locale.US, "$%,.0f", n) else String.format(Locale.US, "$%,.2f", n)
internal fun many(n: Int, one: String, more: String = "${one}s"): String = "$n ${if (n == 1) one else more}"
