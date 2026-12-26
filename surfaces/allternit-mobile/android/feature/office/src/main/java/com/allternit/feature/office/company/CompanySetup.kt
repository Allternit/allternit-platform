package com.allternit.feature.office.company

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.bots.ComputerRow
import com.allternit.feature.office.OfficeFeature
import java.util.Locale
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/* Set up a company in eight steps (web SetupPage.tsx). Every answer is kept as it is given, in the web's own keys. */

private val STEPS = listOf(
    "Your business" to "Pick the closest one. It sets up your teams, ontology and company brain, and you can change all of it.",
    "Company brain" to "What your teams need to know to do good work. Add the first few now and the rest whenever you like.",
    "Ontology" to "The things your business deals with, and how they connect. Every bot uses these words.",
    "How it reads" to "It reads your files, and you check each fact before it is saved to the company brain.",
    "Your teams" to "Each team has a lead and a few bots. Leave out any team or bot you don’t need.",
    "Your people" to "Titles decide which questions come to whom. A person or a bot can hold any of them.",
    "Where it runs" to "Teams and the company brain are saved in your Allternit account. The work needs a computer.",
    "What bots decide" to "Choose how far each bot can go before it asks someone.",
)
private val SIZES = listOf(
    Triple("me", "Just me", "Every question comes to you. Add people any time."),
    Triple("few", "A few of us", "You, managers and the people doing the work."),
    Triple("big", "A bigger company", "Adds executives, a board and outside help."),
)

/** Set up's answers as they are now, with the web's starting values. */
private class Answers(val ctx: CompanyContext) {
    private val setup: JsonObject = ctx.company.section("setup")
    val step = (setup.num("step")?.toInt() ?: 0).coerceIn(0, STEPS.lastIndex)
    val name = setup.str("name") ?: ctx.company.str("name").orEmpty()
    val business: Business = ctx.catalog.business(setup.str("biz")) ?: ctx.catalog.business("software-company") ?: ctx.catalog.businesses.first()
    private val onto = (setup["onto"] as? JsonObject)?.let { readOntology(it) } ?: ctx.catalog.ontologyOf(business)
    val types = onto.first
    val links = onto.second
    val off = ctx.company.answerSet("off")
    val size = setup.str("size") ?: "few"
    val have: JsonObject = setup.section("have")
    val teams = ctx.catalog.teamsOf(business)
    val on = teams.filter { it.id !in off }
    val knowledge = ctx.catalog.knowledgeOf(business)

    /** Every answer is written with the ones it rests on, so the web never fills in a different default. */
    fun put(key: String, value: kotlinx.serialization.json.JsonElement) = ctx.edit { it.setAnswer("biz", JsonPrimitive(business.id)).setAnswer(key, value) }
    fun putOnto(types: List<OntoType>, links: List<TypeLink>) = put("onto", ontologyAnswer(types, links))
    fun to(step: Int) = ctx.edit { c ->
        val far = maxOf(c.section("setup").num("far")?.toInt() ?: 0, step)
        c.setAnswer("biz", JsonPrimitive(business.id)).setAnswer("step", JsonPrimitive(step)).setAnswer("far", JsonPrimitive(far))
    }
    fun flip(id: String) = put("off", (if (id in off) off - id else off + id).toAnswer())
}

