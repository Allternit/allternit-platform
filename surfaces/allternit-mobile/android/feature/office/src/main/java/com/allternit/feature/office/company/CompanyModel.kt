package com.allternit.feature.office.company

import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * What the screens read from the record, and every change they make to it. Reads are small views over the raw tree;
 * changes return a new tree with only the named field replaced (web company-data.tsx and seats.ts types).
 */

// MARK: - Seats

internal data class Holder(val raw: JsonObject) {
    val isBot: Boolean get() = raw.str("kind") == "bot"
    val name: String get() = raw.str("name").orEmpty()
    val you: Boolean get() = raw.flag("you")
    val job: String get() = raw.str("job").orEmpty()
    val art: String? get() = raw.str("art")
    /** The real bot in the seat. Null in a record from before seats kept it, and for a bot nobody has made yet. */
    val botId: String? get() = raw["botId"].textOrNull()?.takeIf { it.isNotEmpty() }

    companion object {
        fun person(name: String, you: Boolean = false) = Holder(buildJsonObject { put("kind", "person"); put("name", name); if (you) put("you", true) })
        fun bot(name: String, job: String, look: String, botId: String) =
            Holder(buildJsonObject { put("kind", "bot"); put("look", look); put("name", name); put("job", job); put("botId", botId) })
    }
}

internal data class Seat(val raw: JsonObject) {
    val id: String get() = raw.str("id").orEmpty()
    val title: String get() = raw.str("title").orEmpty()
    val boss: String? get() = raw.str("boss")
    val holder: Holder? get() = raw.child("holder")?.let { Holder(it) }
    /** What a bot in this seat may decide: `person` (ask first) until the owner picks. The person's computer holds the bot to it ([SeatCap]). */
    /** Empty until the person picks one: the bot then follows its own settings. */
    val rule: String get() = raw.str("yes").orEmpty()
    /** Dollars each time. */
    val limit: Double? get() = raw.num("limit")
    /** Dollars a day, null for no daily amount. One that can't be read allows nothing. */
    val limitDay: Double? get() = raw["limitDay"].let { if (it == null || it is JsonNull) null else raw.num("limitDay") ?: 0.0 }
}

internal fun JsonObject.flag(key: String): Boolean = (this[key] as? JsonPrimitive)?.booleanOrNull == true

internal fun JsonObject.seats(): List<Seat> = items("seats").mapNotNull { (it as? JsonObject)?.let(::Seat) }

internal fun JsonObject.changeSeats(change: (JsonObject) -> JsonObject): JsonObject =
    with("seats", items("seats").map { if (it is JsonObject) change(it) else it }.toJson())

internal fun JsonObject.changeSeat(id: String, change: (JsonObject) -> JsonObject): JsonObject =
    changeSeats { if (it.str("id") == id) change(it) else it }

internal fun JsonObject.addSeat(id: String, title: String, holder: Holder?, boss: String?): JsonObject =
    with("seats", (items("seats") + buildJsonObject { put("id", id); put("title", title); put("holder", holder?.raw ?: JsonNull); put("boss", boss?.let { JsonPrimitive(it) } ?: JsonNull) }).toJson())

/** Takes a seat off the chart. Its team moves up to the seat above. */
internal fun JsonObject.removeSeat(id: String): JsonObject {
    val up: JsonElement = items("seats").mapNotNull { it as? JsonObject }.firstOrNull { it.str("id") == id }?.get("boss") ?: JsonNull
    return with("seats", items("seats").filter { (it as? JsonObject).str("id") != id }.map { if (it is JsonObject && it.str("boss") == id) it.with("boss", up) else it }.toJson())
}

/** Renames a person or bot everywhere they hold a seat. Null when someone else already has that name. */
internal fun JsonObject.renameHolder(h: Holder, to: String): JsonObject? {
    val kind = h.raw.str("kind")
    if (to == h.name) return this
    if (seats().any { s -> s.holder?.let { it.raw.str("kind") == kind && it.name.equals(to, true) && it.name != h.name } == true }) return null
    val out = changeSeats { s ->
        val held = s.child("holder")
        if (held != null && held.str("kind") == kind && held.str("name") == h.name) s.with("holder", held.with("name", to)) else s
    }
    if (!h.isBot) return out
    val names = out.section("names")
    val key = names.entries.firstOrNull { it.key.startsWith("bot:") && it.value.textOrNull() == h.name }?.key ?: "bot:${h.name}"
    return out.with("names", names.with(key, to))
}

