package com.allternit.feature.office.company

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryFilterMenu
import com.allternit.feature.artifacts.LibraryFilterRow
import com.allternit.feature.artifacts.LibraryFilterTitle
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive

// MARK: - Company brain

@Composable
internal fun BrainPage(ctx: CompanyContext) {
    val brain = ctx.company.brain()
    val scope = rememberCoroutineScope()
    var query by rememberSaveable { mutableStateOf("") }
    var type by rememberSaveable { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    var question by rememberSaveable { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var answer by remember { mutableStateOf<BrainAnswer?>(null) }
    var said by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    val q = query.trim()
    val things = brain?.things.orEmpty()
    val shown = things.filter { (type == null || it.type == type) && (q.isEmpty() || "${it.name} ${it.type} ${it.facts.joinToString(" ") { f -> f.text }}".contains(q, true)) }
    CompanyList("companyBrain") {
        item("ask") {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                LibraryField("Ask a question", question, "What do we charge for delivery?", "companyAsk", singleLine = false) { question = it; said = null }
                if (question.isNotBlank() && brain != null) CompanyButton(if (busy) "Looking" else "Ask", "companyAskGo", main = true, busy = busy) {
                    val text = question.trim()
                    scope.launch {
                        busy = true; said = null
                        try {
                            answer = CompanyAi.answerFrom(text, brain, ctx.company.docs(), ctx.company.leavesOut())
                            if (answer == null) said = "Nothing in the company brain answers that yet." else question = ""
                        } catch (e: CompanyProblem) { said = e.message } finally { busy = false }
                    }
                }
                said?.let { CompanyWrong(it) }
            }
        }
        answer?.let { a ->
            item("answer") {
                CompanyCard {
                    CompanyText(a.question, quiet = true)
                    CompanyText(a.answer)
                    val used = a.used.mapNotNull { brain?.thing(it) }
                    if (used.isNotEmpty()) CompanyText("How it got there", quiet = true)
                    used.forEach { t -> CompanyLine(t.name, t.facts.map { it.source }.filter { it.isNotEmpty() }.distinct().joinToString(", ").ifEmpty { t.type }, onClick = { ctx.go("thing", t.id) }) }
                }
            }
        }
        item("bar") {
            Row(Modifier.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LibrarySearchField(query, "Search the company brain", "companyBrainSearch", Modifier.weight(1f)) { query = it }
                LibraryFilterMenu(menu, { menu = it }, "Filter by type", "companyBrainType", dot = type != null) {
                    LibraryFilterTitle("Type")
                    LibraryFilterRow("All types", DesignR.drawable.ph_graph, type == null, "companyBrainType-all") { type = null }
                    brain?.types.orEmpty().filter { k -> things.any { it.type == k } }.forEach { k -> LibraryFilterRow(k, DesignR.drawable.ph_graph, type == k, "companyBrainType-$k") { type = k } }
                }
            }
        }
        item("add") { CompanyButton("Add something it should know", "companyThingAdd") { adding = true } }
        if (shown.isEmpty()) item("none") { if (things.isEmpty()) CompanyEmpty(ctx, "Your company brain is empty", "It learns from the files you add, and your bots use what it knows.", EmptyArtKind.Memory) else CompanyText("Nothing matches.", quiet = true) }
        shown.forEach { t -> item("t-${t.id}") { CompanyLine(t.name, listOfNotNull(t.type, t.facts.firstOrNull()?.text).joinToString(". "), "companyThing", onClick = { ctx.go("thing", t.id) }) { CompanyIcon(DesignR.drawable.ph_brain) } } }
        item("more") {
            CompanyTitle("More")
            CompanyLine("Ontology", "The types and relationships behind this", onClick = { ctx.go("ontology") }) { CompanyIcon(DesignR.drawable.ph_graph) }
            CompanyLine("Documents", "Where the facts come from", onClick = { ctx.go("documents") }) { CompanyIcon(DesignR.drawable.ph_file_text) }
        }
    }
    if (adding) ThingSheet(brain, onDismiss = { adding = false }) { name, kind, fact ->
        // The thing's own id, so the page that opens is the one just written to.
        val (next, id) = ctx.company.addFacts(listOf(Found(name, kind, fact)), null)
        ctx.edit { if (it == ctx.company) next else it.addFacts(listOf(Found(name, kind, fact)), null).first }
        adding = false
        id.firstOrNull()?.let { ctx.go("thing", it) }
    }
}

@Composable
private fun ThingSheet(brain: CompanyBrain?, onDismiss: () -> Unit, onAdd: (name: String, type: String, fact: String) -> Unit) {
    val types = brain?.types.orEmpty().ifEmpty { listOf("Company") }
    var name by remember { mutableStateOf("") }
    var fact by remember { mutableStateOf("") }
    var type by remember { mutableStateOf(types.first()) }
    var choosing by remember { mutableStateOf(false) }
    LibrarySheet(
        "Add to the company brain", "companyThingSheet", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction("Add", enabled = name.isNotBlank() && fact.isNotBlank(), bold = true, testTag = "companyThingSave") { onAdd(name.trim(), type, fact.trim()) },
    ) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            LibraryField("What it is about", name, "Delivery", "companyThingName") { name = it }
            CompanyLine("Type", type, "companyThingType", onClick = { choosing = true })
            LibraryField("What it should know", fact, "Free over $50, otherwise $6", "companyThingFact", singleLine = false) { fact = it }
        }
    }
    if (choosing) ChoiceSheet("Type", types.map { it to it }, type, { choosing = false }) { type = it }
}

