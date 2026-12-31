package com.allternit.feature.office.company

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import com.allternit.core.api.FeatureFlags
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryFilterMenu
import com.allternit.feature.artifacts.LibraryFilterRow
import com.allternit.feature.artifacts.LibraryFilterTitle
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotAvatar
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotThread
import com.allternit.feature.bots.TeamMapSheet
import kotlinx.coroutines.CoroutineScope
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** The view of People and teams with what every team is doing. 3D knows it as `map`. */
internal const val RIGHT_NOW = "now"

private class PeopleView(val id: String, val label: String, val icon: Int)
private val PEOPLE_VIEWS = listOf(
    PeopleView("chart", "Chart", DesignR.drawable.ph_tree_structure), PeopleView(RIGHT_NOW, "Right now", DesignR.drawable.ph_pulse), PeopleView("teams", "Teams", DesignR.drawable.ph_users_three), PeopleView("flows", "How work moves", DesignR.drawable.ph_path),
    PeopleView("yes", "Who says yes", DesignR.drawable.ph_check), PeopleView("titles", "Titles", DesignR.drawable.ph_identification_card),
)

@Composable
internal fun PeoplePage(ctx: CompanyContext, item: String?) {
    var making by rememberSaveable { mutableStateOf(false) }
    val view = PEOPLE_VIEWS.firstOrNull { it.id == item } ?: PEOPLE_VIEWS.first()
    var query by rememberSaveable { mutableStateOf("") }
    var menu by remember { mutableStateOf(false) }
    val q = query.trim()
    CompanyList("companyPeople") {
        item("bar") {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LibrarySearchField(query, when (view.id) { RIGHT_NOW -> "Search teams and bots"; "teams", "flows" -> "Search teams"; else -> "Search people, bots and teams" }, "companyPeopleSearch", Modifier.weight(1f)) { query = it }
                LibraryFilterMenu(menu, { menu = it }, "Choose a view", "companyPeopleView", activeIcon = view.icon) {
                    LibraryFilterTitle("View")
                    PEOPLE_VIEWS.forEach { v -> LibraryFilterRow(v.label, v.icon, v.id == view.id, "companyPeopleView-${v.id}") { ctx.store.show(v.id) } }
                }
            }
        }
        when (view.id) {
            RIGHT_NOW -> rightNow(ctx, q)
            "teams" -> teams(ctx, q) { making = true }
            "flows" -> flows(ctx, q)
            "yes" -> saysYes(ctx, q)
            "titles" -> titles(ctx, q)
            else -> chart(ctx, q)
        }
    }
    if (making) OwnTeamEditor(ctx, null, onClose = { making = false }, onSaved = { ctx.go("team", it) })
}

/** The seats top down, each with how deep it sits. A loop in the record never hides a seat. */
internal fun seatTree(seats: List<Seat>): List<Pair<Seat, Int>> {
    val out = mutableListOf<Pair<Seat, Int>>()
    val seen = mutableSetOf<String>()
    val ids = seats.map { it.id }.toSet()
    fun walk(s: Seat, depth: Int) { if (!seen.add(s.id)) return; out += s to depth; seats.filter { it.boss == s.id }.forEach { walk(it, depth + 1) } }
    seats.filter { it.boss == null || it.boss !in ids }.forEach { walk(it, 0) }
    seats.forEach { walk(it, 0) }
    return out
}

private fun LazyListScope.chart(ctx: CompanyContext, q: String) {
    item("add") { AddPerson(ctx) { ctx.go("seat", it) } }
    val runs = ctx.teams.groupBy { ctx.catalog.overseerOf(ctx.company, it) }
    seatTree(ctx.seats).forEach { (s, depth) ->
        val teams = runs[s.id].orEmpty()
        if (q.isNotEmpty() && !"${s.title} ${who(s.holder)} ${teams.joinToString(" ") { ctx.teamName(it) }}".contains(q, true)) return@forEach
        item("seat-${s.id}") {
            Column(Modifier.padding(start = if (q.isEmpty()) (depth.coerceAtMost(4) * 18).dp else 0.dp)) {
                CompanyLine(who(s.holder), if (s.holder?.isBot == true) "${s.title}, bot" else s.title, "companySeat", onClick = { ctx.go("seat", s.id) }) { HolderFace(ctx, s.holder) }
                teams.forEach { t ->
                    Box(Modifier.padding(start = 18.dp)) { CompanyLine(ctx.teamName(t), teamLine(ctx, t), "companySeatTeam", onClick = { ctx.go("team", t.id) }) { TeamFace(ctx, t, 28.dp) } }
                }
            }
        }
    }
}

/** Every team with its bots and what each one does now, then the bots without a team. */
private fun LazyListScope.rightNow(ctx: CompanyContext, q: String) {
    fun match(b: BotRecord) = q.isEmpty() || "${b.displayName} ${ctx.taskOf(b)}".contains(q, true)
    val inTeams = ctx.teams.flatMap { ctx.crewOf(it.id) }.map { it.id }.toSet()
    val others = ctx.bots.bots.filter { it.id !in inTeams && match(it) }
    val teams = ctx.teams.mapNotNull { t ->
        val shown = ctx.crewOf(t.id).filter { match(it) }
        if (shown.isEmpty() && !ctx.teamName(t).contains(q, true)) null else t to shown
    }
    if (ctx.teams.isEmpty()) item("now-none") { CompanyEmpty(ctx, "No teams yet", "Your teams and their bots show up here.", EmptyArtKind.People) }
    teams.forEach { (t, shown) ->
        item("now-${t.id}") {
            CompanyCard {
                CompanyLine(ctx.teamName(t), teamLine(ctx, t), "companyNowTeam", onClick = { ctx.go("team", t.id) }) { TeamFace(ctx, t) }
                shown.forEach { b -> BotLine(ctx, b) { ctx.go("bot", "${t.id}/${b.id}") } }
            }
        }
    }
    if (others.isNotEmpty()) item("now-others") { CompanyTitle("Your other bots", "Not in a team") }
    others.forEach { b -> item("now-b-${b.id}") { BotLine(ctx, b) { ctx.go("bot", "/${b.id}") } } }
    if (q.isNotEmpty() && teams.isEmpty() && others.isEmpty()) item("now-nothing") { CompanyText("No teams or bots match.", quiet = true) }
}