/** Ties the seats a bot called [name] holds to the real bot, once it is made. Seats already tied to a bot stay. */
internal fun JsonObject.linkBot(name: String, id: String): JsonObject = changeSeats { s ->
    val held = s.child("holder")?.let { Holder(it) }
    if (held != null && held.isBot && held.botId == null && held.name.equals(name, true)) s.with("holder", held.raw.with("botId", id)) else s
}

// MARK: - What the computer holds a bot to

/** Loosest first, so the greater of two is the tighter. */
internal enum class CapMode(val id: String) { None("none"), Limit("limit"), Ask("ask") }

/** The parts of a cap a person can change. */
internal enum class CapPart {
    Mode, Item, Day;

    companion object { val all: Set<CapPart> = entries.toSet() }
}

/** One bot's rule as the computer keeps it (allternit-api `/office/seat-caps`). Whole US cents, set only for a limit. */
internal data class SeatCap(val mode: CapMode, val item: Long = 0, val day: Long? = null) {
    val words: String get() = when (mode) {
        CapMode.None -> "no rule from a seat"
        CapMode.Ask -> "asks you first"
        CapMode.Limit -> "up to ${money(item / 100.0)} each time, " + (day?.let { "${money(it / 100.0)} a day" } ?: "no daily amount")
    }

    companion object {
        val NONE = SeatCap(CapMode.None)

        private fun cents(dollars: Double): Long = if (dollars.isNaN()) 0 else Math.round(dollars.coerceIn(0.0, 1e10) * 100)

        /** A seat's rule as a cap. No rule sets none. A rule this app does not know asks, and a limit without an amount allows nothing. */
        fun of(seat: Seat): SeatCap = when (seat.rule) {
            "", "same" -> NONE
            "limit" -> SeatCap(CapMode.Limit, cents(seat.limit ?: 0.0), seat.limitDay?.let { cents(it) })
            else -> SeatCap(CapMode.Ask)
        }

        /** The tighter of two, amount by amount. */
        fun tighter(a: SeatCap, b: SeatCap): SeatCap = when {
            a.mode > b.mode -> a
            b.mode > a.mode -> b
            else -> SeatCap(a.mode, minOf(a.item, b.item), listOfNotNull(a.day, b.day).minOrNull())
        }

        /**
         * What to write over [has], the cap on the computer, for [want], the seat's rule. A part the person did not
         * change ([edits]) is never written looser than it is there.
         */
        fun next(want: SeatCap, has: SeatCap, edits: Set<CapPart>): SeatCap {
            val mode = if (CapPart.Mode in edits) want.mode else maxOf(want.mode, has.mode)
            return when {
                mode != want.mode -> has
                mode != CapMode.Limit || has.mode != CapMode.Limit -> want
                else -> SeatCap(
                    CapMode.Limit, if (CapPart.Item in edits) want.item else minOf(want.item, has.item),
                    if (CapPart.Day in edits) want.day else listOfNotNull(want.day, has.day).minOrNull(),
                )
            }
        }
    }
}

/** The rule for a bot by the seats it holds here, and the seat with the tightest one. Null when it holds none. */
internal fun JsonObject.capFor(bot: String): Pair<Seat, SeatCap>? {
    val held = seats().filter { it.holder?.isBot == true && it.holder?.botId == bot }
    val first = held.maxByOrNull { SeatCap.of(it).mode } ?: return null
    return first to held.map { SeatCap.of(it) }.reduce { a, b -> SeatCap.tighter(a, b) }
}

// MARK: - Names, teams, rules

internal fun JsonObject.nameOf(key: String, was: String): String = section("names").str(key) ?: was
internal fun JsonObject.setName(key: String, to: String): JsonObject = with("names", section("names").with(key, to))

internal fun JsonObject.joined(): Set<String> = items("joined").mapNotNull { it.textOrNull() }.toSet()
internal fun JsonObject.toggleTeam(id: String): JsonObject =
    with("joined", (if (id in joined()) items("joined").filter { it.textOrNull() != id } else items("joined") + JsonPrimitive(id)).toJson())

internal fun JsonObject.crew(team: String): Map<String, String> = section("crew").section(team).mapNotNull { (k, v) -> v.textOrNull()?.let { k to it } }.toMap()
internal fun JsonObject.setCrew(team: String, role: String, bot: String): JsonObject =
    with("crew", section("crew").with(team, section("crew").section(team).with(role, bot)))