/** The shortest way between two things, both ends included. Null when they are not connected. */
internal fun connection(links: List<BrainLink>, from: String, to: String): List<String>? {
    val came = mutableMapOf<String, String?>(from to null)
    val next = ArrayDeque(listOf(from))
    while (next.isNotEmpty()) {
        val at = next.removeFirst()
        if (at == to) return generateSequence(at) { came[it] }.toList().reversed()
        links.forEach { l -> val other = when (at) { l.from -> l.to; l.to -> l.from; else -> null }; if (other != null && other !in came) { came[other] = at; next.addLast(other) } }
    }
    return null
}

/** [at]: its name outside its own brain, as 3D and the links here use it. */
@Composable
internal fun ThingPage(ctx: CompanyContext, at: String) {
    val (brain, thing) = ctx.company.findThing(at) ?: (null to null)
    if (brain == null || thing == null) { CompanyText("This is not in the company brain any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val id = thing.id
    fun open(other: String) = ctx.go("thing", ctx.company.outsideName(brain.key, other))
    var editing by remember { mutableStateOf<Int?>(null) }
    var linking by remember { mutableStateOf(false) }
    var finding by remember { mutableStateOf(false) }
    var target by remember { mutableStateOf<String?>(null) }
    fun name(x: String) = brain.thing(x)?.name ?: "Something removed"
    val links = brain.links.filter { it.from == id || it.to == id }
    val before = brain.raw.section("before").items(id).mapNotNull { (it as? JsonArray)?.let(::BrainFact) }
    val mentioned = ctx.company.docs().filter { d -> d.text.contains(thing.name, true) && thing.facts.none { it.doc == d.id } }
    CompanyList("companyThingPage") {
        item("type") { CompanyLine("Filed under ${thing.type}", "See the types", onClick = { ctx.go("ontology") }) }
        item("know") { CompanyTitle("What we know", "Tap a fact to change it.") }
        if (thing.facts.isEmpty()) item("none") { CompanyText("Nothing yet.", quiet = true) }
        thing.facts.forEachIndexed { i, f -> item("f-$i") { CompanyLine(f.text, f.source, "companyFact", onClick = { editing = i }) } }
        item("add") { CompanyAdd("Open on Sundays", "Add a fact", "companyFactAdd") { t, clear -> ctx.edit { it.addFact(id, t, brain.key) }; clear() } }
        if (before.isNotEmpty()) { item("before") { CompanyTitle("What it said before") }; before.forEachIndexed { i, f -> item("b-$i") { CompanyLine(f.text, f.source) } } }
        item("links") { CompanyTitle("Connected to") }
        links.forEachIndexed { i, l -> item("l-$i") { val other = if (l.from == id) l.to else l.from; CompanyLine(name(other), "${name(l.from)} ${l.label} ${name(l.to)}", onClick = { open(other) }) } }
        item("connect") {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (brain.things.size > 1) {
                    CompanyButton("Connect it to something", "companyConnect") { linking = true }
                    CompanyButton("Find a connection", "companyFindConnection") { finding = true }
                }
            }
        }
        target?.let { to ->
            item("path") {
                CompanyCard {
                    val way = connection(brain.links, id, to)
                    if (way == null) CompanyText("${thing.name} and ${name(to)} are not connected yet.")
                    else {
                        CompanyText("How they connect, in ${many(way.size - 1, "step")}", quiet = true)
                        way.forEachIndexed { i, x ->
                            val l = way.getOrNull(i + 1)?.let { n -> brain.links.firstOrNull { (it.from == x && it.to == n) || (it.from == n && it.to == x) } }
                            CompanyLine(name(x), l?.let { "${name(it.from)} ${it.label} ${name(it.to)}" }, onClick = { open(x) })
                        }
                    }
                }
            }
        }
        if (mentioned.isNotEmpty()) { item("m") { CompanyTitle("Mentioned, not linked") }; mentioned.forEach { d -> item("d-${d.id}") { CompanyLine(d.name, onClick = { ctx.go("document", d.id) }) { CompanyIcon(DesignR.drawable.ph_file_text) } } } }
        item("read") {
            CompanyTitle("Who can read it")
            CompanyText(if (thing.readers == "all") "Every team" else thing.readers.split(' ').filter { it.isNotEmpty() }.joinToString(", ") { t -> ctx.catalog.team(t)?.let { ctx.teamName(it) } ?: t })
        }
        if (id != brain.home) item("remove") { CompanyButton("Remove ${thing.name}", "companyThingRemove", Modifier.padding(top = 24.dp)) { ctx.store.back(); ctx.edit { it.removeThing(id, brain.key) } } }
    }
    val fact = editing?.let { thing.facts.getOrNull(it) }
    val row = editing
    if (fact != null && row != null) LibrarySheet("Change this fact", "companyFactSheet", { editing = null }, leading = LibrarySheetAction("Cancel", onClick = { editing = null })) {
        Column(Modifier.fillMaxWidth().padding(16.dp)) {
            CompanyEdit("What it should say", fact.text, "companyFactText", singleLine = false) { v -> ctx.edit { it.editFact(id, row, v, brain.key) }; editing = null; null }
            CompanyText("From ${fact.source}. What it says now is kept under What it said before.", quiet = true)
        }
    }
    val others = brain.things.filter { it.id != id }.map { it.id to it.name }
    if (finding) ChoiceSheet("Connect ${thing.name} to", others, target, { finding = false }) { target = it }
    if (linking) LinkSheet("Connect ${thing.name}", others, onDismiss = { linking = false }) { label, to -> ctx.edit { it.connect(id, label, to, brain.key) }; linking = false }
}

/** How two things, or two types, connect: the words and the other end. */
@Composable
private fun LinkSheet(title: String, others: List<Pair<String, String>>, onDismiss: () -> Unit, onAdd: (label: String, to: String) -> Unit) {
    var label by remember { mutableStateOf("") }
    var to by remember { mutableStateOf<String?>(null) }
    var choosing by remember { mutableStateOf(false) }
    val picked = to
    LibrarySheet(
        title, "companyLinkSheet", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction("Add", enabled = label.isNotBlank() && picked != null, bold = true, testTag = "companyLinkSave") { if (picked != null) onAdd(label.trim(), picked) },
    ) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            LibraryField("How they connect", label, "belongs to", "companyLinkLabel") { label = it }
            CompanyLine("To", others.firstOrNull { it.first == picked }?.second ?: "Choose one", "companyLinkTo", onClick = { choosing = true })
        }
    }
    if (choosing) ChoiceSheet("To", others, picked, { choosing = false }) { to = it }
}