internal fun teamLine(ctx: CompanyContext, t: CatalogTeam): String {
    val crew = ctx.crewOf(t.id)
    val waits = crew.count { ctx.stateOf(it) == BotState.Waiting }
    return when {
        waits > 0 -> if (waits == 1) "1 needs you" else "$waits need you"
        crew.isEmpty() -> "Its bots are not made yet"
        else -> ledBy(ctx.leadName(t), crew.count { it.id != ctx.leadOf(t)?.id })
    }
}

/** "Priya Shah, CTO" adds a person. It says where they will go before Add is pressed. */
@Composable
internal fun AddPerson(ctx: CompanyContext, onAdded: (seat: String) -> Unit) {
    var line by rememberSaveable { mutableStateOf("") }
    val got = ctx.catalog.readLine(line)
    val title = got?.second.orEmpty()
    val empty = if (title.isEmpty()) null else ctx.seats.firstOrNull { it.holder == null && it.title.equals(title, true) }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        LibraryField("Add someone", line, "Priya Shah, CTO", "companyPersonAdd") { line = it }
        CompanyText(
            when {
                got == null -> "Write a name and a title. It works out the rest."
                title.isEmpty() -> "${got.first} and what do they do? Add a comma, then a title."
                empty != null -> "${got.first} takes the empty ${empty.title} seat."
                else -> "${got.first} goes under ${SEAT_LEVELS.firstOrNull { it.first == ctx.catalog.levelOf(title) }?.second ?: "Employees"} as $title."
            }, quiet = true,
        )
        if (got != null && title.isNotEmpty()) CompanyButton("Add", "companyPersonAddGo", main = true) {
            val you = ctx.seats.any { it.holder?.you == true && it.holder?.name == got.first }
            val holder = Holder.person(got.first, you)
            val id = empty?.id ?: newSeatId(ctx.seats)
            if (empty != null) ctx.edit { it.changeSeat(id) { s -> s.with("holder", holder.raw) } }
            else ctx.edit { it.addSeat(id, title, holder, ctx.catalog.bossFor(it.seats(), title)) }
            line = ""
            onAdded(id)
        }
    }
}

internal fun newSeatId(seats: List<Seat>) = "seat-${System.currentTimeMillis().toString(36)}-${seats.size}"

private fun LazyListScope.teams(ctx: CompanyContext, q: String, onNew: () -> Unit) {
    val on = ctx.teams.map { it.id }.toSet()
    fun hit(t: CatalogTeam) = q.isEmpty() || "${ctx.teamName(t)} ${t.line} ${ctx.leadName(t)} ${t.jobs.joinToString(" ")} ${t.own?.bots.orEmpty().joinToString(" ") { it.name }}".contains(q, true)
    item("new") { CompanyButton("Make your own team", "companyOwnTeamNew", Modifier.padding(top = 8.dp)) { onNew() } }
    val mine = ctx.teams.filter { hit(it) }
    if (mine.isNotEmpty()) item("mine") { CompanyTitle("In your company") }
    mine.forEach { t -> item("m-${t.id}") { CompanyLine(ctx.teamName(t), teamLine(ctx, t), "companyTeam", onClick = { ctx.go("team", t.id) }) { TeamFace(ctx, t) } } }
    val rest = ctx.allTeams.filter { it.id !in on && hit(it) }
    val groups = listOf("own" to "Your own teams") + ctx.catalog.groups
    groups.forEach { (id, label) ->
        val list = rest.filter { it.group == id }
        if (list.isEmpty()) return@forEach
        item("grp-$id") { CompanyTitle(label, "Not added yet") }
        list.forEach { t -> item("t-${t.id}") { CompanyLine(ctx.teamName(t), t.line, "companyTeam", onClick = { ctx.go("team", t.id) }) { TeamFace(ctx, t) } } }
    }
    if (mine.isEmpty() && rest.isEmpty()) item("none") { CompanyText("No teams match.", quiet = true) }
}

private fun LazyListScope.flows(ctx: CompanyContext, q: String) {
    ctx.catalog.flows.filter { q.isEmpty() || "${it.name} ${it.line}".contains(q, true) }.forEach { f ->
        item("f-${f.id}") {
            CompanyTitle(f.name, f.line)
            CompanyCard {
                f.steps.forEachIndexed { i, s ->
                    val t = ctx.catalog.team(s.team)
                    CompanyLine("${i + 1}. ${t?.let { ctx.teamName(it) } ?: s.team}", if (s.asks) "${s.does}. Asks first" else s.does, onClick = t?.let { { ctx.go("team", it.id) } })
                }
            }
        }
    }
}

