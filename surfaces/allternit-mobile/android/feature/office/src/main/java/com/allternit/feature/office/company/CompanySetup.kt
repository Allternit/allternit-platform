package com.allternit.feature.office.company

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.SlidingSegmented
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.bots.ComputerRow
import com.allternit.feature.office.OfficeFeature
import java.util.Locale
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/* Set up a company in eight steps (web SetupPage.tsx). Every answer is kept as it is given, in the web's own keys. */

private val STEPS = listOf(
    "Your business" to "Pick the closest one. It sets up your teams, ontology and company brain, and you can change all of it.",
    "Company brain" to "What your teams need to know to do good work. Add the first few now and the rest whenever you like.",
    "Ontology" to "The things your business deals with, and how they connect. Every bot uses these words.",
    "How it reads" to "It reads your files, and you check each fact before it is saved to the company brain.",
    "Your teams" to "Turn on the teams you want, whatever your business is. Leave out any bot you don’t need, or make a team of your own.",
    "Your people" to "Titles decide which questions come to whom. A person or a bot can hold any of them.",
    "Where it runs" to "Teams and the company brain are saved in your Allternit account. The work needs a computer.",
    "What bots decide" to "Choose how far each bot can go before it asks someone.",
)
@Composable
internal fun SetupPage(ctx: CompanyContext) {
    val d = ctx.draft
    val making = ctx.store.making
    if (making != null) { MakingPage(ctx, making); return }
    val list = rememberLazyListState()
    LaunchedEffect(d.step) { list.scrollToItem(0) }
    val step = d.step
    val last = step == STEPS.lastIndex
    var query by rememberSaveable { mutableStateOf("") }
    val pick = rememberFilePicker(ctx) { names -> ctx.edit { it.markFiles(d.knowledge, names) } }
    var computers by remember { mutableStateOf<List<ComputerRow>?>(null) }
    var wrong by remember { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    var asking by remember { mutableStateOf(false) }
    // The team that is open in its editor: an own team's id, or empty for a new one.
    var editing by rememberSaveable { mutableStateOf<String?>(null) }
    var find by rememberSaveable { mutableStateOf("") }
    var all by rememberSaveable { mutableStateOf(false) }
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
            0 -> business(ctx, d, query) { query = it }
            1 -> knowledge(ctx, d, pick)
            2 -> ontology(ctx, d)
            3 -> {
                item("reads") { CompanyTitle("What it reads", "The words in PDF, Word, PowerPoint, text and spreadsheet files. Pictures, sound and video are not read.") }
                choices("How closely", null, SETUP_DEPTHS, d.depth, "companySetupDepth") { id -> ctx.store.change { it.set("depth", id) } }
                item("leaves") {
                    CompanyTitle("What it leaves out")
                    LeaveOutRows(ctx)
                }
            }
            4 -> teams(ctx, d, find, { find = it }, all, { all = !all }) { editing = it }
            5 -> people(ctx, d)
            6 -> runs(ctx, d, computers, wrong) { round++ }
            else -> decides(ctx, d) { ctx.go("seat", it.id) }
        }
        item("foot") {
            Column(Modifier.padding(top = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (last) CompanyText(buildString {
                    append(if (ctx.company.flag("made")) "This updates your company. " else "This creates your company. ")
                    append("It has ${many(d.teamsOn.size, "team")} with ${many(d.botCount, "bot")}. You see every one of them before any is made. Nothing starts until you give it work.")
                }, quiet = true)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (step > 0) CompanyButton("Back", "companySetupBack") { ctx.store.change { it.go(step - 1) } }
                    CompanyButton(if (!last) "Next" else if (ctx.company.flag("made")) "Update your company" else "Create your company", "companySetupNext", Modifier.weight(1f), main = true) {
                        if (last) asking = true else ctx.store.change { it.go(step + 1) }
                    }
                }
                CompanyText("You can change all of this later.", quiet = true)
            }
        }
    }
    if (asking) CreateCompany(ctx) { asking = false }
    editing?.let { id -> OwnTeamEditor(ctx, id.ifEmpty { null }, onClose = { editing = null }) }
}

/** One of a few, each with what it means. The same words and choices as in 3D. */
private fun LazyListScope.choices(title: String, note: String?, list: List<SetupChoice>, chosen: String?, testTag: String, onPick: (String) -> Unit) {
    item("$testTag-title") { CompanyTitle(title, note) }
    list.forEach { one -> item("$testTag-${one.id}") { CompanyLine(one.name, one.note, testTag, selected = one.id == chosen, onClick = { onPick(one.id) }) } }
}