@Composable
internal fun OntologyPage(ctx: CompanyContext) {
    val brain = ctx.company.brain()
    var linking by remember { mutableStateOf<String?>(null) }
    var open by rememberSaveable { mutableStateOf<String?>(null) }
    val types = brain?.types.orEmpty()
    CompanyList("companyOntology") {
        item("note") { CompanyText("The things your business deals with, and how they connect. Every bot uses these words.", quiet = true) }
        types.forEach { k ->
            item("k-$k") {
                val things = brain?.things.orEmpty().filter { it.type == k }
                CompanyLine(k, "${many(things.size, "thing")}. ${brain?.fields(k).orEmpty().joinToString(", ")}", "companyType", onClick = { open = if (open == k) null else k }) { CompanyIcon(DesignR.drawable.ph_graph) }
                if (open == k) CompanyCard {
                    brain?.typeLinks.orEmpty().filter { it.from == k || it.to == k }.forEach { CompanyText("${it.from} ${it.label} ${it.to}") }
                    things.take(20).forEach { t -> CompanyLine(t.name, t.facts.firstOrNull()?.text, onClick = { ctx.go("thing", t.id) }) }
                    CompanyButton("Add a relationship", "companyTypeLink") { linking = k }
                }
            }
        }
        item("new") { CompanyTitle("New type"); CompanyAdd("Something else you keep track of, like Vehicle", "Add the type", "companyTypeAdd") { t, clear -> ctx.edit { it.addType(t) }; clear() } }
    }
    linking?.let { from -> LinkSheet("How $from connects", types.map { it to it }, onDismiss = { linking = null }) { label, to -> ctx.edit { it.addTypeLink(from, label, to) }; linking = null } }
}

