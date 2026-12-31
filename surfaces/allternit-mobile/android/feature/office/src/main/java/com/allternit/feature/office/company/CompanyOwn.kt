package com.allternit.feature.office.company

import java.security.SecureRandom
import java.util.Locale
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/*
 * Teams and bots of the owner's own, next to the built-in ones, and what any bot Office makes is told and saved with (web own.ts
 * and the plan part of setup-link.ts). The contract every app follows is OWN-TEAMS.md; its shared cases are
 * own-teams.cases.json. A field this app does not know stays as another app wrote it.
 */

internal object Most {
    const val TEAMS = 12
    const val BOTS = 12
    const val ALL_BOTS = 48
    const val NAME = 40
    const val LINE = 90
    const val GOAL = 90
    const val JOB = 240
    const val FIRST = 160
    const val ASK = 5
    const val ASK_TEXT = 80
    const val OWNS = 6
    const val OWNS_TEXT = 60
}

internal const val PLAIN_ART = "originals/pip"
/** A bot whose id starts with this is only on one device. Other bots can't send it work, so it can't take a place. */
internal const val DEVICE_BOT = "local-agent-"

private val ART = Regex("^[a-z0-9][a-z0-9_-]{0,60}/[a-z0-9][a-z0-9_-]{0,60}(#\\w{1,20})?$", RegexOption.IGNORE_CASE)
private val OWN_ID = Regex("^own-[a-z0-9]{6}$")
private val BOT_ID = Regex("^b-[a-z0-9]{6}$")
private val SPACES = webRegex("""\s+""", anyCase = false)

internal data class OwnBot(val raw: JsonObject) {
    /** `b-` and 6 letters or digits. Never used again, so a second try finds the same bot. */
    val id: String get() = raw["id"].textOrNull().orEmpty()
    val name: String get() = raw["n"].textOrNull().orEmpty()
    /** `pack/character` from the app's avatar packs. */
    val art: String get() = raw["art"].textOrNull() ?: PLAIN_ART
    val job: String get() = raw["job"].textOrNull().orEmpty()
    /** Offered in its chat. It never starts by itself. */
    val first: String? get() = raw["first"].textOrNull()?.takeIf { it.isNotEmpty() }
    val ask: List<String> get() = raw.items("ask").mapNotNull { it.textOrNull() }
    /** The kinds of work other bots hand to it. */
    val owns: List<String> get() = raw.items("owns").mapNotNull { it.textOrNull() }
    /** It splits work, hands it out and checks what comes back. A lead always does. */
    val splits: Boolean get() = raw.flag("splits")
    /** A bot already in the account that takes this place. Nothing is made and nothing about it is changed. */
    val use: String? get() = raw["use"].textOrNull()?.takeIf { it.isNotEmpty() }
}

internal data class OwnTeam(val raw: JsonObject) {
    /** `own-` and 6 letters or digits. */
    val id: String get() = raw["id"].textOrNull().orEmpty()
    val name: String get() = raw["name"].textOrNull().orEmpty()
    val line: String get() = raw["line"].textOrNull().orEmpty()
    val goal: String get() = raw["goal"].textOrNull().orEmpty()
    /** One of its bots. Without it nobody leads. */
    val lead: String? get() = raw["lead"].textOrNull()?.takeIf { it.isNotEmpty() }
    val bots: List<OwnBot> get() = raw.items("bots").mapNotNull { (it as? JsonObject)?.let(::OwnBot) }

    fun withBots(bots: List<OwnBot>): OwnTeam = OwnTeam(raw.with("bots", bots.map { it.raw }.toJson()))
    /** The same team with one of its bots under another name. */
    fun renamed(bot: String, to: String): OwnTeam = withBots(bots.map { if (it.id == bot) OwnBot(it.raw.with("n", to)) else it })
}

/** [kind]: `own` for a team, `b` for a bot. */
internal fun newOwnId(kind: String): String {
    val random = SecureRandom()
    return "$kind-" + (1..6).joinToString("") { random.nextInt(36).toString(36) }
}