private fun LazyListScope.saysYes(ctx: CompanyContext, q: String) {
    item("note") { CompanyText("Who answers what on your chart. Each bot’s rule is enforced once your computer confirms it, and what it holds back comes to you.", quiet = true) }
    val seats = ctx.seats
    SEAT_QUESTIONS.filter { q.isEmpty() || it.first.contains(q, true) }.forEach { (label, steps) ->
        item("y-$label") {
            val found = steps.map { (seat, limit) -> decider(seats, seat, limit) }
            // Two steps that end with the same seat are one.
            val merged = found.filterIndexed { i, s -> found.getOrNull(i + 1)?.first?.id != s.first?.id }
            CompanyTitle(label)
            merged.forEach { (seat, limit) ->
                if (seat != null) CompanyLine("${who(seat.holder)}, ${seat.title}", if (merged.size > 1) (if (limit != null) "Up to ${money(limit.toDouble())}" else "Anything above") else null, "companyYes", onClick = { ctx.go("seat", seat.id) }) { HolderFace(ctx, seat.holder, 28.dp) }
            }
        }
    }
    val left = ctx.store.capsLeftBehind()
    if (left.isNotEmpty() && q.isEmpty()) item("left") { CompanyTitle("Bots that left their seat", "Your computer still holds each one to the seat’s rule until you remove it.") }
    if (q.isEmpty()) left.forEach { (bot, cap) ->
        item("left-$bot") {
            val state = ctx.store.capState(bot)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                CompanyLine(ctx.bots.bot(bot)?.displayName ?: "A bot that is not here any more", cap.words)
                if (state is CapState.Trouble) CompanyWrong(state.why.text)
                CompanyButton(if (state == CapState.Saving) "Removing its rule" else "Remove its rule", "companyCapRemove", busy = state == CapState.Saving) { ctx.store.syncCap(bot, CapPart.all) }
            }
        }
    }
    if (q.isEmpty()) item("covers") { CapCovers(ctx) }
}

private fun LazyListScope.titles(ctx: CompanyContext, q: String) {
    SEAT_LEVELS.forEach { (level, label) ->
        val list = ctx.catalog.titles.filter { it.level == level && (q.isEmpty() || "${it.name} ${it.long} ${it.does}".contains(q, true)) }
        if (list.isEmpty()) return@forEach
        item("l-$level") { CompanyTitle(label) }
        list.forEach { t ->
            item("title-${t.name}") {
                val seat = ctx.seats.firstOrNull { it.title == t.name }
                CompanyLine(t.name, t.long.ifEmpty { t.does }, "companyTitle", trailing = seat?.let { who(it.holder) } ?: "Add", onClick = {
                    if (seat != null) ctx.go("seat", seat.id)
                    else { val id = newSeatId(ctx.seats); ctx.edit { it.addSeat(id, t.name, null, ctx.catalog.bossFor(it.seats(), t.name)) }; ctx.go("seat", id) }
                })
            }
        }
    }
}

// MARK: - One seat

/** "$1,200" as a number. Null when it is not an amount. */
private fun dollars(text: String): Double? = text.replace(",", "").removePrefix("$").trim().toDoubleOrNull()?.takeIf { it >= 0 && it < 1e10 }

/** What a bot in a seat decides: the rule, its amounts, and whether the computer has it. For the seat's page and for Set up over 3D. */
internal fun LazyListScope.seatRule(ctx: CompanyContext, seat: Seat) {
    val bot = ctx.botIn(seat.holder)
    /** The person's own change to [parts] of the rule: saved in the company, then put on the computer. */
    fun decide(parts: Set<CapPart>, change: (JsonObject) -> JsonObject) {
        ctx.edit { c ->
            c.changeSeat(seat.id) { s ->
                val held = s.child("holder")
                val tied = if (bot != null && held != null && Holder(held).botId == null) s.with("holder", held.with("botId", bot)) else s
                change(tied)
            }
        }
        ctx.store.syncCap(bot, parts)
    }
    item("rule-${seat.id}") { CompanyTitle("What it decides", "The tighter of this and the bot’s own settings counts.") }
    YES_RULES.forEach { (rule, name, text) ->
        item("rule-$rule-${seat.id}") { CompanyLine(name, text, "companyRule-$rule", selected = seat.rule == rule, onClick = {
            if (seat.raw.str("yes") != rule) decide(setOf(CapPart.Mode)) { s -> s.with("yes", rule) }
        }) }
    }
    if (seat.rule == "limit") item("limit-${seat.id}") {
        CompanyEdit("Each time, up to, in dollars", plainNumber(seat.limit ?: 0.0).content, "companySeatLimit") { v ->
            val n = dollars(v)
            if (n == null) "Write the amount as a number." else { decide(setOf(CapPart.Item)) { s -> s.with("limit", plainNumber(n)) }; null }
        }
        if ((seat.limit ?: 0.0) == 0.0) CompanyText("The limit is $0, so it asks for everything. Write an amount to let it spend.", quiet = true)
        val day = seat.limitDay
        CompanyEdit("Each day, up to, in dollars", day?.let { plainNumber(it).content }.orEmpty(), "companySeatLimitDay") { v ->
            val n = dollars(v)
            if (n == null) "Write the amount as a number." else { decide(setOf(CapPart.Day)) { s -> s.with("limitDay", plainNumber(n)) }; null }
        }
        if (day == null) CompanyText("No daily amount is set.", quiet = true)
        else CompanyButton("Remove the daily amount", "companySeatLimitDayRemove") { decide(setOf(CapPart.Day)) { s -> s.with("limitDay", null as JsonElement?) } }
    }
    item("cap-${seat.id}") { CapStatus(ctx, seat, bot) { decide(CapPart.all) { it } } }
}