// MARK: - Documents

internal val LEAVE_OUT = listOf("bank" to "Bank and card numbers", "id" to "ID numbers", "pay" to "Salaries", "health" to "Health details")

@Composable
internal fun LeaveOutRows(ctx: CompanyContext) {
    val out = ctx.company.leavesOut()
    LEAVE_OUT.forEach { (id, label) -> CompanySwitch(label, checked = out[id] == true, testTag = "companyLeave-$id") { on -> ctx.edit { it.setLeaveOut(id, on) } } }
    CompanyLine("Passwords and keys", trailing = "Always")
    CompanyText("It takes these out by their usual pattern before a file is saved. It can miss one, so check a file with private details before you add it.", quiet = true)
}

@Composable
internal fun rememberFilePicker(ctx: CompanyContext, onNames: (List<String>) -> Unit = {}): () -> Unit {
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris -> ctx.store.addFiles(uris, onNames) }
    return { picker.launch(arrayOf("*/*")) }
}

@Composable
internal fun DocumentsPage(ctx: CompanyContext) {
    var query by rememberSaveable { mutableStateOf("") }
    val pick = rememberFilePicker(ctx)
    val q = query.trim()
    val docs = ctx.company.docs()
    val shown = docs.filter { q.isEmpty() || "${it.name} ${it.text}".contains(q, true) }
    CompanyList("companyDocuments") {
        item("add") { CompanyButton(if (ctx.store.reading) "Reading your files" else "Add files", "companyDocAdd", main = true, busy = ctx.store.reading) { pick() } }
        if (docs.isEmpty()) item("none") { CompanyEmpty(ctx, "Add your first files", "Price lists, rules, how you do things.", EmptyArtKind.Sheets) }
        else item("q") { LibrarySearchField(query, "Search documents", "companyDocSearch", Modifier.padding(top = 10.dp)) { query = it } }
        if (docs.isNotEmpty() && shown.isEmpty()) item("miss") { CompanyText("Nothing matches.", quiet = true) }
        shown.forEach { d -> item("d-${d.id}") { CompanyLine(d.name, "${d.state}. ${if (d.factCount > 0) many(d.factCount, "fact") else "No facts saved yet"}", "companyDoc", onClick = { ctx.go("document", d.id) }) { CompanyIcon(DesignR.drawable.ph_file_text) } } }
        item("reads") {
            CompanyTitle("How it reads", "The words in PDF, Word, PowerPoint, text and spreadsheet files. Pictures, sound and video are not read.")
            CompanyTitle("What it leaves out", "Applies to every new document.")
            LeaveOutRows(ctx)
        }
    }
}