/** The team a bot was made for, among the teams in the company. */
internal fun JsonObject.teamOfBot(bot: String): String? {
    val on = joined()
    return section("crew").keys.firstOrNull { it in on && crew(it).containsValue(bot) }
}

internal fun JsonObject.rules(team: CatalogTeam): List<String> =
    (section("rules")[team.id] as? JsonArray)?.mapNotNull { it.textOrNull() } ?: team.rules
internal fun JsonObject.setRules(team: String, rules: List<String>): JsonObject =
    with("rules", section("rules").with(team, rules.map { JsonPrimitive(it) }.toJson()))

internal fun JsonObject.setOverseer(team: String, seat: String): JsonObject = with("over", section("over").with(team, seat))

// MARK: - Renewals

internal data class Renewal(val raw: JsonObject) {
    val id: String get() = raw.str("id").orEmpty()
    val name: String get() = raw.str("n").orEmpty()
    val day: Int get() = raw.num("d")?.toInt() ?: 1
    val amount: Double get() = raw.num("a") ?: 0.0
    val yearly: Boolean get() = (raw.num("year") ?: 0.0) != 0.0
    /** A yearly one's month, 1 to 12. */
    val month: Int? get() = raw.num("m")?.toInt()
}

internal fun JsonObject.renewals(): List<Renewal> = items("renewals").mapNotNull { (it as? JsonObject)?.let(::Renewal) }
internal fun JsonObject.addRenewal(id: String, name: String, day: Int, amount: Double, yearlyIn: Int?): JsonObject =
    with("renewals", (items("renewals") + buildJsonObject {
        put("id", id); put("n", name); put("d", day); put("a", plainNumber(amount))
        if (yearlyIn != null) { put("year", 1); put("m", yearlyIn) }
    }).toJson())
internal fun JsonObject.removeRenewal(id: String): JsonObject = with("renewals", items("renewals").filter { (it as? JsonObject).str("id") != id }.toJson())

/** 120, not 120.0: the same number the web writes. */
internal fun plainNumber(n: Double): JsonPrimitive = if (n == Math.floor(n) && Math.abs(n) < 1e15) JsonPrimitive(n.toLong()) else JsonPrimitive(n)

// MARK: - Documents

internal data class DocPart(val raw: JsonArray) {
    val title: String get() = raw.getOrNull(1).textOrNull().orEmpty()
    val text: String get() = raw.getOrNull(2).textOrNull().orEmpty()
    /** The things its facts were filed under, with each fact. */
    val facts: List<Pair<String, String>> get() = (raw.getOrNull(3) as? JsonArray).orEmpty().mapNotNull { f ->
        val a = f as? JsonArray ?: return@mapNotNull null
        (a.getOrNull(0).textOrNull() ?: return@mapNotNull null) to a.getOrNull(1).textOrNull().orEmpty()
    }
}

internal data class CompanyDoc(val raw: JsonObject) {
    val id: String get() = raw.str("id").orEmpty()
    val name: String get() = raw.str("n").orEmpty()
    val state: String get() = raw.str("s").orEmpty()
    val from: String get() = raw.str("from").orEmpty()
    val parts: List<DocPart> get() = raw.items("b").mapNotNull { (it as? JsonArray)?.let(::DocPart) }
    val text: String get() = parts.joinToString("\n") { it.text }
    val factCount: Int get() = parts.sumOf { it.facts.size }
}

internal fun JsonObject.docs(): List<CompanyDoc> = items("docs").mapNotNull { (it as? JsonObject)?.let(::CompanyDoc) }
internal fun JsonObject.removeDoc(id: String): JsonObject = with("docs", items("docs").filter { (it as? JsonObject).str("id") != id }.toJson())

/** Adds a file's words, in place of an older copy with the same name. */
internal fun JsonObject.addDoc(id: String, name: String, state: String, text: String): JsonObject =
    with("docs", (items("docs").filter { (it as? JsonObject).str("n") != name } + buildJsonObject {
        put("id", id); put("n", name); put("s", state); put("from", "Your files")
        put("b", buildJsonArray { add(buildJsonArray { add(JsonPrimitive("text")); add(JsonPrimitive("What it says")); add(JsonPrimitive(text)); add(JsonArray(emptyList())) }) })
    }).toJson())

