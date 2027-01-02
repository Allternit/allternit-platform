package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import java.text.Collator
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * Set up's one saved draft: what Create makes from it, and how the 3D office sees and changes it (web setup-link.ts, iOS
 * CompanyDraft; contract: COMPANY-FEED.md, cap `setup`). The pages and 3D both read and write this draft, so neither can show
 * something the other doesn't. 3D only picks from the lists it was sent. The name, files, amounts and types of your own are
 * typed in the app.
 */

internal data class SetupChoice(val id: String, val name: String, val note: String)

internal val SETUP_SIZES = listOf(
    SetupChoice("me", "Just me", "Every question comes to you. Add people any time."),
    SetupChoice("few", "A few of us", "You, managers and the people doing the work."),
    SetupChoice("big", "A bigger company", "Adds executives, a board and outside help."),
)
internal val SETUP_DEPTHS = listOf(
    SetupChoice("quick", "Quick", "Only the main facts of each file"),
    SetupChoice("mid", "Normal", "The facts most teams need"),
    SetupChoice("deep", "Careful", "Small details too. Takes longer"),
)
/** "This computer" is the web's word; on a phone it is one of yours. */
internal val SETUP_PLACES = listOf(
    SetupChoice("cloud", "Allternit Cloud", "Always there. Sleeps when nobody needs it. Comes with a paid plan."),
    SetupChoice("here", "Your computer", "Your files stay there. It has to be on."),
    SetupChoice("server", "A server you own", "Reached with SSH. Runs day and night."),
)
internal val SETUP_RULES = YES_RULES.map { (id, name, text) -> SetupChoice(id, name, text) }

/** What 3D may choose, by its name in the messages. [step]: the step of the Set up page it belongs to. [list]: any number of them, not one. */
internal enum class SetupKey(val id: String, val step: Int, val list: Boolean = false) {
    Business("business", 0), Types("types", 2, true), Read("read", 3), Teams("teams", 4, true), Size("size", 5), Where("where", 6), Decide("decide", 7);

    companion object { fun of(id: String?): SetupKey? = entries.firstOrNull { it.id == id } }
}

/** A type that can be in the ontology, and whether it is. */
internal data class TypeChoice(val id: String, val type: OntoType, val on: Boolean)
/** A document worth having that a file was added for. [name] is the catalog's, [from] the file's own. */
internal data class DraftFile(val name: String, val from: String?, val app: Boolean)

/** Where Set up lists a team: your own, the ones this kind of business starts with, or all the others. */
internal enum class TeamFrom { Own, Kind, More }
/** A team Set up offers. [on]: Create makes it. */
internal data class TeamChoice(val team: CatalogTeam, val from: TeamFrom, val on: Boolean)