/** One line of plain text. A line of its own could end the instructions block early. */
private fun lineOf(v: JsonElement?, max: Int): String = v.textOrNull().orEmpty().replace(SPACES, " ").trim(' ').take(max).trim(' ')
private fun linesOf(v: JsonElement?, most: Int, max: Int): List<String> = (v as? JsonArray).orEmpty().map { lineOf(it, max) }.filter { it.isNotEmpty() }.distinct().take(most)
private fun lower(s: String) = s.trim().lowercase(Locale.ROOT)
private fun same(a: String, b: String) = lower(a) == lower(b)

private fun JsonObject.keepText(key: String, text: String): JsonObject = with(key, if (text.isEmpty()) null else JsonPrimitive(text))
private fun JsonObject.keepList(key: String, list: List<String>): JsonObject = with(key, if (list.isEmpty()) null else texts(list))
private fun JsonObject.drop(key: String): JsonObject = with(key, null as JsonElement?)

/** The team as it is saved: trimmed, within the limits and without empty fields. Fields a newer app added stay. */
internal fun tidyOwn(t: OwnTeam): OwnTeam {
    val bots = t.bots.take(Most.BOTS).map { bot ->
        val b = bot.raw
        val neat = b.with("n", lineOf(b["n"], Most.NAME)).with("art", bot.art.takeIf { ART.matches(it) } ?: PLAIN_ART).with("job", lineOf(b["job"], Most.JOB))
            .keepText("first", lineOf(b["first"], Most.FIRST))
            .keepList("ask", linesOf(b["ask"], Most.ASK, Most.ASK_TEXT)).keepList("owns", linesOf(b["owns"], Most.OWNS, Most.OWNS_TEXT))
        OwnBot((if (bot.splits) neat else neat.drop("splits")).let { if (bot.use != null) it else it.drop("use") })
    }
    val neat = t.raw.with("name", lineOf(t.raw["name"], Most.NAME)).keepText("line", lineOf(t.raw["line"], Most.LINE)).keepText("goal", lineOf(t.raw["goal"], Most.GOAL))
    return OwnTeam(if (bots.any { it.id == t.lead }) neat else neat.drop("lead")).withBots(bots)
}

/** The saved list, without what can't be a team. A record from before there were own teams has none. */
internal fun readOwn(v: JsonElement?): List<OwnTeam> {
    val seen = mutableSetOf<String>()
    fun fresh(o: JsonObject, kind: Regex): Boolean = o["id"].textOrNull()?.let { kind.matches(it) && seen.add(it) } == true
    return (v as? JsonArray).orEmpty().mapNotNull { it as? JsonObject }.filter { fresh(it, OWN_ID) && lineOf(it["name"], 1).isNotEmpty() }.take(Most.TEAMS)
        .map { t -> tidyOwn(OwnTeam(t).let { own -> own.withBots(own.bots.filter { fresh(it.raw, BOT_ID) && lineOf(it.raw["n"], 1).isNotEmpty() }) }) }
}

internal enum class WrongField(val id: String) { Name("name"), Job("job"), Use("use"), Bots("bots") }
/** [at]: a bot's id, or `team`. */
internal data class Wrong(val at: String, val field: WrongField, val why: String)

/** Bots send each other work by name. These names are read as an address in a room, or as asking who is there. */
internal fun cantReach(name: String): Boolean = '/' in name || lower(name) in setOf("list", "?", "*", "roster", "teammates")
internal const val CANT_REACH = "Other bots can’t send work to this name. Pick another one."