internal fun JsonObject.leavesOut(): Map<String, Boolean> = section("leaveOut").keys.associateWith { section("leaveOut").flag(it) }
internal fun JsonObject.setLeaveOut(id: String, on: Boolean): JsonObject = with("leaveOut", section("leaveOut").with(id, JsonPrimitive(on)))

// MARK: - Company brain

internal data class BrainFact(val raw: JsonArray) {
    val text: String get() = raw.getOrNull(0).textOrNull().orEmpty()
    val source: String get() = raw.getOrNull(1).textOrNull().orEmpty()
    val doc: String? get() = raw.getOrNull(2).textOrNull()
}

/** `[name, type, readers, facts]` */
internal data class BrainThing(val id: String, val raw: JsonArray) {
    val name: String get() = raw.getOrNull(0).textOrNull().orEmpty()
    val type: String get() = raw.getOrNull(1).textOrNull().orEmpty()
    val readers: String get() = raw.getOrNull(2).textOrNull() ?: "all"
    val facts: List<BrainFact> get() = (raw.getOrNull(3) as? JsonArray).orEmpty().mapNotNull { (it as? JsonArray)?.let(::BrainFact) }
}

/** `[from, to, label]` */
internal data class BrainLink(val from: String, val to: String, val label: String)

/** `[type, label, type]` */
internal data class TypeLink(val from: String, val label: String, val to: String)

internal data class CompanyBrain(val key: String, val raw: JsonObject) {
    val name: String get() = raw.str("name") ?: "Company brain"
    val home: String get() = raw.str("home").orEmpty()
    val types: List<String> get() = raw.section("kinds").keys.toList()
    fun fields(type: String): List<String> = raw.section("kinds").section(type).items("p").mapNotNull { it.textOrNull() }
    val things: List<BrainThing> get() = raw.section("n").mapNotNull { (id, v) -> (v as? JsonArray)?.let { BrainThing(id, it) } }
    fun thing(id: String?): BrainThing? = id?.let { (raw.section("n")[it] as? JsonArray)?.let { a -> BrainThing(id, a) } }
    val links: List<BrainLink> get() = triples("l").map { BrainLink(it.first, it.second, it.third) }
    val typeLinks: List<TypeLink> get() = triples("s").map { TypeLink(it.first, it.second, it.third) }

    private fun triples(key: String) = raw.items(key).mapNotNull { e ->
        val a = e as? JsonArray ?: return@mapNotNull null
        Triple(a.getOrNull(0).textOrNull() ?: return@mapNotNull null, a.getOrNull(1).textOrNull() ?: return@mapNotNull null, a.getOrNull(2).textOrNull().orEmpty())
    }
}

private fun strings(vararg s: String) = JsonArray(s.map { JsonPrimitive(it) })
private fun JsonArray.replace(at: Int, value: JsonElement) = JsonArray(mapIndexed { i, x -> if (i == at) value else x })

/** The first brain, the one the company writes to. */
internal fun JsonObject.brain(): CompanyBrain? = section("brains").entries.firstOrNull { it.value is JsonObject }?.let { CompanyBrain(it.key, it.value as JsonObject) }

/**
 * A thing's name outside its own brain. The pages list the first brain and 3D shows them all, so a thing opened there can be in
 * another. Two brains can each have a thing with the same id, so a shared one gets its brain's in front.
 */
internal fun JsonObject.outsideName(key: String, id: String): String =
    if (section("brains").any { (k, b) -> k != key && b is JsonObject && CompanyBrain(k, b).thing(id) != null }) "$key/$id" else id

/** The brain and the thing such a name means. */
internal fun JsonObject.findThing(name: String): Pair<CompanyBrain, BrainThing>? {
    val all = section("brains").mapNotNull { (key, b) -> (b as? JsonObject)?.let { CompanyBrain(key, it) } }
    for (b in all) if (name.startsWith("${b.key}/")) b.thing(name.removePrefix("${b.key}/"))?.let { return b to it }
    return all.firstNotNullOfOrNull { b -> b.thing(name)?.let { b to it } }
}

/** Changes the first brain, or the one called [key]. */
internal fun JsonObject.changeBrain(key: String? = null, change: (JsonObject) -> JsonObject): JsonObject {
    if (key != null) {
        val b = section("brains")[key] as? JsonObject ?: return this
        return with("brains", section("brains").with(key, change(b)))
    }
    // A record without a brain gets the empty one, so what the person adds is never dropped.
    val b = brain() ?: return with("brains", section("brains").with("main", change(blankCompany("").section("brains").section("main"))))
    return with("brains", section("brains").with(b.key, change(b.raw)))
}