private fun LazyListScope.business(ctx: CompanyContext, d: CompanyDraft, query: String, onQuery: (String) -> Unit) {
    val catalog = ctx.catalog
    item("name") { NameField(ctx, d) }
    item("q") { LibrarySearchField(query, "Say what you do, like “I run a bakery”", "companySetupSearch", Modifier.padding(top = 14.dp)) { onQuery(it) } }
    val found = if (query.isBlank()) d.businesses else catalog.searchBusinesses(query)
    if (found.isEmpty()) item("none") { CompanyText("Nothing by that name yet. Pick the closest one and change it later.", quiet = true) }
    found.take(40).forEach { b ->
        item("b-${b.id}") {
            val types = remember(b.id) { catalog.ontologyOf(b).first.map { it.name }.filter { it != "Rule" }.take(3) }
            CompanyLine(b.name, types.joinToString(", "), "companySetupBusiness", selected = b.id == d.business.id, onClick = { if (b.id != d.business.id) ctx.store.change { it.choose(b) } }) { CompanyIcon(DesignR.drawable.ph_storefront) }
        }
    }
}

/** Kept while typing, saved a moment after the last letter. */
@Composable
private fun NameField(ctx: CompanyContext, d: CompanyDraft) {
    var name by rememberSaveable { mutableStateOf(d.name.ifEmpty { ctx.company.str("name").orEmpty() }) }
    LibraryField("Name", name, "Your company", "companySetupName") { name = it; ctx.store.change { d -> d.set("name", it) } }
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

/** [beside]: over 3D, where only what 3D may not take is typed. */
private fun LazyListScope.knowledge(ctx: CompanyContext, d: CompanyDraft, pick: () -> Unit, beside: Boolean = false) {
    val added = d.knowledge.count { it.name in d.have }
    item("sum") { CompanyText("$added of ${d.knowledge.size} added", quiet = true) }
    item("add") { CompanyButton(if (ctx.store.reading) "Reading your files" else "Add files", "companySetupFiles", main = true, busy = ctx.store.reading) { pick() } }
    if (!beside) item("apps") { CompanyLine("Connect what you use", "Opens your connections. Your bots use what you connect.", onClick = { ctx.kit.openConnections() }) { CompanyIcon(DesignR.drawable.ph_graph) } }
    d.knowledge.forEachIndexed { i, k ->
        if (i == 0) item("k1") { CompanyTitle("Start with these") }
        if (i == 4) item("k2") { CompanyTitle("When you have time") }
        item("know-$i") {
            val from = d.have.section(k.name).str("from")
            CompanyLine(k.name, if (from != null) "From $from" else "${ctx.catalog.team(k.team)?.let { ctx.teamName(it) } ?: "Your team"} needs it")
            if (from != null) CompanyButton("Not this", "companySetupUnpick") { ctx.store.change { it.set("have", it.have.with(k.name, null as JsonElement?)) } }
        }
    }
    item("keys") { CompanyText("Passwords and keys don’t go here. They are taken out of every file you add.", quiet = true) }
}

private fun LazyListScope.ontology(ctx: CompanyContext, d: CompanyDraft) {
    item("built") { CompanyText("Already built for you: ${many(d.types.size, "type")} and ${many(d.links.size, "relationship")} for ${d.business.name}. You can stop here, or make it fit better.") }
    d.types.forEachIndexed { i, t ->
        item("t-$i-${t.name}") {
            var open by remember { mutableStateOf(false) }
            CompanyLine(t.name, t.examples.joinToString(", ").ifEmpty { null }, "companySetupType", onClick = { open = !open }) { CompanyIcon(DesignR.drawable.ph_graph) }
            if (open) CompanyCard {
                CompanyText("What you record: ${t.fields.joinToString(", ").ifEmpty { "Nothing yet" }}", quiet = true)
                d.links.filter { it.from == t.name || it.to == t.name }.forEach { CompanyText("${it.from} ${it.label} ${it.to}") }
                CompanyButton("Leave out ${t.name}", "companySetupTypeRemove") { ctx.store.change { now -> now.setTypes(now.types.map { it.name }.toSet() - t.name) } }
            }
        }
    }
    val out = d.choices.filter { !it.on }
    if (out.isNotEmpty()) item("out") { CompanyTitle("Left out") }
    out.forEach { t -> item("out-${t.id}") { CompanyLine(t.type.name, testTag = "companySetupTypeBack", trailing = "Add", onClick = { ctx.store.change { now -> now.setTypes(now.types.map { it.name }.toSet() + t.type.name) } }) { CompanyIcon(DesignR.drawable.ph_graph) } } }
    item("reads") { CompanyTitle("It reads like this", "Change the words between two types.") }
    d.links.forEachIndexed { i, l ->
        item("l-$i-${l.from}-${l.to}") { CompanyEdit("${l.from} to ${l.to}", l.label, "companySetupLink") { v -> ctx.store.change { it.relabel(i, v) }; null } }
    }
    item("new") {
        CompanyAdd("Something else you keep track of, like Vehicle", "Add it", "companySetupTypeAdd") { n, clear ->
            ctx.store.change { it.addType(n) }
            clear()
        }
    }
}

/** Your own teams, the ones this kind of business starts with, then every other one. [onEdit] gets an own team's id, or nothing for a new one. */
private fun LazyListScope.teams(ctx: CompanyContext, d: CompanyDraft, find: String, onFind: (String) -> Unit, all: Boolean, onAll: () -> Unit, onEdit: (String) -> Unit) {
    val own = d.teams.filter { it.from == TeamFrom.Own }
    val kind = d.teams.filter { it.from == TeamFrom.Kind }
    val more = d.teams.filter { it.from == TeamFrom.More }
    item("own") { CompanyTitle("Your own teams", if (own.isEmpty()) "For work the built-in teams don’t cover." else null) }
    own.forEach { t -> item("team-${t.team.id}") { TeamCard(ctx, d, t, onEdit) } }
    item("own-new") { CompanyButton("Make your own team", "companyOwnTeamNew") { onEdit("") } }
    if (kind.isNotEmpty()) item("kind") { CompanyTitle("For your kind of business") }
    kind.forEach { t -> item("team-${t.team.id}") { TeamCard(ctx, d, t, onEdit) } }
    if (more.isEmpty()) return
    item("more") {
        CompanyTitle("More teams")
        LibrarySearchField(find, "Find a team, like sales or stock", "companySetupTeamFind") { onFind(it) }
    }
    val f = find.trim()
    // One that is on is always shown, so it can be turned off.
    val shown = when {
        f.isNotEmpty() -> more.filter { (t) -> "${ctx.teamName(t)} ${t.line} ${t.goal} ${t.lead} ${t.bots.joinToString(" ") { it.first }} ${t.jobs.joinToString(" ")}".contains(f, true) }
        all -> more
        else -> more.filter { it.on }
    }
    shown.forEach { t -> item("team-${t.team.id}") { TeamCard(ctx, d, t, onEdit) } }
    if (f.isNotEmpty() && shown.isEmpty()) item("more-none") { CompanyText("No team by that name. You can make your own.", quiet = true) }
    val hidden = more.count { !it.on }
    if (f.isEmpty() && hidden > 0) item("more-all") { CompanyButton(if (all) "Show fewer teams" else "Show all $hidden more teams", "companySetupTeamAll", Modifier.padding(top = 8.dp)) { onAll() } }
}

/** One team in Set up: whether it is on, and which of its bots come along. */
@Composable
private fun TeamCard(ctx: CompanyContext, d: CompanyDraft, choice: TeamChoice, onEdit: (String) -> Unit) {
    val t = choice.team
    var open by rememberSaveable { mutableStateOf(false) }
    val places = placesOf(t, ctx.company::nameOf)
    val helpers = places.count { !it.lead && placeKey(t.id, it.key) !in d.off }
    CompanyCard {
        CompanySwitch(ctx.teamName(t), listOf(ledBy(ctx.leadName(t), helpers), t.goal).filter { it.isNotEmpty() }.joinToString(". "), choice.on, "companySetupTeam", leading = { TeamFace(ctx, t, 40.dp) }) { on -> ctx.store.change { it.turn(t.id, on) } }
        if (choice.on || t.own != null) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (choice.on) CompanyButton(if (open) "Hide its bots" else "See its bots", "companySetupTeamOpen") { open = !open }
            if (t.own != null) CompanyButton("Edit this team", "companyOwnTeamEdit") { onEdit(t.id) }
        }
        if (open && choice.on) {
            if (t.own == null) {
                CompanyEdit("Team name", ctx.teamName(t), "companySetupTeamName") { v -> ctx.edit { it.setName("team:${t.id}", v) }; null }
                // A lead that exists is renamed on its own page, so the bot and this name never differ.
                if (ctx.company.crew(t.id)["lead"] == null) CompanyEdit("Lead’s name", ctx.leadName(t), "companySetupLeadName") { v -> if (cantReach(v)) CANT_REACH else { ctx.edit { it.setName("bot:${t.lead}", v) }; null } }
            }
            places.forEach { p ->
                val mine = t.own?.bots?.firstOrNull { it.id == p.key }
                if (!p.lead) CompanySwitch(p.name, mine?.job, checked = placeKey(t.id, p.key) !in d.off, testTag = "companySetupBot", leading = { PlaceFace(ctx, p.name, p.art, mine?.use, 30.dp) }) { ctx.store.change { it.flip(t.id, p.key) } }
                // The lead of a built-in team is in the line above and in its name field.
                else if (mine != null) CompanyLine(p.name, mine.job, "companySetupLead", trailing = "Leads") { PlaceFace(ctx, p.name, p.art, mine.use, 30.dp) }
            }
        }
    }
}