/** What has to change before this team can be saved, next to the owner's other teams. */
internal fun wrongIn(t: OwnTeam, all: List<OwnTeam>): List<Wrong> {
    val out = mutableListOf<Wrong>()
    fun team(field: WrongField, why: String) { out += Wrong("team", field, why) }
    val others = all.filter { it.id != t.id }
    val elsewhere = others.flatMap { x -> x.bots.map { it to x.name } }
    val bots = t.bots
    if (t.name.isBlank()) team(WrongField.Name, "Give the team a name.")
    else if (others.any { same(it.name, t.name) }) team(WrongField.Name, "You already have a team with this name.")
    if (others.size >= Most.TEAMS) team(WrongField.Bots, "You can have ${Most.TEAMS} teams of your own.")
    if (bots.isEmpty()) team(WrongField.Bots, "Add at least one bot.")
    if (bots.size > Most.BOTS) team(WrongField.Bots, "A team can have ${Most.BOTS} bots.")
    if (bots.size + elsewhere.size > Most.ALL_BOTS) team(WrongField.Bots, "Your own teams can have ${Most.ALL_BOTS} bots together.")
    bots.forEachIndexed { i, b ->
        val before = bots.take(i)
        val twin = elsewhere.firstOrNull { same(it.first.name, b.name) }
        if (b.name.isBlank()) out += Wrong(b.id, WrongField.Name, "Give this bot a name.")
        else if (b.use == null && cantReach(b.name)) out += Wrong(b.id, WrongField.Name, CANT_REACH)
        else if (before.any { same(it.name, b.name) }) out += Wrong(b.id, WrongField.Name, "Another bot in this team has this name.")
        else if (twin != null) out += Wrong(b.id, WrongField.Name, "${twin.second} already has a bot with this name.")
        if (b.job.isBlank()) out += Wrong(b.id, WrongField.Job, "Say what this bot does.")
        val use = b.use
        if (use != null && (before.any { it.use == use } || elsewhere.any { it.first.use == use })) out += Wrong(b.id, WrongField.Use, "That bot already has a place. Pick another one.")
    }
    return out
}

// MARK: - One list of teams for every page

internal fun JsonObject.own(): List<OwnTeam> = readOwn(this["own"])

private fun asTeam(t: OwnTeam): CatalogTeam {
    val bots = t.bots
    val lead = bots.firstOrNull { it.id == t.lead }
    return CatalogTeam(
        t.id, t.name, t.line, t.goal, lead?.name.orEmpty(), "own", rules = emptyList(), jobs = bots.mapNotNull { it.first }, alone = emptyList(), asks = bots.flatMap { it.ask }.distinct(),
        art = (lead ?: bots.firstOrNull())?.art ?: PLAIN_ART, bots = bots.filter { it != lead }.map { it.name to it.art }, own = t,
    )
}

/** The owner's own teams first, then the built-in ones. */
internal fun CompanyCatalog.allTeams(own: List<OwnTeam>): List<CatalogTeam> = own.map(::asTeam) + teams

/** Every team in the company: the built-in ones that were added, and one of your own unless it is turned off. */
internal fun JsonObject.inCompany(): Set<String> {
    val off = section("setup").items("off").mapNotNull { it.textOrNull() }.toSet()
    return own().map { it.id }.filter { it !in off }.toSet() + joined()
}

internal typealias NameOf = (key: String, was: String) -> String

/** Names with the owner's changes. An own team has its names in itself, so a changed name of a built-in bot never lands on it. */
internal fun nameOfTeam(t: CatalogTeam, nameOf: NameOf): String = if (t.own != null) t.name else nameOf("team:${t.id}", t.name)
/** Empty when nobody leads. */
internal fun nameOfLead(t: CatalogTeam, nameOf: NameOf): String = if (t.own != null) t.lead else nameOf("bot:${t.lead}", t.lead)

/** The lead's key, or null when nobody leads. */
internal val CatalogTeam.leadKey: String? get() = if (own != null) own.lead else "lead"

/**
 * One bot of a team as Office makes it. [key] is how the company remembers it: `lead`, the catalog's name, or an own bot's id.
 * [use]: a bot already in the account that takes the place.
 */
internal data class Place(val key: String, val name: String, val art: String, val lead: Boolean = false, val use: String? = null)

/** The key of one place in the whole company, as Set up keeps it. */
internal fun placeKey(team: String, key: String) = "$team/$key"