/** [saved] is the record's `setup`, with every field this app doesn't know. A change makes a new one. [own]: the owner's own teams, which the record keeps beside it. */
internal class CompanyDraft(val saved: JsonObject, private val catalog: CompanyCatalog, private val own: List<OwnTeam> = emptyList()) {
    private fun whole(key: String): Int = saved.num(key)?.toInt() ?: 0
    val step: Int get() = whole("step").coerceIn(0, LAST_STEP)
    val far: Int get() = whole("far").coerceIn(0, LAST_STEP)
    /** Something was chosen or opened before. */
    val begun: Boolean get() = listOf("step", "far", "biz", "name").any { it in saved }
    val name: String get() = saved.str("name").orEmpty().trim()
    val business: Business = catalog.business(saved.str("biz")) ?: catalog.business("software-company") ?: catalog.businesses.first()
    private val template = catalog.ontologyOf(business)
    private val onto = (saved["onto"] as? JsonObject)?.let { readOntology(it) } ?: template
    val types: List<OntoType> get() = onto.first
    val links: List<TypeLink> get() = onto.second
    /** Types that are turned off, kept so they can come back with their relationships. */
    private val spare = (saved["spare"] as? JsonObject)?.let { readOntology(it) } ?: (emptyList<OntoType>() to emptyList<TypeLink>())
    val have: JsonObject get() = saved.section("have")
    private fun ids(key: String): Set<String> = saved.items(key).mapNotNull { it.textOrNull() }.toSet()
    /** Teams (`support`) and bots (`support/Refund Helper`) that are left out. */
    val off: Set<String> = ids("off")
    /** Built-in teams added to the ones this kind of business starts with. */
    private val more: Set<String> = ids("more")
    /** What was said about a name the account already has, by place: `new`, or the bot to use. */
    val answers: Map<String, String> get() = saved.section("same").mapNotNull { (place, v) -> v.textOrNull()?.let { place to it } }.toMap()
    val depth: String get() = saved.str("depth") ?: "mid"
    val size: String get() = saved.str("size") ?: "few"
    val place: String get() = saved.str("place") ?: "cloud"
    /** The rule for every bot in a seat with none of its own. Null until the person picks one. */
    val decide: String? get() = saved.str("decide")?.takeIf { d -> SETUP_RULES.any { it.id == d } }
    /** Every team there is to pick: your own first, then the ones for this kind of business, then all the others. */
    val teams: List<TeamChoice> = catalog.teamsOf(business).let { kind ->
        val (mine, stock) = catalog.allTeams(own).partition { it.own != null }
        mine.map { TeamChoice(it, TeamFrom.Own, it.id !in off) } + kind.map { TeamChoice(it, TeamFrom.Kind, it.id !in off) } +
            stock.filter { it !in kind }.map { TeamChoice(it, TeamFrom.More, it.id in more) }
    }
    val teamsOn: List<CatalogTeam> get() = teams.filter { it.on }.map { it.team }
    /** The bots of the teams that are on, without the ones that are left out. */
    val botCount: Int get() = teamsOn.sumOf { botsOf(it) }
    fun botsOf(t: CatalogTeam): Int = placesOf(t) { _, was -> was }.count { it.lead || placeKey(t.id, it.key) !in off }
    val knowledge: List<Knowledge> get() = catalog.knowledgeOf(business)
    val files: List<DraftFile> get() = knowledge.mapNotNull { k ->
        (have[k.name] as? JsonObject)?.takeIf { !it.flag("found") }?.let { DraftFile(k.name, it.str("from"), it.str("app") != null) }
    }
    val businesses: List<Business> get() = (listOf(business) + POPULAR_BUSINESSES.mapNotNull { catalog.business(it) }).distinctBy { it.id }
    /** A server is set up on a computer, so it is there only when it was chosen there. */
    val places: List<SetupChoice> get() = SETUP_PLACES.filter { it.id != "server" || place == "server" }

    /** The template's plain word for it. One of your own gets a code, because its name may be private. */
    private fun typeId(name: String): String {
        val at = template.first.indexOfFirst { it.name == name }
        catalog.typeWords(business).getOrNull(at)?.let { return it.lowercase(java.util.Locale.ROOT).replace(Regex("[^A-Za-z0-9_]+"), "-") }
        var code = 5381L
        name.codePoints().forEach { code = ((code * 33) and 0xffffffffL) xor it.toLong() }
        return "own-${code.toString(36)}"
    }

    /** Every type there is to pick, on or off: the template's first, then your own by name, so turning one off moves none. */
    val choices: List<TypeChoice> get() {
        val words = Collator.getInstance()
        val on = types.map { it.name }.toSet()
        val all = LinkedHashMap<String, OntoType>()
        for (t in template.first + (spare.first + types).sortedWith { a, b -> words.compare(a.name, b.name) }) all[t.name] = t
        return all.values.map { TypeChoice(typeId(it.name), it, it.name in on) }
    }

    // MARK: Changing

    private fun next(saved: JsonObject) = CompanyDraft(saved, catalog, own)
    fun set(key: String, value: JsonElement?): CompanyDraft = next(saved.with(key, value))
    fun set(key: String, value: String): CompanyDraft = set(key, JsonPrimitive(value))
    private fun setIds(key: String, ids: Collection<String>) = set(key, JsonArray(ids.map { JsonPrimitive(it) }))

    /** Opens a step, and remembers how far the person came. */
    fun go(step: Int): CompanyDraft = set("far", JsonPrimitive(maxOf(whole("far"), step))).set("step", JsonPrimitive(step))

    /** Another kind of business starts from its own template. The same one again changes nothing. Teams of your own stay as they are. */
    fun choose(b: Business): CompanyDraft {
        if (b.id == business.id) return set("biz", b.id)
        val (types, links) = catalog.ontologyOf(b)
        return set("biz", b.id).set("onto", ontologyAnswer(types, links)).set("spare", null as JsonElement?)
            .setIds("off", off.filter { it.startsWith("own-") }).setIds("more", emptyList()).set("have", EMPTY_OBJECT).set("apps", JsonArray(emptyList()))
    }