@Composable
internal fun SetupPage(ctx: CompanyContext) {
    val a = Answers(ctx)
    val making = ctx.store.making
    if (making != null) { MakingPage(ctx, making, a.off); return }
    val list = rememberLazyListState()
    LaunchedEffect(a.step) { list.scrollToItem(0) }
    val step = a.step
    val last = step == STEPS.lastIndex
    var query by rememberSaveable { mutableStateOf("") }
    val pick = rememberFilePicker(ctx) { names -> ctx.edit { it.markFiles(ctx.catalog.knowledgeOf(a.business), names) } }
    var computers by remember { mutableStateOf<List<ComputerRow>?>(null) }
    var wrong by remember { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(step == 6, round) {
        if (step != 6) return@LaunchedEffect
        wrong = null
        when (val r = BotsApi.listAllComputers()) { is BotsResult.Ok -> computers = r.value; is BotsResult.Failed -> wrong = plainProblem(r.message, "Your computers could not be loaded. Try again.") }
    }
    CompanyList("companySetup", list) {
        item("head") {
            CompanyText("Step ${step + 1} of ${STEPS.size}", quiet = true)
            CompanyTitle(STEPS[step].first, STEPS[step].second)
        }
        when (step) {
            0 -> business(a, query) { query = it }
            1 -> knowledge(a, pick)
            2 -> ontology(a)
            3 -> item("reads") {
                CompanyTitle("What it reads", "The words in PDF, Word, PowerPoint, text and spreadsheet files. Pictures, sound and video are not read.")
                CompanyTitle("What it leaves out")
                LeaveOutRows(ctx)
            }
            4 -> teams(a)
            5 -> people(a)
            6 -> runs(ctx, computers, wrong) { round++ }
            else -> decides(ctx)
        }
        item("foot") {
            Column(Modifier.padding(top = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (last) CompanyText(buildString {
                    append(if (ctx.company.flag("made")) "This updates your company. " else "This creates your company. ")
                    val bots = a.on.sumOf { t -> 1 + t.bots.count { "${t.id}/${it.first}" !in a.off } }
                    append("It has ${many(a.on.size, "team")} with ${many(bots, "bot")}. Bots you do not have yet are made in your account. Nothing starts until you give it work.")
                }, quiet = true)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (step > 0) CompanyButton("Back", "companySetupBack") { a.to(step - 1) }
                    CompanyButton(if (!last) "Next" else if (ctx.company.flag("made")) "Update your company" else "Create your company", "companySetupNext", Modifier.weight(1f), main = true) {
                        if (!last) a.to(step + 1)
                        else ctx.store.create(ctx.bots, a.name.trim().ifEmpty { "Your company" }, a.business.name, a.on, a.off, a.types, a.links)
                    }
                }
                CompanyText("You can change all of this later.", quiet = true)
            }
        }
    }
}

private fun LazyListScope.business(a: Answers, query: String, onQuery: (String) -> Unit) {
    val catalog = a.ctx.catalog
    item("name") { NameField(a) }
    item("q") { LibrarySearchField(query, "Say what you do, like “I run a bakery”", "companySetupSearch", Modifier.padding(top = 14.dp)) { onQuery(it) } }
    val found = if (query.isBlank()) (listOf(a.business) + POPULAR_BUSINESSES.mapNotNull { catalog.business(it) }).distinctBy { it.id } else catalog.searchBusinesses(query)
    if (found.isEmpty()) item("none") { CompanyText("Nothing by that name yet. Pick the closest one and change it later.", quiet = true) }
    found.take(40).forEach { b ->
        item("b-${b.id}") {
            val types = remember(b.id) { catalog.ontologyOf(b).first.map { it.name }.filter { it != "Rule" }.take(3) }
            CompanyLine(b.name, types.joinToString(", "), "companySetupBusiness", selected = b.id == a.business.id, onClick = { if (b.id != a.business.id) a.ctx.edit { it.chooseBusiness(catalog, b) } }) { CompanyIcon(DesignR.drawable.ph_storefront) }
        }
    }
}

/** Kept while typing, saved a moment after the last letter. */
@Composable
private fun NameField(a: Answers) {
    var name by rememberSaveable { mutableStateOf(a.name) }
    LibraryField("Name", name, "Your company", "companySetupName") { name = it; a.put("name", JsonPrimitive(it)) }
}

/** Ticks what each new file seems to hold: by its name, else the next thing still missing. */
internal fun JsonObject.markFiles(knowledge: List<Knowledge>, files: List<String>): JsonObject {
    var have = section("setup").section("have")
    for (file in files) {
        val name = file.lowercase(Locale.ROOT)
        val open = knowledge.filter { it.name !in have }
        val k = open.firstOrNull { k -> k.name.lowercase(Locale.ROOT).split(Regex("\\W+")).any { it.length > 3 && it.removeSuffix("s") in name } } ?: open.firstOrNull() ?: break
        have = have.with(k.name, buildJsonObject { put("from", file) })
    }
    return setAnswer("have", have)
}

private fun LazyListScope.knowledge(a: Answers, pick: () -> Unit) {
    val ctx = a.ctx
    val added = a.knowledge.count { it.name in a.have }
    item("sum") { CompanyText("$added of ${a.knowledge.size} added", quiet = true) }
    item("add") { CompanyButton(if (ctx.store.reading) "Reading your files" else "Add files", "companySetupFiles", main = true, busy = ctx.store.reading) { pick() } }
    item("apps") { CompanyLine("Connect what you use", "Opens your connections. Your bots use what you connect.", onClick = { ctx.kit.openConnections() }) { CompanyIcon(DesignR.drawable.ph_graph) } }
    a.knowledge.forEachIndexed { i, k ->
        if (i == 0) item("k1") { CompanyTitle("Start with these") }
        if (i == 4) item("k2") { CompanyTitle("When you have time") }
        item("know-$i") {
            val from = a.have.section(k.name).str("from")
            CompanyLine(k.name, if (from != null) "From $from" else "${ctx.catalog.team(k.team)?.let { ctx.teamName(it) } ?: "Your team"} needs it")
            if (from != null) CompanyButton("Not this", "companySetupUnpick") { a.put("have", a.have.with(k.name, null as kotlinx.serialization.json.JsonElement?)) }
        }
    }
    item("keys") { CompanyText("Passwords and keys don’t go here. They are taken out of every file you add.", quiet = true) }
}

private fun LazyListScope.ontology(a: Answers) {
    item("built") { CompanyText("Already built for you: ${many(a.types.size, "type")} and ${many(a.links.size, "relationship")} for ${a.business.name}. You can stop here, or make it fit better.") }
    a.types.forEachIndexed { i, t ->
        item("t-$i-${t.name}") {
            var open by remember { mutableStateOf(false) }
            CompanyLine(t.name, t.examples.joinToString(", ").ifEmpty { null }, "companySetupType", onClick = { open = !open }) { CompanyIcon(DesignR.drawable.ph_graph) }
            if (open) CompanyCard {
                CompanyText("What you record: ${t.fields.joinToString(", ").ifEmpty { "Nothing yet" }}", quiet = true)
                a.links.filter { it.from == t.name || it.to == t.name }.forEach { CompanyText("${it.from} ${it.label} ${it.to}") }
                CompanyButton("Remove ${t.name}", "companySetupTypeRemove") { a.putOnto(a.types.filter { it.name != t.name }, a.links.filter { it.from != t.name && it.to != t.name }) }
            }
        }
    }
    item("reads") { CompanyTitle("It reads like this", "Change the words between two types.") }
    a.links.forEachIndexed { i, l ->
        item("l-$i-${l.from}-${l.to}") { CompanyEdit("${l.from} to ${l.to}", l.label, "companySetupLink") { v -> a.putOnto(a.types, a.links.mapIndexed { x, y -> if (x == i) y.copy(label = v) else y }); null } }
    }
    item("new") {
        CompanyAdd("Something else you keep track of, like Vehicle", "Add it", "companySetupTypeAdd") { n, clear ->
            if (a.types.none { it.name.equals(n, true) }) a.putOnto(a.types + OntoType(n, emptyList(), emptyList()), a.links + TypeLink(n, "belongs to", a.types.firstOrNull()?.name ?: n))
            clear()
        }
    }
}

private fun LazyListScope.teams(a: Answers) {
    val ctx = a.ctx
    a.teams.forEach { t ->
        item("team-${t.id}") {
            var open by rememberSaveable { mutableStateOf(false) }
            val out = t.id in a.off
            val bots = t.bots.count { "${t.id}/${it.first}" !in a.off }
            CompanyCard {
                CompanySwitch(ctx.teamName(t), "${ctx.leadName(t)} leads ${many(bots, "bot")}. ${t.goal}", !out, "companySetupTeam", leading = { ArtFace(t.lead, t.art, 40.dp) }) { a.flip(t.id) }
                if (!out) CompanyButton(if (open) "Hide its bots" else "See its bots", "companySetupTeamOpen") { open = !open }
                if (open && !out) {
                    CompanyEdit("Team name", ctx.teamName(t), "companySetupTeamName") { v -> ctx.edit { it.setName("team:${t.id}", v) }; null }
                    // A lead that exists is renamed on its own page, so the bot and this name never differ.
                    if (ctx.company.crew(t.id)["lead"] == null) CompanyEdit("Lead’s name", ctx.leadName(t), "companySetupLeadName") { v -> ctx.edit { it.setName("bot:${t.lead}", v) }; null }
                    t.bots.forEach { (name, art) -> CompanySwitch(ctx.company.nameOf("bot:${t.id}/$name", name), checked = "${t.id}/$name" !in a.off, testTag = "companySetupBot", leading = { ArtFace(name, art, 30.dp) }) { a.flip("${t.id}/$name") } }
                }
            }
        }
    }
}

private fun LazyListScope.people(a: Answers) {
    val ctx = a.ctx
    SIZES.forEach { (id, name, text) -> item("size-$id") { CompanyLine(name, text, "companySetupSize", selected = a.size == id, onClick = { a.put("size", JsonPrimitive(id)) }) } }
    item("add") { AddPerson(ctx) {} }
    val held = ctx.seats.filter { s -> a.size == "big" || s.id.startsWith("seat-") || s.holder?.you == true || (a.size == "few" && ctx.catalog.levelOf(s.title) in setOf("owner", "mgr", "staff")) }
    listOf(Triple("Runs it", "Everything", setOf("owner", "board", "exec")), Triple("Managers", "Give work to their team and its bots", setOf("mgr")), Triple("Doing the work", "See their own team", setOf("staff", "out"))).forEach { (label, note, levels) ->
        val list = held.filter { ctx.catalog.levelOf(it.title) in levels }
        if (list.isEmpty()) return@forEach
        item("h-$label") { CompanyTitle(label, note) }
        list.forEach { s -> item("s-${s.id}") { CompanyLine(who(s.holder), if (s.holder?.isBot == true) "${s.title}, bot" else s.title, "companySetupSeat", onClick = { ctx.go("seat", s.id) }) { HolderFace(ctx, s.holder) } } }
    }
}

private fun LazyListScope.runs(ctx: CompanyContext, computers: List<ComputerRow>?, wrong: String?, retry: () -> Unit) {
    item("t") { CompanyTitle("Your computers") }
    computerRows(computers, wrong, retry)
    ctx.kit.openComputers?.let { open -> item("open") { CompanyButton("Open Computers", "companySetupComputers") { open() } } }
    item("brain") {
        val model = OfficeFeature.selectedModel().first?.takeIf { '/' in it && !it.startsWith("ondevice/") }
        CompanyTitle("Who does the thinking")
        CompanyText(if (model != null) "New bots use ${model.substringAfter('/')}, the model picked in your chat." else "No model is picked in your chat, so each new bot asks for one the first time you give it work.")
    }
}

private fun LazyListScope.decides(ctx: CompanyContext) {
    val held = ctx.seats.filter { it.holder?.isBot == true }
    item("note") { CompanyText(if (held.isEmpty()) "No bot holds a seat yet. Give one a seat in Your people, or carry on." else "This is your plan for each seat. It is not enforced yet: each bot follows its own settings.", quiet = true) }
    held.forEach { s ->
        item("s-${s.id}") { CompanyLine("${who(s.holder)}, ${s.title}", YES_RULES.firstOrNull { it.first == s.rule }?.second + (if (s.rule == "limit") ", ${money(s.limit ?: 200.0)}" else ""), "companySetupRule", onClick = { ctx.go("seat", s.id) }) { HolderFace(ctx, s.holder) } }
    }
}

/** What was really made, team by team. The teams that failed can be tried again. */
@Composable
private fun MakingPage(ctx: CompanyContext, making: Map<String, MakeState>, off: Set<String>) {
    val ready = making.values.count { it == MakeState.Ready }
    val waiting = making.values.any { it == MakeState.Waiting }
    val failed = making.filterValues { it is MakeState.Failed }.keys
    LaunchedEffect(waiting) { while (waiting) { delay(5_000); ctx.bots.refreshAgents() } }
    CompanyList("companyMaking") {
        item("sum") {
            CompanyTitle(
                when { waiting -> "Making your company"; failed.isEmpty() -> "Your company is ready"; else -> "Some teams were not made" },
                if (making.isEmpty()) "It has no teams yet. Add them in People and teams." else "$ready of ${making.size} teams are ready. Nothing starts until you give it work.",
            )
        }
        making.forEach { (id, state) ->
            val t = ctx.catalog.team(id) ?: return@forEach
            item("m-$id") {
                CompanyLine(ctx.teamName(t), when (state) { MakeState.Waiting -> "Making its bots"; MakeState.Ready -> many(ctx.company.crew(id).size, "bot"); is MakeState.Failed -> state.why }, "companyMade", onClick = if (state == MakeState.Ready) { { ctx.go("team", id) } } else null) { ArtFace(t.lead, t.art) }
            }
        }
        item("foot") {
            Column(Modifier.fillMaxWidth().padding(top = 20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (waiting) CompanyText("You can leave this page. It keeps going.", quiet = true)
                if (!waiting && failed.isNotEmpty()) CompanyButton("Try those again", "companyMakeRetry", main = true) { ctx.store.makeTeams(ctx.bots, ctx.catalog.teams.filter { it.id in failed }, off) }
                if (!waiting) CompanyButton("Open your company", "companyMakeDone", main = failed.isEmpty()) { ctx.store.path = emptyList(); ctx.store.doneMaking() }
            }
        }
    }
}