internal fun placesOf(t: CatalogTeam, nameOf: NameOf): List<Place> {
    val own = t.own
    if (own != null) return own.bots.map { Place(it.id, it.name, it.art, lead = it.id == own.lead) }.sortedByDescending { it.lead }
    return listOf(Place("lead", nameOfLead(t, nameOf), t.art, lead = true)) + t.bots.map { (n, art) -> Place(n, nameOf("bot:${placeKey(t.id, n)}", n), art) }
}

/** "Mila leads 3 bots", or "3 bots" when nobody leads. */
internal fun ledBy(lead: String, bots: Int): String = if (lead.isEmpty()) many(bots, "bot") else "$lead leads ${many(bots, "bot")}"

// MARK: - What a bot is told and saved with

/** What one kind of built-in bot does (`office-company-roles.json`, a copy of the web's roles.json). */
internal data class BotRole(val does: String, val owns: List<String>, val splits: Boolean)

/** Everything other bots are shown about it (name, title, tagline, description, [owns]) and its own instructions ([prompt]). */
internal data class BotWords(val prompt: String, val title: String, val tagline: String, val description: String, val owns: List<String>, val welcome: String, val starters: List<String>)

private val LAST_WORD = webRegex("""\s+\S*$""", anyCase = false)
private fun cut(s: String, max: Int) = if (s.length <= max) s else "${s.take(max - 1).replace(LAST_WORD, "")}…"
private fun stop(s: String) = if (s.isNotEmpty() && s.last() in ".!?…") s else "$s."
private fun list(title: String, l: List<String>) = if (l.isEmpty()) "" else "$title\n${l.joinToString("\n") { "- $it" }}"

private val JOB_BLOCK = Regex("OFFICE JOB:\\n[\\s\\S]*?\\nEND OF OFFICE JOB")
/** The Office part of a bot's instructions, when it has one. */
internal fun jobIn(prompt: String): String? = JOB_BLOCK.find(prompt)?.value
/** Puts the Office part in a bot's instructions, in the place of an older one. The rest of them stays as it is. */
internal fun withJob(was: String, block: String): String {
    val old = JOB_BLOCK.find(was)
    return if (old != null) was.replaceRange(old.range, block) else if (was.isBlank()) block else "${was.trimEnd()}\n\n$block"
}