private fun LazyListScope.people(ctx: CompanyContext, d: CompanyDraft) {
    choices("How many of you", null, SETUP_SIZES, d.size, "companySetupSize") { id -> ctx.store.change { it.set("size", id) } }
    item("add") { AddPerson(ctx) {} }
    val held = ctx.seats.filter { s -> d.size == "big" || s.id.startsWith("seat-") || s.holder?.you == true || (d.size == "few" && ctx.catalog.levelOf(s.title) in setOf("owner", "mgr", "staff")) }
    listOf(Triple("Runs it", "Everything", setOf("owner", "board", "exec")), Triple("Managers", "Give work to their team and its bots", setOf("mgr")), Triple("Doing the work", "See their own team", setOf("staff", "out"))).forEach { (label, note, levels) ->
        val list = held.filter { ctx.catalog.levelOf(it.title) in levels }
        if (list.isEmpty()) return@forEach
        item("h-$label") { CompanyTitle(label, note) }
        list.forEach { s -> item("s-${s.id}") { CompanyLine(who(s.holder), if (s.holder?.isBot == true) "${s.title}, bot" else s.title, "companySetupSeat", onClick = { ctx.go("seat", s.id) }) { HolderFace(ctx, s.holder) } } }
    }
}

private fun LazyListScope.runs(ctx: CompanyContext, d: CompanyDraft, computers: List<ComputerRow>?, wrong: String?, retry: () -> Unit) {
    choices("Where it runs", "Your choice is saved with your set up. The work starts on the computer you pick in Computers.", d.places, d.place, "companySetupPlace") { id -> ctx.store.change { it.set("place", id) } }
    item("t") { CompanyTitle("Your computers") }
    computerRows(computers, wrong, retry)
    ctx.kit.openComputers?.let { open -> item("open") { CompanyButton("Open Computers", "companySetupComputers") { open() } } }
    item("brain") {
        val model = OfficeFeature.selectedModel().first?.takeIf { '/' in it && !it.startsWith("ondevice/") }
        CompanyTitle("Who does the thinking")
        CompanyText(if (model != null) "New bots use ${model.substringAfter('/')}, the model picked in your chat." else "No model is picked in your chat, so each new bot asks for one the first time you give it work.")
    }
}