private fun JsonObject.changeThing(id: String, change: (JsonArray) -> JsonArray): JsonObject {
    val was = section("n")[id] as? JsonArray ?: return this
    return with("n", section("n").with(id, change(was)))
}

private fun JsonArray.addFact(fact: JsonArray): JsonArray = replace(3, JsonArray((getOrNull(3) as? JsonArray).orEmpty().plusElement(fact)))

/** The thing called [name], made under [type] when it is new. */
private fun JsonObject.withThing(name: String, type: String): Pair<JsonObject, String> {
    val things = section("n")
    things.entries.firstOrNull { (it.value as? JsonArray)?.getOrNull(0).textOrNull().equals(name, true) }?.let { return this to it.key }
    val id = "t-${System.currentTimeMillis().toString(36)}-${things.size}"
    val kinds = section("kinds")
    val typed = if (type in kinds) this else with("kinds", kinds.with(type, buildJsonObject { put("p", strings("Name")); put("must", JsonNull) }))
    return typed.with("n", things.with(id, buildJsonArray { add(JsonPrimitive(name)); add(JsonPrimitive(type)); add(JsonPrimitive("all")); add(JsonArray(emptyList())) })) to id
}

internal fun JsonObject.addThing(name: String, type: String): Pair<JsonObject, String> {
    var id = ""
    val out = changeBrain { b -> b.withThing(name, type).also { id = it.second }.first }
    return out to id
}

internal fun JsonObject.addFact(thing: String, text: String, brain: String? = null): JsonObject = changeBrain(brain) { b -> b.changeThing(thing) { it.addFact(strings(text, "You wrote it")) } }

/** Changes one fact, keeping what it said before. */
internal fun JsonObject.editFact(thing: String, row: Int, text: String, brain: String? = null): JsonObject = changeBrain(brain) { b ->
    val facts = ((b.section("n")[thing] as? JsonArray)?.getOrNull(3) as? JsonArray) ?: return@changeBrain b
    val old = facts.getOrNull(row) as? JsonArray ?: return@changeBrain b
    val was = strings(old.getOrNull(0).textOrNull().orEmpty(), old.getOrNull(1).textOrNull().orEmpty())
    val before = b.section("before")
    b.changeThing(thing) { it.replace(3, facts.replace(row, strings(text, "You, just now"))) }
        .with("before", before.with(thing, (listOf<JsonElement>(was) + before.items(thing)).toJson()))
}

internal fun JsonObject.connect(from: String, label: String, to: String, brain: String? = null): JsonObject = changeBrain(brain) { b ->
    val link = strings(from, to, label)
    if (link in b.items("l")) b else b.with("l", b.items("l").plusElement(link).toJson())
}

internal fun JsonObject.removeThing(id: String, brain: String? = null): JsonObject = changeBrain(brain) { b ->
    b.with("n", b.section("n").with(id, null as JsonElement?))
        .with("l", b.items("l").filter { l -> (l as? JsonArray).orEmpty().take(2).none { it.textOrNull() == id } }.toJson())
}

internal fun JsonObject.addType(name: String): JsonObject = changeBrain { b ->
    if (name in b.section("kinds")) b else b.with("kinds", b.section("kinds").with(name, buildJsonObject { put("p", strings("Name")); put("must", JsonNull) }))
}

internal fun JsonObject.addTypeLink(from: String, label: String, to: String): JsonObject = changeBrain { b -> b.with("s", b.items("s").plusElement(strings(from, label, to)).toJson()) }

/** A fact found in a document or written by the person, before it is saved. */
internal data class Found(val thing: String, val type: String, val fact: String)