@Composable
internal fun SeatPage(ctx: CompanyContext, id: String) {
    val seat = ctx.seats.firstOrNull { it.id == id }
    if (seat == null) { CompanyText("This seat is not here any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val holder = seat.holder
    val scope = rememberCoroutineScope()
    var picking by remember { mutableStateOf(false) }
    var choose by remember { mutableStateOf<String?>(null) }
    val runs = ctx.teams.filter { ctx.catalog.overseerOf(ctx.company, it) == id }
    val under = ctx.seats.filter { it.boss == id }
    val bot = ctx.botIn(holder)
    fun put(h: Holder?) {
        // A bot that gets a seat after Create follows the answer from Set up.
        val rule = if (h?.isBot == true) ctx.company.startingRule(seat) else null
        ctx.edit { it.changeSeat(id) { s -> (if (rule == null) s else s.with("yes", rule)).with("holder", h?.raw ?: JsonNull) } }
        ctx.store.syncCap(h?.botId, emptySet())
    }
    CompanyList("companySeatPage") {
        item("who") {
            CompanyLine(who(holder), if (holder?.isBot == true) "Bot. ${holder.job}" else ctx.catalog.findTitle(seat.title)?.does) { HolderFace(ctx, holder, 48.dp) }
            if (holder?.you != true) CompanyButton(if (holder == null) "Choose who holds it" else "Change who holds it", "companySeatPick", main = holder == null) { picking = true }
        }
        item("fields") {
            if (holder != null) CompanyEdit(if (holder.isBot) "Bot’s name" else "Name", holder.name, "companySeatName") { v ->
                // A bot of a team of your own has its name in the team, so the team, its bot and the seat change together.
                val place = if (holder.isBot) ctx.company.ownPlaceOf(holder.botId, holder.name) else null
                if (holder.isBot && cantReach(v)) CANT_REACH
                else if (place != null) ctx.renameOwn(scope, place.first, place.second.id, v)
                else if (ctx.company.renameHolder(holder, v) == null) "Someone here already has that name."
                else { ctx.edit { it.renameHolder(holder, v) ?: it }; null }
            }
            CompanyEdit("Title", seat.title, "companySeatTitle") { v -> ctx.edit { it.changeSeat(id) { s -> s.with("title", ctx.catalog.findTitle(v)?.name ?: v) } }; null }
            val boss = ctx.seats.firstOrNull { it.id == seat.boss }
            CompanyLine("Reports to", boss?.let { "${it.title}, ${who(it.holder)}" } ?: "Nobody", "companySeatBoss", onClick = { choose = "boss" })
        }
        if (holder?.isBot == true) {
            seatRule(ctx, seat)
            item("covers") { CapCovers(ctx) }
            if (bot != null && ctx.bots.bot(bot) != null) item("access") { AccessLine(bot) }
        }
        item("runs") { CompanyTitle("Teams it oversees") }
        runs.forEach { t -> item("r-${t.id}") { CompanyLine(ctx.teamName(t), teamLine(ctx, t), onClick = { ctx.go("team", t.id) }) { TeamFace(ctx, t) } } }
        if (ctx.teams.size > runs.size) item("give") { CompanyButton(if (runs.isEmpty()) "Give it a team" else "Give it another team", "companySeatTeamAdd") { choose = "team" } }
        else if (runs.isEmpty()) item("noteams") { CompanyText("No teams yet.", quiet = true) }
        item("under") { CompanyTitle("Who reports here") }
        if (under.isEmpty()) item("nobody") { CompanyText("Nobody reports to this seat yet.", quiet = true) }
        under.forEach { s -> item("u-${s.id}") { CompanyLine("${who(s.holder)}, ${s.title}", onClick = { ctx.go("seat", s.id) }) { HolderFace(ctx, s.holder, 30.dp) } } }
        if (holder?.you != true) item("remove") {
            Column(Modifier.padding(top = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (holder != null) CompanyButton("Empty this seat", "companySeatEmpty") { put(null) }
                if (bot != null && ctx.store.caps?.rows?.containsKey(bot) == true) CompanyText("${who(holder)} keeps its rule on your computer until you remove it in Who says yes.", quiet = true)
                CompanyButton("Remove this seat", "companySeatRemove") { ctx.store.back(); ctx.edit { it.removeSeat(id) } }
                if (under.isNotEmpty()) CompanyText(if (under.size == 1) "The one under it moves up." else "The ${under.size} under it move up.", quiet = true)
            }
        }
    }
    if (picking) HolderSheet(ctx, onDismiss = { picking = false }) { put(it); picking = false }
    if (choose == "boss") {
        val below = seatsUnder(ctx.seats, id)
        ChoiceSheet("Who it reports to", listOf("" to "Nobody") + ctx.seats.filter { it.id != id && it.id !in below }.map { it.id to "${it.title}, ${who(it.holder)}" }, seat.boss.orEmpty(), { choose = null }) { v ->
            ctx.edit { it.changeSeat(id) { s -> s.with("boss", if (v.isEmpty()) JsonNull else JsonPrimitive(v)) } }
        }
    }
    if (choose == "team") ChoiceSheet("Give it a team", ctx.teams.filter { it !in runs }.map { it.id to ctx.teamName(it) }, null, { choose = null }) { t -> ctx.edit { it.setOverseer(t, id) } }
}

// MARK: - A seat's rule on the computer

/** The rule in a few words, with its amounts. */
internal fun ruleLine(s: Seat): String {
    if (s.rule.isEmpty()) return "No rule yet"
    val name = YES_RULES.firstOrNull { it.first == s.rule }?.second ?: "Ask first"
    if (s.rule != "limit") return name
    return "$name, ${money(s.limit ?: 0.0)} each time" + (s.limitDay?.let { ", ${money(it)} a day" } ?: "")
}

/** The real bot in a seat. One from before seats kept it is found by its name, when only one bot here has that name. */
internal fun CompanyContext.botIn(holder: Holder?): String? =
    if (holder?.isBot != true) null else holder.botId ?: bots.bots.filter { it.displayName.equals(holder.name, true) }.singleOrNull()?.id

internal fun capShort(ctx: CompanyContext, holder: Holder?): String {
    val bot = ctx.botIn(holder) ?: return "Not tied to one of your bots"
    if (holder?.botId == null) return "Not on your computer yet"
    val state = ctx.store.capState(bot)
    return when (state) {
        CapState.Checking -> "Checking your computer"
        CapState.Saving -> "Saving to your computer"
        is CapState.Applied -> if (state.cap == SeatCap.NONE) "No seat rule on your computer" else "Enforced by your computer"
        is CapState.Stricter -> "Your computer is stricter"
        is CapState.Different -> "Not on your computer yet"
        is CapState.Trouble -> "Not confirmed by your computer"
    }
}

/** Where a seat's rule stands on the computer. It says enforced only when the computer confirmed it. */
@Composable
private fun CapStatus(ctx: CompanyContext, seat: Seat, bot: String?, use: () -> Unit) {
    Column(Modifier.fillMaxWidth().testTag("companySeatCap"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (bot == null) CompanyWrong("This isn’t tied to one of your bots, so nothing enforces it. Choose who holds the seat again.")
        else if (seat.rule.isEmpty() && (seat.holder?.botId == null || ctx.store.capState(bot) == CapState.Applied(SeatCap.NONE, 0L)))
            CompanyText("No rule yet. The bot follows its own settings until you pick one.", quiet = true)
        else if (seat.holder?.botId == null) {
            // A seat from before the record kept which bot it is: nothing was ever sent for it.
            CompanyWrong("Your computer does not have this rule yet.")
            CompanyButton("Use this seat’s rule", "companySeatCapUse", onClick = use)
        } else when (val s = ctx.store.capState(bot)) {
            CapState.Checking -> CompanyText("Checking your computer", quiet = true)
            CapState.Saving -> CompanyText("Saving to your computer", quiet = true)
            is CapState.Applied -> {
                CompanyText(
                    when (s.cap.mode) {
                        CapMode.None -> "Your computer has no seat rule for this bot. It follows its own settings."
                        CapMode.Ask -> "Enforced by your computer: ${s.cap.words}."
                        CapMode.Limit -> "Enforced by your computer: ${s.cap.words}. ${money(s.spentToday / 100.0)} spent today."
                    }, quiet = true,
                )
                if (s.cap != SeatCap.of(seat)) CompanyText("This bot holds another seat with a stricter rule, so that one counts.", quiet = true)
            }
            is CapState.Stricter -> {
                CompanyWrong("Your computer is stricter: ${s.has.words}. It stays that way until you change it.")
                CompanyButton("Use this seat’s rule", "companySeatCapUse", onClick = use)
            }
            is CapState.Different -> {
                CompanyWrong("Your computer does not have this rule. It has: ${s.has.words}.")
                CompanyButton("Use this seat’s rule", "companySeatCapUse", onClick = use)
            }
            is CapState.Trouble -> {
                CompanyWrong(s.why.text)
                if (s.why == CapTrouble.SignIn) CompanyButton("Sign in", "companySeatCapSignIn") { ctx.kit.openSignIn() }
                if (s.why == CapTrouble.Changed) {
                    CompanyText("It has: ${(ctx.store.caps?.rows?.get(bot)?.cap ?: SeatCap.NONE).words}.", quiet = true)
                    CompanyButton("Use this seat’s rule", "companySeatCapUse", onClick = use)
                } else CompanyButton("Try again", "companySeatCapRetry") { ctx.store.retryCap(bot) }
            }
        }
    }
}

/** What a seat's rule covers, and what it does not. */
@Composable
internal fun CapCovers(ctx: CompanyContext) {
    val apps = ctx.store.caps?.moneyApps?.map { a -> a.replaceFirstChar { it.uppercase() } }
    Column(Modifier.fillMaxWidth()) {
        CompanyTitle("What this covers")
        CompanyText("Ask first covers messages, calls, email, connected apps, and commands and file edits in bot chats.", quiet = true)
        CompanyText(
            when {
                apps == null -> "A limit works only for apps whose amounts your computer can read. Everything else asks you first."
                apps.isEmpty() -> "Your computer can’t read amounts in any app yet, so with a limit everything asks you first."
                else -> "A limit works only in ${apps.joinToString(", ")}. Everything else asks you first."
            }, quiet = true,
        )
        CompanyText("Browser payments and workflow steps are not covered.", quiet = true)
    }
}

/** Renames a bot in a team of your own. Says why it can't have the name, or null once the change is on its way. */
internal fun CompanyContext.renameOwn(scope: CoroutineScope, team: OwnTeam, bot: String, to: String): String? {
    if (to.length > Most.NAME) return "A name can have ${Most.NAME} letters."
    val next = tidyOwn(team.renamed(bot, to))
    wrongIn(next, own).firstOrNull()?.let { return it.why }
    scope.attempt(store) { store.saveOwnTeam(bots, next) }
    return null
}

/** A short list to pick one from. It closes on a pick. */
@Composable
internal fun ChoiceSheet(title: String, options: List<Pair<String, String>>, chosen: String?, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    LibrarySheet(title, "companyChoice", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss)) {
        LazyColumn(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            options.forEach { (id, label) -> item("o-$id") { CompanyLine(label, testTag = "companyChoiceRow", selected = id == chosen, onClick = { onPick(id); onDismiss() }) } }
        }
    }
}

/** A person by name, one of the account's bots, or one from the catalog that is made with its team. */
@Composable
internal fun HolderSheet(ctx: CompanyContext, onDismiss: () -> Unit, onPick: (Holder) -> Unit) {
    var find by remember { mutableStateOf("") }
    val f = find.trim()
    val mine = ctx.bots.bots.map { b -> Holder.bot(b.displayName, b.tagline, lookOf(b.displayName), b.id) }
    fun hit(h: Holder) = f.isEmpty() || "${h.name} ${h.job}".contains(f, true)
    LibrarySheet("Who takes this seat?", "companyHolder", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss)) {
        LazyColumn(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            item("find") { LibrarySearchField(find, "Type a person’s name, or find a bot", "companyHolderSearch") { find = it } }
            if (f.isNotEmpty()) item("person") {
                val you = ctx.seats.firstOrNull { it.holder?.you == true }?.holder?.name == f
                CompanyLine("Add $f as a person", testTag = "companyHolderPerson", onClick = { onPick(Holder.person(f, you)) }) { HolderFace(ctx, Holder.person(f)) }
            }
            item("bots") { CompanyTitle("Your bots") }
            if (mine.none { hit(it) }) item("none") { CompanyText(if (mine.isEmpty()) "You have no bots yet. Add a team and make its bots first." else "No bot with that name.", quiet = true) }
            mine.filter { hit(it) }.forEachIndexed { i, h -> item("b-$i") { CompanyLine(h.name, h.job, "companyHolderBot", onClick = { onPick(h) }) { HolderFace(ctx, h) } } }
        }
    }
}

// MARK: - One team

private val JOB_COLUMNS = listOf("Needs you", "Working", "Up next", "Done")
/** [asked]: the jobs whose question is still open. They wait for you, whatever they last said. */
private fun jobColumn(t: BotThread, asked: Set<String>): String = when { t.waitingOnYou || t.id in asked -> "Needs you"; t.group == "working" -> "Working"; t.group == "resolved" -> "Done"; else -> "Up next" }

@Composable
internal fun TeamPage(ctx: CompanyContext, id: String) {
    val team = ctx.team(id)
    if (team == null) { CompanyText("This team is not here any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val scope = rememberCoroutineScope()
    val company = ctx.company
    val own = team.own
    val joined = ctx.teams.any { it.id == id }
    val crew = ctx.crewOf(id)
    val lead = ctx.leadOf(team)
    val leadName = ctx.leadName(team)
    val missing = if (joined) ctx.missing(id) else emptyList()
    val rules = company.rules(team)
    val jobs = crew.flatMap { ctx.jobsOf(it.id) }.sortedByDescending { it.lastActivityAt }
    val asked = ctx.askedJobs()
    var making by remember { mutableStateOf(false) }
    var asking by remember { mutableStateOf(false) }
    var editing by rememberSaveable { mutableStateOf(false) }
    var starting by remember { mutableStateOf(false) }
    var job by rememberSaveable { mutableStateOf("") }
    var jobBot by rememberSaveable { mutableStateOf<String?>(null) }
    var choose by remember { mutableStateOf<String?>(null) }
    // One layout for every team page: the work by stage, or by bot.
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("allternit_office", android.content.Context.MODE_PRIVATE) }
    var byBot by remember { mutableStateOf(prefs.getString("team_layout", "list") == "bots") }
    // Without a lead nobody is picked for you.
    val doer = crew.firstOrNull { it.id == jobBot } ?: lead

    CompanyList("companyTeamPage") {
        item("lead") {
            CompanyLine(if (leadName.isEmpty()) "Nobody leads it" else "$leadName leads it", team.line) { if (lead != null) BotAvatar(lead, 48.dp, working = ctx.stateOf(lead) == BotState.Working) else TeamFace(ctx, team, 48.dp) }
            if (team.goal.isNotEmpty()) CompanyText("Goal: ${team.goal}", quiet = true)
            if (own != null) CompanyButton("Edit team", "companyOwnTeamEdit", Modifier.padding(top = 4.dp)) { editing = true }
        }
        if (!joined) item("join") { CompanyButton("Add to company", "companyTeamJoin", main = true) { ctx.edit { it.toggleTeam(id, ctx.catalog) } } }
        else if (missing.isNotEmpty()) item("make") {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (crew.isEmpty()) CompanyText("This team has no bots yet. You see each one before it is made.", quiet = true)
                else {
                    CompanyTitle("Still to be made")
                    missing.forEach { p -> CompanyLine(p.name, testTag = "companyTeamMissing") { PlaceFace(ctx, p.name, p.art, p.use, 30.dp) } }
                }
                CompanyButton(
                    if (making) "Making" else if (crew.isEmpty()) "Make its bots" else if (missing.size == 1) "Make this bot" else "Make these ${missing.size} bots",
                    "companyTeamMake", main = crew.isEmpty(), busy = making,
                ) { asking = true }
            }
        }
        if (crew.isNotEmpty()) item("job") {
            CompanyTitle("Give it a job")
            LibraryField("", job, team.jobs.firstOrNull() ?: "What needs doing", "companyJobText", singleLine = false) { job = it }
            CompanyLine("Who does it", if (doer == null) "Pick a bot" else if (doer.id == lead?.id) "${doer.displayName}, leads the team" else doer.displayName, "companyJobBot", onClick = { choose = "bot" }) {
                if (doer != null) BotAvatar(doer, 30.dp) else CompanyIcon(DesignR.drawable.ph_user)
            }
            // The text goes only once the job has started.
            if (job.isNotBlank()) CompanyButton(if (starting) "Starting" else "Start", "companyJobStart", main = true, enabled = doer != null, busy = starting) {
                val text = job.trim()
                if (doer != null) scope.attempt(ctx.store, { starting = it }, onDone = { job = "" }) { ctx.store.giveJob(ctx.bots, ctx.kit.backend, doer.id, text) }
            }
        }
        if (ctx.needs.items.any { n -> crew.any { it.id == n.botId } }) item("needs") { CompanyTitle("Needs you"); NeedCards(ctx, crew.map { it.id }.toSet()) }
        if (crew.isNotEmpty()) {
            item("work") {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) { CompanyTitle("Its work") }
                    // Like every overview's: the icon is the layout a tap gives you.
                    LibraryIconButton(if (byBot) DesignR.drawable.ph_list_bullets else DesignR.drawable.ph_users_three, if (byBot) "Show as list" else "Show by bot", "companyTeamLayout", iconSize = 20) {
                        byBot = !byBot
                        prefs.edit().putString("team_layout", if (byBot) "bots" else "list").apply()
                    }
                }
            }
            if (jobs.isEmpty()) item("nowork") { CompanyText("No work yet. Give ${leadName.ifEmpty { "one of its bots" }} a job and it shows up here.", quiet = true) }
            if (byBot) crew.forEach { b ->
                item("b-${b.id}") { BotLine(ctx, b, asked = true) { ctx.go("bot", "$id/${b.id}") } }
                val its = jobs.filter { it.botId == b.id }
                JOB_COLUMNS.forEach { label ->
                    val list = its.filter { jobColumn(it, asked) == label }.take(if (label == "Done") 3 else 20)
                    if (list.isNotEmpty()) item("b-${b.id}-$label") { CompanyText("$label, ${list.size}", quiet = true) }
                    list.forEach { t -> item("j-${t.id}") { JobLine(ctx, t, asked = t.id in asked) } }
                }
            }
            else JOB_COLUMNS.forEach { label ->
                val list = jobs.filter { jobColumn(it, asked) == label }.take(30)
                if (list.isEmpty()) return@forEach
                item("col-$label") { CompanyText("$label, ${list.size}", quiet = true) }
                list.forEach { t -> item("j-${t.id}") { JobLine(ctx, t, asked = t.id in asked) } }
            }
        }
        val listed = byBot && crew.isNotEmpty()
        if (!listed) item("crew") { CompanyTitle("Working here") }
        if (listed) Unit
        else if (crew.isNotEmpty()) crew.forEach { b -> item("c-${b.id}") { BotLine(ctx, b, asked = true) { ctx.go("bot", "$id/${b.id}") } } }
        else company.placesHere(team).forEach { p ->
            val job = own?.bots?.firstOrNull { it.id == p.key }?.job
            item("p-${p.key}") { CompanyLine(p.name, listOfNotNull(if (p.lead) "Leads the team" else null, job).joinToString(". ")) { PlaceFace(ctx, p.name, p.art, null) } }
        }
        item("rules") { CompanyTitle("What this team remembers", "Rules its bots work by.") }
        rules.forEachIndexed { i, r ->
            item("rule-$i") {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) { CompanyLine(r, onClick = { choose = "rule-$i" }) }
                    LibraryIconButton(DesignR.drawable.ph_trash, "Forget rule ${i + 1}", "companyRuleRemove") { ctx.store.setRules(ctx.bots, id, rules.filterIndexed { x, _ -> x != i }) }
                }
            }
        }
        item("rule-add") { CompanyAdd("Never promise a delivery date", "Add the rule", "companyRuleAdd") { t, clear -> if (t !in rules) ctx.store.setRules(ctx.bots, id, rules + t); clear() } }
        // A team of your own has its names in its editor.
        if (own == null || joined) item("names") {
            CompanyTitle("About this team")
            if (own == null) {
                CompanyEdit("Team name", ctx.teamName(team), "companyTeamName") { v -> ctx.edit { it.setName("team:$id", v) }; null }
                if (lead == null) CompanyEdit("Lead’s name", leadName, "companyLeadName") { v -> if (cantReach(v)) CANT_REACH else { ctx.edit { it.setName("bot:${team.lead}", v) }; null } }
            }
            val over = ctx.seats.firstOrNull { it.id == ctx.catalog.overseerOf(company, team) }
            if (joined) CompanyLine("Who oversees it", over?.let { "${it.title}, ${who(it.holder)}" } ?: "Nobody", "companyTeamOver", onClick = { choose = "over" })
        }
        listOf(Triple("can", if (own != null) "First jobs" else "Jobs it can do", team.jobs), Triple("alone", "Does without asking", team.alone), Triple("asks", if (own != null) "Asks you first" else "Asks first", team.asks)).forEach { (key, label, list) ->
            if (list.isNotEmpty()) item(key) { CompanyTitle(label); list.forEach { CompanyText(it) } }
        }
        item("brain") { CompanyLine("Company brain", "What your teams know", onClick = { ctx.go("brain") }) { CompanyIcon(DesignR.drawable.ph_brain) } }
        if (joined) item("leave") {
            Column(Modifier.padding(top = 24.dp)) {
                CompanyButton("Remove from company", "companyTeamLeave") { ctx.edit { it.toggleTeam(id, ctx.catalog) } }
                if (crew.isNotEmpty()) CompanyText("Its bots stay in your account.", quiet = true)
            }
        }
    }
    if (editing) OwnTeamEditor(ctx, id, onClose = { editing = false }, onRemoved = { ctx.store.back() })
    val plan = if (asking) company.planTeam(ctx.catalog, id) else null
    if (plan != null) CreateConfirm(ctx, listOf(plan), "Make ${ctx.teamName(team)}?", if (missing.size == 1) "Make it" else "Make them", onDismiss = { asking = false }) {
        // The answers given on the sheet are in the record now, so the plan is read again.
        ctx.store.planOf(id)?.let { now -> scope.attempt(ctx.store, { making = it }) { ctx.store.makeTeam(ctx.bots, now) } }
    }
    if (choose == "bot") ChoiceSheet("Who does it", crew.map { it.id to it.displayName }, doer?.id, { choose = null }) { jobBot = it }
    if (choose == "over") ChoiceSheet("Who oversees it", ctx.seats.map { it.id to "${it.title}, ${who(it.holder)}" }, ctx.catalog.overseerOf(company, team), { choose = null }) { s -> ctx.edit { it.setOverseer(id, s) } }
    val at = choose?.removePrefix("rule-")?.toIntOrNull() ?: -1
    val rule = rules.getOrNull(at)
    if (rule != null) {
        LibrarySheet("A rule", "companyRuleSheet", { choose = null }, leading = LibrarySheetAction("Close", onClick = { choose = null })) {
            Column(Modifier.fillMaxWidth().padding(16.dp)) {
                CompanyEdit("What it says", rule, "companyRuleText", singleLine = false) { v -> ctx.store.setRules(ctx.bots, id, rules.mapIndexed { i, x -> if (i == at) v else x }); choose = null; null }
                CompanyText(if (rule in team.rules) "Set when the team was made." else "You wrote it.", quiet = true)
            }
        }
    }
}