    /** Turns types on and off by name. One that is off keeps its relationships for when it comes back. */
    fun setTypes(names: Set<String>): CompanyDraft {
        val all = choices.map { it.type }
        // Newest words last, so a relationship you renamed keeps your words.
        val known = LinkedHashMap<Pair<String, String>, TypeLink>()
        for (l in template.second + spare.second + links) known[l.from to l.to] = l
        fun part(keep: Boolean) = ontologyAnswer(all.filter { (it.name in names) == keep }, known.values.filter { (it.from in names && it.to in names) == keep })
        return set("onto", part(true)).set("spare", part(false))
    }

    /** One of your own. A name that is there already is only turned on. */
    fun addType(name: String): CompanyDraft {
        val on = types.map { it.name }.toSet()
        choices.firstOrNull { it.type.name.equals(name, true) }?.let { return setTypes(on + it.type.name) }
        val link = types.firstOrNull()?.let { listOf(TypeLink(name, "belongs to", it.name)) }.orEmpty()
        return set("onto", ontologyAnswer(types + OntoType(name, emptyList(), emptyList()), links + link)).setTypes(on + name)
    }

    /** Other words for one relationship. */
    fun relabel(at: Int, label: String): CompanyDraft = set("onto", ontologyAnswer(types, links.mapIndexed { i, l -> if (i == at) l.copy(label = label) else l }))

    /** Turns one team on or off, whichever list it is in. */
    fun turn(id: String, on: Boolean): CompanyDraft {
        val extra = teams.any { it.from == TeamFrom.More && it.team.id == id }
        val key = if (extra) "more" else "off"
        val was = if (extra) more else off
        return setIds(key, if (on == extra) was + id else was - id)
    }

    /** Leaves one bot out of its team, or takes it back. */
    fun flip(team: String, bot: String): CompanyDraft = placeKey(team, bot).let { setIds("off", if (it in off) off - it else off + it) }

    /** What to do about a name the account already has: `new`, the bot to use, or null to be asked again. */
    fun answer(place: String, what: String?): CompanyDraft = set("same", saved.section("same").with(place, what?.let { JsonPrimitive(it) }))

    /**
     * Puts one choice from 3D in the draft and opens its step. Checked against today's lists again, because the draft may have
     * changed since they were sent.
     */
    fun apply(key: SetupKey, value: List<String>): CompanyDraft {
        fun among(list: List<SetupChoice>, field: String): CompanyDraft? = value.singleOrNull()?.takeIf { v -> list.any { it.id == v } }?.let { set(field, it) }
        val changed = when (key) {
            SetupKey.Business -> value.singleOrNull()?.let { catalog.business(it) }?.let { choose(it) }
            SetupKey.Types -> choices.let { all -> if (all.map { it.id }.containsAll(value)) setTypes(all.filter { it.id in value }.map { it.type.name }.toSet()) else null }
            // A bot left out of its team stays out.
            SetupKey.Teams -> if (teams.map { it.team.id }.containsAll(value)) teams.filter { it.on != (it.team.id in value) }.fold(this) { d, t -> d.turn(t.team.id, !t.on) } else null
            SetupKey.Read -> among(SETUP_DEPTHS, "depth")
            SetupKey.Size -> among(SETUP_SIZES, "size")
            SetupKey.Where -> among(SETUP_PLACES, "place")
            SetupKey.Decide -> among(SETUP_RULES, "decide")
        }
        return changed?.go(key.step) ?: this
    }

    companion object { const val LAST_STEP = 7 }
}

/** The answer from Set up for a bot that gets [seat] after Create, unless the seat has its own rule. */
internal fun JsonObject.startingRule(seat: Seat): String? =
    if (!flag("made") || seat.rule.isNotEmpty() || seat.holder?.isBot == true) null
    else section("setup").str("decide")?.takeIf { d -> SETUP_RULES.any { it.id == d } }

// MARK: - The company while it is made

internal enum class MakeKind(val id: String) { Type("type"), File("file"), Team("team") }

/** How one part is coming along while the company is created. */
internal sealed interface MakeState {
    data object Waiting : MakeState
    data object Making : MakeState
    data object Ready : MakeState
    data class Failed(val why: String) : MakeState
}