/** Files each fact under its thing, and ties a new thing to the company. Returns the record and each fact's thing. */
internal fun JsonObject.addFacts(list: List<Found>, doc: CompanyDoc?): Pair<JsonObject, List<String>> {
    val at = mutableListOf<String>()
    val learned = changeBrain { start ->
        var b = start
        val home = b.str("home").orEmpty()
        for (f in list) {
            val (next, id) = b.withThing(f.thing, f.type)
            b = next
            val known = CompanyBrain("", b).thing(id)?.facts.orEmpty()
            if (known.none { it.text == f.fact }) {
                val fact = if (doc != null) buildJsonArray { add(JsonPrimitive(f.fact)); add(JsonPrimitive(doc.name)); add(JsonPrimitive(doc.id)); add(JsonPrimitive(0)) } else strings(f.fact, "You wrote it")
                b = b.changeThing(id) { it.addFact(fact) }
            }
            if (id != home && CompanyBrain("", b).links.none { it.from == id || it.to == id }) b = b.with("l", b.items("l").plusElement(strings(home, id, "has")).toJson())
            at += id
        }
        b
    }
    if (doc == null) return learned to at
    val pairs = list.mapIndexed { i, f -> strings(at[i], f.fact) }
    val filed = learned.with("docs", learned.items("docs").map { d ->
        if (d !is JsonObject || d.str("id") != doc.id) d
        else d.with("b", d.items("b").mapIndexed { i, part -> if (i == 0 && part is JsonArray && part.size > 3) part.replace(3, JsonArray((part[3] as? JsonArray).orEmpty() + pairs)) else part }.toJson())
    }.toJson())
    return filed to at
}

// MARK: - Set up

internal data class OntoType(val name: String, val examples: List<String>, val fields: List<String>)

/** Set up's answers, in the web's own keys, so it opens where the person left it on any device. */
internal fun JsonObject.answer(key: String): JsonElement? = section("setup")[key]
internal fun JsonObject.setAnswer(key: String, value: JsonElement): JsonObject = with("setup", section("setup").with(key, value))
internal fun JsonObject.answerSet(key: String): Set<String> = section("setup").items(key).mapNotNull { it.textOrNull() }.toSet()
internal fun Set<String>.toAnswer(): JsonArray = JsonArray(map { JsonPrimitive(it) })

internal fun ontologyAnswer(types: List<OntoType>, links: List<TypeLink>): JsonObject = buildJsonObject {
    put("types", types.map { t -> buildJsonObject { put("name", t.name); put("examples", strings(*t.examples.toTypedArray())); put("fields", strings(*t.fields.toTypedArray())) } }.toJson())
    put("links", links.map { strings(it.from, it.label, it.to) }.toJson())
}

internal fun readOntology(o: JsonObject): Pair<List<OntoType>, List<TypeLink>> {
    val types = o.items("types").mapNotNull { e ->
        val t = e as? JsonObject ?: return@mapNotNull null
        OntoType(t.str("name") ?: return@mapNotNull null, t.items("examples").mapNotNull { it.textOrNull() }, t.items("fields").mapNotNull { it.textOrNull() })
    }
    val links = o.items("links").mapNotNull { e ->
        val a = e as? JsonArray ?: return@mapNotNull null
        TypeLink(a.getOrNull(0).textOrNull() ?: return@mapNotNull null, a.getOrNull(1).textOrNull().orEmpty(), a.getOrNull(2).textOrNull() ?: return@mapNotNull null)
    }
    return types to links
}

/**
 * Creates the company from Set up's answers, or updates it (web company-data.tsx `build`). What the person already
 * taught it stays; new types and relationships are added.
 */
internal fun JsonObject.makeCompany(name: String, kind: String, teams: List<String>, types: List<OntoType>, links: List<TypeLink>): JsonObject =
    with("name", name).with("kind", kind).with("made", JsonPrimitive(true)).with("joined", teams.map { JsonPrimitive(it) }.toJson()).changeBrain { b ->
        val kinds = LinkedHashMap<String, JsonElement>()
        types.forEach { t -> kinds[t.name] = buildJsonObject { put("p", if (t.fields.isEmpty()) strings("Name") else strings(*t.fields.toTypedArray())); put("must", JsonNull) } }
        kinds.putAll(b.section("kinds"))
        val home = b.str("home") ?: "company"
        val facts = (b.section("n")[home] as? JsonArray)?.getOrNull(3) as? JsonArray ?: JsonArray(emptyList())
        val added = links.map { strings(it.from, it.label, it.to) }.filter { it !in b.items("s") }
        b.with("name", name).with("home", home).with("kinds", JsonObject(kinds)).with("s", (b.items("s") + added).toJson())
            .with("n", b.section("n").with(home, buildJsonArray { add(JsonPrimitive(name)); add(JsonPrimitive("Company")); add(JsonPrimitive("all")); add(facts) }))
    }