/** What the bot in place [key] is told. [places] are the bots that get made, under the names they get. Null for a place that is not among them. */
internal fun CompanyCatalog.wordsFor(t: CatalogTeam, key: String, nameOf: NameOf, places: List<Place> = placesOf(t, nameOf)): BotWords? {
    val me = places.firstOrNull { it.key == key } ?: return null
    val mine = t.own?.bots?.firstOrNull { it.id == key }
    val team = nameOfTeam(t, nameOf)
    val mates = places.filter { it.key != key }.map { it.name }
    val role = if (t.own != null || me.lead) null else roleOf(t.id, key)
    val splits = me.lead || mine?.splits == true || role?.splits == true
    val plain = t.own != null || same(me.name, key)
    val job = mine?.job ?: if (me.lead) "Take a job for the $team team, split it into parts and see it through" else role?.does ?: key
    val owns = when {
        mine != null -> mine.owns.ifEmpty { listOf(cut(mine.job, Most.OWNS_TEXT)) }
        me.lead -> (listOf("${t.name} jobs with several parts") + t.jobs).take(Most.OWNS)
        else -> role?.owns ?: listOf(key.lowercase(Locale.ROOT))
    }
    val who = if (me.lead) "You are ${me.name}. You lead the $team team${if (mates.isEmpty()) "" else ": ${mates.joinToString(", ")}"}."
        else "You are ${me.name}, ${if (plain) "a bot" else "the $key"} on the $team team." + if (mates.isEmpty()) "" else " The other bots on it: ${mates.joinToString(", ")}."
    val prompt = listOf(
        "OFFICE JOB:\n$who",
        listOf(if (t.line.isEmpty()) "" else stop("The team: ${t.line}"), if (t.goal.isEmpty()) "" else stop("Its goal: ${t.goal}")).filter { it.isNotEmpty() }.joinToString(" "),
        "Your job: ${stop(job)}",
        list("You own this work:", owns),
        list("You may do these without asking:", t.alone),
        list("ALWAYS ASK FIRST (never do these without the user's explicit yes):", if (mine != null) mine.ask else t.asks),
        list("Working with other bots:", listOf(
            "Do the work you own yourself. When a job, or a part of it, belongs to another of the user's bots, hand it to that bot. When you have message_agent, it shows each bot and what it owns, and sends it the work. Give it the links, the context and what done means, because it cannot see this chat.",
            if (splits) "Split a big job into parts and give each part to the bot that owns it. Check what comes back against what was asked. Send weak work back and say what to fix. The job is done when every part is checked."
            else "When a bot gives you work, do your part and hand it back with proof.",
            "You have only the tools and accounts this user gave you. If you cannot reach a bot or an app, say so and name what is missing. Never say something was sent, posted or done when it was not.",
        )),
    ).filter { it.isNotEmpty() }.joinToString("\n\n") + "\nEND OF OFFICE JOB"
    val leads = me.lead && mine == null
    val tagline = cut(if (leads) "Leads $team" else job, 90)
    return BotWords(
        prompt,
        title = if (me.lead) "Leads $team" else if (plain) team else "$key, $team",
        tagline = tagline,
        // The tagline is shown right before it, so this says only what the tagline leaves out.
        description = listOf(
            "${if (me.lead) "Leads" else "Works on"} the $team team.", if (tagline != job && !leads) stop(job) else "", if (t.line.isEmpty()) "" else stop(t.line),
            if (splits) "Splits work, hands it out and checks it." else "",
        ).filter { it.isNotEmpty() }.joinToString(" "),
        owns = owns,
        welcome = "Hi, I’m ${me.name}. " + if (mine != null) stop(tagline) else if (me.lead) "Give $team a job and I’ll get it done with the team." else "I work for $team.",
        starters = if (mine != null) listOfNotNull(mine.first) else if (me.lead) t.jobs.take(3) else emptyList(),
    )
}

/** Other bots find a bot by its handle, so no two in the account have the same one. [taken]: names and handles in small letters. */
internal fun freeHandle(base: String, taken: Set<String>): String {
    var handle = base
    var i = 2
    while (handle in taken || agentName(handle) in taken) handle = "$base-${i++}"
    return handle
}
/** The account wants a name of three letters or more. */
internal fun agentName(handle: String): String = if (handle.length >= 3) handle else "$handle-bot"

// MARK: - What Create makes

/** One team that gets made. [places]: its bots, the lead first when it has one. [off]: the ones left out, by their keys. */
internal data class BuildTeam(val id: String, val name: String, val goal: String, val places: List<Place>, val off: List<String>)

/** Who is in each place now, by team. */
internal fun JsonObject.crews(): Map<String, Map<String, String>> = section("crew").keys.associateWith { crew(it) }

/**
 * These teams, ready to be made, without the bots that are [off]. Other bots send work by name, so a built-in bot whose name is
 * taken gets its team's name too. Bots of your own keep the name you gave them, and so do bots that are already made ([crew]).
 * [answers]: what was said about a name the account already has, `new` or the bot to use.
 */
internal fun buildOf(teams: List<CatalogTeam>, off: Set<String>, answers: Map<String, String>, nameOf: NameOf, crew: Map<String, Map<String, String>> = emptyMap()): List<BuildTeam> {
    val taken = mutableSetOf<String>()
    val built = teams.sortedBy { if (it.own != null) 0 else if (it.id in crew) 1 else 2 }.associate { t ->
        val (here, out) = placesOf(t, nameOf).partition { it.lead || placeKey(t.id, it.key) !in off }
        t.id to BuildTeam(t.id, nameOfTeam(t, nameOf), t.goal, here.map { p ->
            val said = answers[placeKey(t.id, p.key)]
            val use = if (said != null) said.takeIf { it != "new" } else t.own?.bots?.firstOrNull { it.id == p.key }?.use
            var name = p.name
            if (!taken.add(lower(name)) && t.own == null) {
                name = "${p.name} (${nameOfTeam(t, nameOf)})"
                var i = 2
                while (!taken.add(lower(name))) name = "${p.name} ${i++}"
            }
            p.copy(name = name, use = use)
        }, out.map { it.key })
    }
    return teams.mapNotNull { built[it.id] }
}