/** [open]: the seat whose rule is shown in the list itself. */
private fun LazyListScope.decides(ctx: CompanyContext, d: CompanyDraft, open: String? = null, onSeat: (Seat) -> Unit) {
    val held = ctx.seats.filter { it.holder?.isBot == true }
    choices("Every bot, to start with", "For a bot in a seat with no choice of its own.", SETUP_RULES, d.decide, "companySetupDecide") { id -> ctx.store.change { it.set("decide", id) } }
    item("note") { CompanyText(if (held.isEmpty()) "No bot holds a seat yet. Give one a seat in Your people, or carry on." else "Open a seat to change its rule. It is enforced once your computer confirms it.", quiet = true) }
    held.forEach { s ->
        item("s-${s.id}") { CompanyLine("${who(s.holder)}, ${s.title}", "${ruleLine(s)}. ${capShort(ctx, s.holder)}", "companySetupRule", onClick = { onSeat(s) }) { HolderFace(ctx, s.holder) } }
        if (s.id == open) seatRule(ctx, s)
    }
    if (held.isNotEmpty()) item("covers") { CapCovers(ctx) }
}

/** What was really made, part by part. The parts that failed can be tried again. */
@Composable
private fun MakingPage(ctx: CompanyContext, making: List<MakePart>) {
    val busy = making.busy()
    val failed = making.any { it.state is MakeState.Failed }
    LaunchedEffect(busy) { while (busy) { delay(5_000); ctx.bots.refreshAgents() } }
    CompanyList("companyMaking") {
        item("sum") {
            CompanyTitle(
                when { busy -> "Making your company"; !failed -> "Your company is ready"; else -> "Some parts were not made" },
                "${making.count { it.state == MakeState.Ready }} of ${making.size} parts are ready. Nothing starts until you give it work.",
            )
        }
        making.forEach { part ->
            val t = if (part.kind == MakeKind.Team) ctx.team(part.key) else null
            item("m-${part.id}") {
                val line = when (val s = part.state) {
                    MakeState.Waiting -> "Waiting its turn"
                    MakeState.Making -> if (t != null) "Making its bots" else "Checking it"
                    MakeState.Ready -> if (t != null) many(ctx.company.crew(t.id).size, "bot") else if (part.kind == MakeKind.Type) "In your company brain" else "Ready"
                    is MakeState.Failed -> s.why
                }
                CompanyLine(if (t != null) ctx.teamName(t) else part.name, line, "companyMade", onClick = if (t != null && part.state == MakeState.Ready) { { ctx.go("team", t.id) } } else null) {
                    if (t != null) TeamFace(ctx, t) else CompanyIcon(if (part.kind == MakeKind.File) DesignR.drawable.ph_file_text else DesignR.drawable.ph_graph)
                }
            }
        }
        item("foot") {
            Column(Modifier.fillMaxWidth().padding(top = 20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (busy) CompanyText("You can leave this page. It keeps going.", quiet = true)
                if (!busy && failed) CompanyButton("Try those again", "companyMakeRetry", main = true) { ctx.store.retryMaking(ctx.bots) }
                if (!busy) CompanyButton("Open your company", "companyMakeDone", main = !failed) { ctx.store.path = emptyList(); ctx.store.doneMaking() }
            }
        }
    }
}

// MARK: Set up over the 3D office

/** Set up while it is open in 3D: the company's name, and how far it is. Create is only ever pressed in the app ([CreateCompany]). */
@Composable
internal fun SetupBar(ctx: CompanyContext, onName: () -> Unit) {
    val d = ctx.draft
    val making = ctx.store.making
    Column(Modifier.fillMaxWidth().background(AllternitTheme.colors.bgPrimary).padding(horizontal = 16.dp, vertical = 4.dp).testTag("companySetupBar")) {
        if (making != null) {
            val failed = making.filter { it.state is MakeState.Failed }
            CompanyText(
                when {
                    making.allReady() -> "${ctx.company.str("name").orEmpty().ifEmpty { "Your company" }} is ready"
                    failed.isNotEmpty() && !making.busy() -> "${failed.joinToString(", ") { it.name }} could not be made"
                    else -> "Creating it. ${making.count { it.state == MakeState.Ready }} of ${making.size} parts ready"
                },
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
        } else CompanyLine(d.name.ifEmpty { "Name your company" }, "Name, files, types and limits", "companySetupDetails", onClick = onName)
    }
}

private val BESIDE_TABS = listOf(0 to "Name", 1 to "Files", 2 to "Types", 7 to "Limits")

/** What 3D may not take, typed in the app: the same sections as Set up's own steps. */
@Composable
internal fun SetupSheet(ctx: CompanyContext, step: Int, onStep: (Int) -> Unit, onDismiss: () -> Unit) {
    val d = ctx.draft
    var query by rememberSaveable { mutableStateOf("") }
    var seat by rememberSaveable { mutableStateOf<String?>(null) }
    val pick = rememberFilePicker(ctx) { names -> ctx.edit { it.markFiles(d.knowledge, names) } }
    LibrarySheet("Set up", "companySetupSheet", onDismiss, trailing = LibrarySheetAction("Done", bold = true, testTag = "companySetupSheetDone", onClick = onDismiss)) {
        SlidingSegmented(BESIDE_TABS.map { it.second }, BESIDE_TABS.indexOfFirst { it.first == step }.coerceAtLeast(0), { onStep(BESIDE_TABS[it].first) }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp))
        Box(Modifier.weight(1f).fillMaxWidth()) {
            // Its own list per tab, so each one opens at its top.
            key(step) {
                CompanyList("companySetupBeside") {
                    when (step) {
                        0 -> business(ctx, d, query) { query = it }
                        1 -> knowledge(ctx, d, pick, beside = true)
                        2 -> ontology(ctx, d)
                        else -> decides(ctx, d, seat) { seat = if (seat == it.id) null else it.id }
                    }
                }
            }
            CompanyNotices(ctx.store, Modifier.align(Alignment.BottomCenter))
        }
    }
}