/** Opens "Access and rules" on one bot. Shows nothing while flag `team.map` is off. */
@Composable
private fun AccessLine(bot: String) {
    if (!FeatureFlags.isOn(LocalContext.current, FeatureFlags.TEAM_MAP)) return
    var open by remember(bot) { mutableStateOf(false) }
    CompanyLine("Access and rules", "Its apps, and who approves what", "companyBotAccess", onClick = { open = true }) { CompanyIcon(DesignR.drawable.ph_shield_check) }
    if (open) TeamMapSheet(focus = "b:$bot", onDismiss = { open = false })
}

/** One bot, also one without a team: its name, what it is on, its work, and the ways into the screens it already has. [item] is `team/bot`, or `/bot`. */
@Composable
internal fun TeamBotPage(ctx: CompanyContext, item: String) {
    val team = ctx.team(item.substringBefore('/'))
    val bot = ctx.bots.bot(item.substringAfter('/'))
    if (bot == null) { CompanyText("That bot is not here any more.", quiet = true, modifier = Modifier.padding(16.dp)); return }
    val scope = rememberCoroutineScope()
    val jobs = ctx.jobsOf(bot.id)
    val asked = ctx.askedJobs()
    /** Its place in the team, as the company remembers it. */
    val place = team?.let { t -> ctx.company.crew(t.id).entries.firstOrNull { it.value == bot.id }?.key }
    val mine = team?.own?.bots?.firstOrNull { it.id == place }
    CompanyList("companyBotPage") {
        item("top") { CompanyLine(bot.displayName, ctx.taskOf(bot, asked = true)) { BotAvatar(bot, 48.dp, working = ctx.stateOf(bot) == BotState.Working) } }
        item("needs") { NeedCards(ctx, setOf(bot.id)) }
        item("open") {
            CompanyLine("Open its chat", onClick = { ctx.kit.openFullChat(bot.id) }) { CompanyIcon(DesignR.drawable.ph_chats_circle) }
            CompanyLine("Open its computer", onClick = { ctx.kit.openComputer(bot.id) }) { CompanyIcon(DesignR.drawable.ph_desktop) }
            CompanyLine("What it may do alone", "In the bot’s own settings", onClick = { ctx.kit.openBotSettings(bot.id) }) { CompanyIcon(DesignR.drawable.ph_sliders_horizontal) }
            AccessLine(bot.id)
        }
        item("name") {
            CompanyEdit("Name", bot.displayName, "companyBotName") { v ->
                val ours = team?.own
                if (cantReach(v)) CANT_REACH
                else if (ctx.bots.bots.any { it.id != bot.id && it.displayName.equals(v, true) }) "Someone here already has that name."
                else if (ours != null && mine != null && mine.use == null && bot.madeFor(ours.id, mine.id)) ctx.renameOwn(scope, ours, mine.id, v)
                else { scope.attempt(ctx.store) { ctx.store.renameBot(ctx.bots, bot.id, v) }; null }
            }
        }
        if (team != null && place != null) item("job") { PlaceJob(ctx, team, place, bot) }
        item("model") { CompanyLine("Runs on", bot.model.ifEmpty { "No brain picked yet. Open its chat to pick one." }) }
        item("work") { CompanyTitle("Its work") }
        if (jobs.isEmpty()) item("none") { CompanyText("Nothing yet.", quiet = true) }
        jobs.take(30).forEach { t -> item("j-${t.id}") { JobLine(ctx, t, asked = t.id in asked) } }
        if (team != null) {
            // A bot of your own asks before what its place says, not what the others in the team ask.
            val asks = if (team.own != null) mine?.ask.orEmpty() else team.asks
            if (team.alone.isNotEmpty()) item("alone") { CompanyTitle("Does without asking"); team.alone.forEach { CompanyText(it) } }
            if (asks.isNotEmpty()) item("asks") { CompanyTitle("Asks first"); asks.forEach { CompanyText(it) } }
        }
    }
}