/** Everything Set up makes now. */
internal fun JsonObject.plan(catalog: CompanyCatalog): List<BuildTeam> {
    val d = CompanyDraft(section("setup"), catalog, own())
    return buildOf(d.teamsOn, d.off, d.answers, this::nameOf, crews())
}

/** One team as it would be made next to the others in the company. */
internal fun JsonObject.planTeam(catalog: CompanyCatalog, id: String): BuildTeam? {
    val all = catalog.allTeams(own())
    val team = all.firstOrNull { it.id == id } ?: return null
    val on = inCompany()
    val d = CompanyDraft(section("setup"), catalog, own())
    return buildOf(all.filter { it.id != id && it.id in on } + team, d.off, d.answers, this::nameOf, crews()).firstOrNull { it.id == id }
}

/** The bot that was picked for a place: an answer about its name first, else the one in the team itself. */
internal fun JsonObject.pickedFor(team: String, key: String): String? {
    val said = section("setup").section("same")[placeKey(team, key)].textOrNull()
    return if (said != null) said.takeIf { it != "new" } else own().firstOrNull { it.id == team }?.bots?.firstOrNull { it.id == key }?.use
}

/** A bot in the account. [team] and [role]: the place it was made for. */
internal data class PlaceBot(val id: String, val name: String, val team: String? = null, val role: String? = null)

/** [Kept]: made before. [Use]: a bot of yours. [New]: made now. [Clash]: you have a bot with this name and have not said which. [Gone]: the bot you picked is not in the account. */
internal enum class Fill(val id: String) { Kept("kept"), Use("use"), New("new"), Clash("clash"), Gone("gone") }
/** [twin]: a bot with the same name. [busy]: it has another place already. */
internal data class Filled(val team: String, val place: Place, val fill: Fill, val bot: PlaceBot? = null, val twin: PlaceBot? = null, val busy: Boolean = false)

/** Every bot of these teams and where it comes from. */
internal fun fillOf(teams: List<BuildTeam>, crew: Map<String, Map<String, String>>, account: List<PlaceBot>, answers: Map<String, String> = emptyMap()): List<Filled> {
    val by = account.associateBy { it.id }
    val first = teams.flatMap { t ->
        t.places.map { p ->
            if (p.use != null) by[p.use].let { Filled(t.id, p, if (it != null) Fill.Use else Fill.Gone, it) }
            else (crew[t.id]?.get(p.key)?.let { by[it] } ?: account.firstOrNull { it.team == t.id && it.role == p.key }).let { Filled(t.id, p, if (it != null) Fill.Kept else Fill.New, it) }
        }
    }
    val busy = first.mapNotNull { it.bot?.id }.toSet() + crew.values.flatMap { it.values }
    return first.map { p ->
        val twins = if (p.fill == Fill.New) account.filter { same(it.name, p.place.name) } else emptyList()
        if (twins.isEmpty() || answers[placeKey(p.team, p.place.key)] == "new") p
        else twins.firstOrNull { it.id !in busy }.let { free -> p.copy(fill = Fill.Clash, twin = free ?: twins[0], busy = free == null) }
    }
}

internal data class FillCount(val all: Int, val fresh: Int, val reused: Int, val open: Int)
internal fun countOf(l: List<Filled>) = FillCount(l.size, l.count { it.fill == Fill.New }, l.count { it.fill == Fill.Kept || it.fill == Fill.Use }, l.count { it.fill == Fill.Clash || it.fill == Fill.Gone })

// MARK: - Changing the record