/** One part of the company: a type and a file are there or not, a team takes a while. [key]: the type's id, the catalog's name for the file, or the team's id. */
internal data class MakePart(val kind: MakeKind, val key: String, val name: String, val state: MakeState) {
    val id: String get() = "${kind.id}:$key"
}

internal fun List<MakePart>.busy(): Boolean = any { it.state == MakeState.Waiting || it.state == MakeState.Making }
internal fun List<MakePart>.allReady(): Boolean = all { it.state == MakeState.Ready }
/** Failed parts back in line, one or all. What is ready, being made or waiting stays as it is. */
internal fun List<MakePart>.again(id: String?): List<MakePart> = map { if (it.state is MakeState.Failed && (id == null || it.id == id)) it.copy(state = MakeState.Waiting) else it }

// MARK: - The 3D office

/** The last step in 3D: the Create question is open, or the company is being made. */
private const val CREATE_STEP = 9
/** 3D starts with "Open" (0: nothing chosen yet) and ends with "Create" (9); the page's eight steps are between them. Only mapped here. */
private fun in3D(page: Int) = page + 1

/** What 3D asks to have typed in the app while Set up is open there, and the page's step that has it. */
internal fun stepBeside(page: CompanyPlace): Int? = if (page.item != null) null else mapOf("business" to 0, "brain" to 1, "documents" to 1, "ontology" to 2, "people" to 7)[page.page]

/**
 * The draft as 3D may have it, without `type` and `n`. No setup is open once the company is made and its last screen is left.
 * [scrub] takes private words out of every name a person could have typed.
 */
internal fun setupFor(d: CompanyDraft, scrub: CompanyScrubber, made: Boolean = false, asking: Boolean = false, parts: List<MakePart>? = null, nameOf: (String, String) -> String = { _, was -> was }): JsonObject {
    if (made && parts == null) return buildJsonObject { put("step", JsonNull) }
    val step = if (parts != null || asking) CREATE_STEP else if (d.begun) in3D(d.step) else 0
    val types = d.choices
    fun texts(list: List<String>) = JsonArray(list.map { JsonPrimitive(it) })
    fun options(list: List<SetupChoice>) = JsonArray(list.map { buildJsonObject { put("id", it.id); put("name", it.name); put("note", it.note) } })
    return buildJsonObject {
        put("step", step); put("far", maxOf(step, if (d.begun) in3D(d.far) else 0))
        put("draft", buildJsonObject {
            put("business", d.business.id); put("name", if (d.name.isEmpty()) "" else scrub.strictly(d.name, 60, "Your company"))
            put("types", texts(types.filter { it.on }.map { it.id })); put("read", d.depth); put("teams", texts(d.teamsOn.map { it.id }))
            put("size", d.size); put("where", d.place); put("decide", d.decide.orEmpty())
        })
        put("options", buildJsonObject {
            put("business", JsonArray(d.businesses.map { buildJsonObject { put("id", it.id); put("name", it.name) } }))
            put("types", JsonArray(types.map { buildJsonObject { put("id", it.id); put("name", scrub.strictly(it.type.name, 40, "A type of yours")) } }))
            put("read", options(SETUP_DEPTHS))
            // Every word of a team of your own is yours, so all of it is checked. The catalog's words are its own.
            put("teams", JsonArray(d.teams.map { (t) ->
                buildJsonObject {
                    put("id", t.id); put("name", scrub.strictly(nameOfTeam(t, nameOf), 40, if (t.own != null) "A team of yours" else t.name))
                    put("note", if (t.own != null) scrub.strictly(t.goal, 90) else t.goal); put("art", t.art)
                }
            }))
            put("size", options(SETUP_SIZES)); put("where", options(d.places)); put("decide", options(SETUP_RULES))
        })
        put("build", if (parts == null) JsonNull else JsonArray(parts.map { p ->
            buildJsonObject {
                // A file goes by the catalog's name for it, never its own.
                put("id", p.id); put("name", if (p.kind == MakeKind.File) p.name else scrub.strictly(p.name, 60, "A part"))
                when (val s = p.state) {
                    MakeState.Waiting -> put("state", "wait")
                    MakeState.Making -> put("state", "doing")
                    MakeState.Ready -> put("state", "done")
                    is MakeState.Failed -> { put("state", "failed"); put("why", scrub.strictly(s.why, 140, "It could not be made.")) }
                }
            }
        }))
    }
}