/** What a place asks of its bot. One that was not made for it only gets this when the person says so. */
@Composable
private fun PlaceJob(ctx: CompanyContext, team: CatalogTeam, place: String, bot: BotRecord) {
    val mine = team.own?.bots?.firstOrNull { it.id == place }
    val made = bot.madeFor(team.id, place)
    // A built-in bot that Office made has all of this in its tagline and instructions.
    if (mine == null && made) return
    val words = ctx.company.wordsHere(ctx.catalog, team.id, place, bot.displayName) ?: return
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        CompanyTitle("Its job")
        CompanyText(mine?.job ?: words.tagline)
        val owns = mine?.owns ?: words.owns
        if (owns.isNotEmpty()) CompanyTitle("Takes this work from other bots")
        owns.forEach { CompanyText(it) }
        if (!made) {
            if (jobIn(bot.systemPrompt.orEmpty()) == words.prompt && bot.owns.containsAll(words.owns)) CompanyText("This job is in its instructions.", quiet = true)
            else {
                CompanyText("This was your bot before, so nothing about it was changed. It does not know this job yet.", quiet = true)
                CompanyButton(if (busy) "Adding" else "Add this job to its instructions", "companyBotAddJob", busy = busy) { scope.attempt(ctx.store, { busy = it }) { ctx.store.addJob(ctx.bots, team.id, place) } }
            }
        }
    }
}