/** Puts a team in the record, already tidied and checked. The places a bot was picked for, or taken from, follow it. */
internal fun JsonObject.saveOwn(next: OwnTeam): JsonObject {
    val all = own()
    val was = all.firstOrNull { it.id == next.id }
    val bots = next.bots
    fun before(id: String) = was?.bots?.firstOrNull { it.id == id }
    val moved = bots.filter { before(it.id)?.use != it.use }.map { it.id }.toSet()
    var out = with("own", (if (was == null) all + next else all.map { if (it.id == next.id) next else it }).map { it.raw }.toJson())
    if (flag("made") || next.id in section("crew")) {
        val had = crew(next.id)
        val now = LinkedHashMap<String, JsonElement>()
        for (b in bots) (b.use ?: if (b.id in moved) null else had[b.id])?.let { now[b.id] = JsonPrimitive(it) }
        out = out.with("crew", out.section("crew").with(next.id, JsonObject(now)))
    }
    val gone = moved.map { placeKey(next.id, it) }.toSet()
    val answers = out.section("setup").section("same")
    if (answers.keys.any { it in gone }) out = out.setAnswer("same", JsonObject(answers.filterKeys { it !in gone }))
    // The seats these bots hold show their new names.
    val renamed = bots.mapNotNull { b -> before(b.id)?.takeIf { it.name != b.name }?.let { it to b.name } }
    if (renamed.isEmpty()) return out
    val names = renamed.associate { (old, to) -> lower(old.name) to to }
    val made = crew(next.id)
    val ids = renamed.mapNotNull { (old, to) -> made[old.id]?.let { it to to } }.toMap()
    return out.changeSeats { s ->
        val held = (s["holder"] as? JsonObject)?.let { Holder(it) }
        val to = held?.takeIf { it.isBot }?.let { h -> h.botId?.let { ids[it] } ?: names[lower(h.name)] }
        if (held == null || to == null) s else s.with("holder", held.raw.with("name", to))
    }
}

/** Takes a team out of the record with everything kept for it. Its bots stay in the account. */
internal fun JsonObject.removeOwn(id: String): JsonObject {
    fun mine(key: String) = key == id || key.startsWith("$id/")
    var out = with("own", own().filter { it.id != id }.map { it.raw }.toJson())
    for (key in listOf("crew", "rules", "over")) if (key in out) out = out.with(key, JsonObject(out.section(key).filterKeys { !mine(it) }))
    val setup = out.section("setup")
    if ("off" in setup) out = out.setAnswer("off", setup.items("off").filter { off -> off.textOrNull()?.let { mine(it) } != true }.toJson())
    if ("same" in setup) out = out.setAnswer("same", JsonObject(setup.section("same").filterKeys { !mine(it) }))
    return out
}

/** The bots a team has: the ones already made, and the ones that are not left out. */
internal fun JsonObject.placesHere(t: CatalogTeam): List<Place> {
    val off = section("setup").items("off").mapNotNull { it.textOrNull() }.toSet()
    val made = crew(t.id)
    return placesOf(t, this::nameOf).filter { it.lead || it.key in made || placeKey(t.id, it.key) !in off }
}

/** The job of one place, for a bot that keeps its own [name]. */
internal fun JsonObject.wordsHere(catalog: CompanyCatalog, team: String, key: String, name: String): BotWords? {
    val t = catalog.allTeams(own()).firstOrNull { it.id == team } ?: return null
    return catalog.wordsFor(t, key, this::nameOf, placesOf(t, this::nameOf).map { if (it.key == key) it.copy(name = name) else it })
}

/** The place of an own team that holds this bot, by its id, or by its name for a seat that does not know the bot yet. */
internal fun JsonObject.ownPlaceOf(bot: String?, name: String): Pair<OwnTeam, OwnBot>? {
    for (t in own()) {
        val made = crew(t.id)
        t.bots.firstOrNull { b -> if (bot != null) made[b.id] == bot else same(b.name, name) }?.let { return t to it }
    }
    return null
}