@Composable
internal fun DocumentPage(ctx: CompanyContext, id: String) {
    val doc = ctx.company.docs().firstOrNull { it.id == id }
    if (doc == null) { CompanyText("This document is not here any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val scope = rememberCoroutineScope()
    val brain = ctx.company.brain()
    var found by remember { mutableStateOf<List<Found>?>(null) }
    var skip by remember { mutableStateOf(setOf<Int>()) }
    var busy by remember { mutableStateOf(false) }
    var wrong by remember { mutableStateOf<String?>(null) }
    CompanyList("companyDocumentPage") {
        item("state") { CompanyText(listOf(doc.state, doc.from).filter { it.isNotEmpty() }.joinToString(". "), quiet = true) }
        item("facts") {
            CompanyCard {
                val list = found
                when {
                    list == null -> {
                        CompanyText(if (doc.factCount > 0) "Look again for facts it has not saved." else "Find the facts in this and add them to the company brain. You check them first.")
                        CompanyText("Your own Allternit model reads it.", quiet = true)
                        CompanyButton(if (busy) "Reading it" else "Find the facts", "companyFactsFind", main = true, busy = busy, enabled = brain != null) {
                            if (brain != null) scope.launch {
                                busy = true; wrong = null
                                try { found = CompanyAi.learnFrom(doc, brain, ctx.company.leavesOut()); skip = emptySet() } catch (e: CompanyProblem) { wrong = e.message } finally { busy = false }
                            }
                        }
                    }
                    list.isEmpty() -> { CompanyText("It found no clear facts in this one."); CompanyButton("Close", "companyFactsClose") { found = null } }
                    else -> {
                        CompanyText(if (list.size == 1) "It found 1 fact" else "It found ${list.size} facts")
                        list.forEachIndexed { i, f -> CompanySwitch(f.fact, "${f.thing}, ${f.type}", i !in skip, "companyFactKeep") { on -> skip = if (on) skip - i else skip + i } }
                        val keep = list.filterIndexed { i, _ -> i !in skip }
                        CompanyButton(if (keep.size == 1) "Save 1 fact" else "Save ${keep.size} facts", "companyFactsSave", main = true, enabled = keep.isNotEmpty()) { ctx.edit { it.addFacts(keep, doc).first }; found = null }
                        CompanyButton("Don’t save any", "companyFactsDrop") { found = null }
                    }
                }
                wrong?.let { CompanyWrong(it) }
            }
        }
        doc.parts.forEachIndexed { i, p ->
            item("p-$i") { CompanyTitle(p.title.ifEmpty { "What it says" }); androidx.compose.foundation.text.selection.SelectionContainer { CompanyText(p.text) } }
            p.facts.forEachIndexed { x, (at, fact) -> item("p-$i-$x") { val t = brain?.thing(at); CompanyLine(fact, t?.name, onClick = if (t != null) { { ctx.go("thing", at) } } else null) } }
        }
        item("remove") { CompanyButton("Remove this document", "companyDocRemove", Modifier.padding(top = 24.dp)) { ctx.store.back(); ctx.edit { it.removeDoc(id) } } }
    }
}

// MARK: - Your business

@Composable
internal fun BusinessPage(ctx: CompanyContext) {
    var query by rememberSaveable { mutableStateOf("") }
    var group by rememberSaveable { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    val q = query.trim()
    val now = ctx.catalog.business(ctx.company.section("setup").str("biz"))
    val shown = ctx.catalog.businesses.filter { b -> (group == null || b.group == group) && (q.isEmpty() || "${b.name} ${b.words} ${ctx.catalog.industries.getOrNull(b.industry)?.first}".contains(q, true)) }
    CompanyList("companyBusiness") {
        if (now != null) item("now") { CompanyLine("Yours now", now.name, onClick = { ctx.go("kind", now.id) }) { CompanyIcon(DesignR.drawable.ph_storefront) } }
        item("bar") {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LibrarySearchField(query, "Search businesses", "companyBusinessSearch", Modifier.weight(1f)) { query = it }
                LibraryFilterMenu(menu, { menu = it }, "What you run", "companyBusinessGroup", dot = group != null) {
                    LibraryFilterTitle("What you run")
                    LibraryFilterRow("Everything", DesignR.drawable.ph_buildings, group == null, "companyBusinessGroup-all") { group = null }
                    BUSINESS_GROUPS.forEach { (id, label) -> LibraryFilterRow(label, DesignR.drawable.ph_buildings, group == id, "companyBusinessGroup-$id") { group = id } }
                }
            }
        }
        if (shown.isEmpty()) item("none") { CompanyText("No businesses match.", quiet = true) }
        ctx.catalog.industries.forEachIndexed { i, (name, _) ->
            val list = shown.filter { it.industry == i }
            if (list.isEmpty()) return@forEachIndexed
            item("i-$i") { CompanyTitle(name) }
            list.forEach { b -> item("b-${b.id}") { val types = remember(b.id) { ctx.catalog.ontologyOf(b).first }; CompanyLine(b.name, "${types.size} types, ${many(ctx.catalog.teamsOf(b).size, "team")}", "companyBusinessRow", onClick = { ctx.go("kind", b.id) }) { CompanyIcon(DesignR.drawable.ph_storefront) } } }
        }
    }
}

@Composable
internal fun BusinessKindPage(ctx: CompanyContext, id: String) {
    val b = ctx.catalog.business(id)
    if (b == null) { CompanyText("This kind of business is not here any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val (types, links) = remember(id) { ctx.catalog.ontologyOf(b) }
    CompanyList("companyKind") {
        item("use") {
            CompanyButton("Use ${b.name}", "companyKindUse", main = true) { ctx.edit { it.chooseBusiness(ctx.catalog, b).setAnswer("step", JsonPrimitive(0)) }; ctx.go("setup") }
            CompanyText("It opens Set up with this picked. Nothing changes until you finish there.", quiet = true)
        }
        item("t") { CompanyTitle("Types") }
        types.forEachIndexed { i, t -> item("t-$i") { CompanyLine(t.name, t.examples.joinToString(", ")) } }
        item("r") { CompanyTitle("Relationships"); links.forEach { CompanyText("${it.from} ${it.label} ${it.to}") } }
        item("teams") { CompanyTitle("Teams to start with") }
        ctx.catalog.teamsOf(b).forEach { t -> item("team-${t.id}") { CompanyLine(ctx.teamName(t), t.line) { ArtFace(t.lead, t.art) } } }
    }
}

/** A new kind of business starts Set up's answers over: its own types, every team, nothing marked as added. */
internal fun kotlinx.serialization.json.JsonObject.chooseBusiness(catalog: CompanyCatalog, b: Business): kotlinx.serialization.json.JsonObject {
    val (types, links) = catalog.ontologyOf(b)
    return setAnswer("biz", JsonPrimitive(b.id)).setAnswer("onto", ontologyAnswer(types, links)).setAnswer("off", emptySet<String>().toAnswer()).setAnswer("apps", emptySet<String>().toAnswer()).setAnswer("have", EMPTY_OBJECT)
}
