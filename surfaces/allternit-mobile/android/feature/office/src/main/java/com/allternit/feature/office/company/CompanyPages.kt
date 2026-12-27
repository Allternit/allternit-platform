package com.allternit.feature.office.company

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.bots.BotAvatar
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotThread
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.bots.ComputerRow
import com.allternit.feature.office.OfficeApprovalCard
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.TextStyle
import java.util.Locale
import kotlinx.coroutines.launch

internal enum class BotState(val text: String) { Waiting("Waiting for you"), Working("Working"), Idle("Nothing right now") }

/** The bot's threads, newest first; private chats are never shown here. */
internal fun CompanyContext.jobsOf(bot: String): List<BotThread> = bots.threads.filter { it.botId == bot && !it.incognito && it.kind == "task" }.sortedByDescending { it.lastActivityAt }

internal fun CompanyContext.stateOf(bot: BotRecord): BotState = when {
    needs.items.any { it.botId == bot.id } || bots.threads.any { it.botId == bot.id && !it.incognito && it.waitingOnYou } -> BotState.Waiting
    bots.threads.any { it.botId == bot.id && !it.incognito && it.group == "working" } -> BotState.Working
    else -> BotState.Idle
}

/** What a bot is on, in one line. */
internal fun CompanyContext.taskOf(bot: BotRecord): String {
    val state = stateOf(bot)
    if (state == BotState.Idle) return state.text
    val t = bots.threads.firstOrNull { it.botId == bot.id && !it.incognito && (if (state == BotState.Waiting) it.waitingOnYou else it.group == "working") }
    return listOfNotNull(state.text, t?.statusLine?.takeIf { it.isNotBlank() } ?: t?.displayTitle).joinToString(". ")
}

/** The question a bot asks, on the card Office already has: approve, deny, answer or accept, each with its own reason when refused. */
@Composable
internal fun NeedCards(ctx: CompanyContext, onlyBots: Set<String>? = null) {
    val scope = rememberCoroutineScope()
    val list = ctx.needs.items.filter { onlyBots == null || it.botId in onlyBots }
    list.forEach { need ->
        androidx.compose.runtime.key(need.id) {
            OfficeApprovalCard(
                need, ctx.bots.bot(need.botId)?.displayName ?: "A bot", ctx.kit.backend, ctx.bots, more = 0,
                onDone = { n, _ -> ctx.needs.markAnswered(n); scope.launch { ctx.bots.refreshThreads(); ctx.needs.refresh() } },
                modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
            )
        }
    }
}

@Composable
internal fun TodayPage(ctx: CompanyContext) {
    // Finished work that waits for a yes has no question card; it opens on its own approval page.
    val asked = ctx.needs.items.map { it.botId }.toSet()
    val review = ctx.bots.threads.filter { !it.incognito && it.waitingOnYou && it.botId !in asked && ctx.bots.bot(it.botId) != null }
    CompanyList("companyToday") {
        if (ctx.needs.items.isEmpty() && review.isEmpty()) item { CompanyEmpty(ctx, "Nothing needs you right now", "When a bot has a question, it shows here.", EmptyArtKind.Bell) }
        item("cards") { NeedCards(ctx) }
        if (review.isNotEmpty()) item("t") { CompanyTitle("Waiting for you") }
        review.forEach { t -> item("t-${t.id}") { JobLine(ctx, t) } }
    }
}

@Composable
internal fun JobLine(ctx: CompanyContext, t: BotThread) {
    val bot = ctx.bots.bot(t.botId)
    CompanyLine(t.displayTitle, listOfNotNull(bot?.displayName, t.statusLine?.takeIf { it.isNotBlank() } ?: t.summary?.takeIf { it.isNotBlank() }).joinToString(". "), "companyJob", onClick = { ctx.kit.openThread(t) }) {
        if (bot != null) BotAvatar(bot, 36.dp)
    }
}

@Composable
internal fun MapPage(ctx: CompanyContext) {
    var query by rememberSaveable { mutableStateOf("") }
    val q = query.trim()
    val you = yourSeat(ctx.seats)
    val mine = ctx.needs.items.size
    val inTeams = ctx.teams.flatMap { ctx.crewOf(it.id) }.map { it.id }.toSet()
    val others = ctx.bots.bots.filter { it.id !in inTeams }
    fun match(b: BotRecord) = q.isEmpty() || "${b.displayName} ${ctx.taskOf(b)}".contains(q, true)
    CompanyList("companyMap") {
        item("q") { LibrarySearchField(query, "Search the map", "companyMapSearch") { query = it } }
        item("you") { CompanyLine("You, ${you?.title ?: "Owner"}", if (mine > 0) "$mine ${if (mine == 1) "question needs" else "questions need"} you" else "Nothing needs you", "companyMapYou", onClick = { ctx.go("today") }) { HolderFace(ctx, you?.holder) } }
        if (ctx.teams.isEmpty()) item("none") {
            CompanyEmpty(ctx, "No teams yet", "Your teams and their bots show up here.", EmptyArtKind.People)
        }
        if (ctx.bots.groups.isNotEmpty() && q.isEmpty()) {
            item("rooms") { CompanyTitle("Rooms", "Where bots settle things") }
            ctx.bots.groups.forEach { g -> item("g-${g.id}") { CompanyLine(g.name, g.lastLine ?: g.memberNames.joinToString(", "), onClick = { ctx.kit.openGroup(g.id) }) { CompanyIcon(DesignR.drawable.ph_chats_circle) } } }
        }
        ctx.teams.forEach { t ->
            val crew = ctx.crewOf(t.id)
            val shown = crew.filter { match(it) }
            if (q.isNotEmpty() && shown.isEmpty() && !ctx.teamName(t).contains(q, true)) return@forEach
            item("team-${t.id}") {
                CompanyCard {
                    CompanyLine(ctx.teamName(t), if (crew.isEmpty()) "Its bots are not made yet" else "${ctx.leadName(t)} leads ${many((crew.size - 1).coerceAtLeast(0), "bot")}", "companyMapTeam", onClick = { ctx.go("team", t.id) }) { ArtFace(t.lead, t.art) }
                    shown.forEach { b -> BotLine(ctx, b) }
                }
            }
        }
        if (others.any { match(it) }) {
            item("yours") { CompanyTitle("Your other bots", "${others.size} without a team") }
            others.filter { match(it) }.forEach { b -> item("b-${b.id}") { BotLine(ctx, b) } }
        }
    }
}

/** A bot and what it is on; opens its chat. */
@Composable
internal fun BotLine(ctx: CompanyContext, b: BotRecord, onClick: () -> Unit = { ctx.kit.openFullChat(b.id) }) =
    CompanyLine(b.displayName, ctx.taskOf(b), "companyBot", onClick = onClick) { BotAvatar(b, 36.dp, working = ctx.stateOf(b) == BotState.Working) }

@Composable
internal fun RoomsPage(ctx: CompanyContext) {
    var making by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) { ctx.bots.refreshGroups() }
    CompanyList("companyRooms") {
        item("new") { CompanyButton("New room", "companyRoomNew", main = true, enabled = ctx.bots.bots.size >= 2) { making = true } }
        if (ctx.bots.bots.size < 2) item("two") { CompanyText("You need two bots for a room. Add a team first.", quiet = true) }
        if (ctx.bots.groups.isEmpty()) item("none") { CompanyEmpty(ctx, "No rooms yet", "Put two or more bots in a room to work something out.", EmptyArtKind.People) }
        val live = ctx.bots.groups.filter { ctx.kit.inSession(it.id) }
        if (live.isNotEmpty()) {
            item("live") { CompanyTitle("In session") }
            live.forEach { g -> item("live-${g.id}") { CompanyLine(g.name, g.memberNames.joinToString(", "), "companyRoomLive", onClick = { ctx.kit.openGroup(g.id) }) { CompanyIcon(DesignR.drawable.ph_chats_circle) } } }
            item("chats") { CompanyTitle("Group chats") }
        }
        ctx.bots.groups.forEach { g ->
            item("g-${g.id}") { CompanyLine(g.name, g.lastLine?.takeIf { it.isNotBlank() } ?: "Nothing said yet. ${g.memberNames.joinToString(", ")}", "companyRoom", onClick = { ctx.kit.openGroup(g.id) }) { CompanyIcon(DesignR.drawable.ph_chats_circle) } }
        }
    }
    if (making) ctx.kit.NewRoom(onDismiss = { making = false }) { id -> making = false; scope.launch { ctx.bots.refreshGroups() }; ctx.kit.openGroup(id) }
}

@Composable
internal fun ComputersPage(ctx: CompanyContext) {
    var list by remember { mutableStateOf<List<ComputerRow>?>(null) }
    var wrong by remember { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(round) {
        wrong = null
        when (val r = BotsApi.listAllComputers()) { is BotsResult.Ok -> list = r.value; is BotsResult.Failed -> wrong = plainProblem(r.message, "Your computers could not be loaded. Try again.") }
    }
    CompanyList("companyComputers") {
        item("bots") { CompanyTitle("Bots at work", "Open one to see its computer and what it is doing.") }
        if (ctx.bots.bots.isEmpty()) item("none") { CompanyEmpty(ctx, "No bots yet", "Each bot shows here while it works.", EmptyArtKind.People) }
        ctx.bots.bots.sortedBy { ctx.stateOf(it).ordinal }.forEach { b -> item("b-${b.id}") { BotLine(ctx, b) { ctx.kit.openComputer(b.id) } } }
        item("computers") { CompanyTitle("Computers") }
        computerRows(list, wrong) { round++ }
        ctx.kit.openComputers?.let { open -> item("open") { CompanyButton("Open Computers", "companyComputersOpen") { open() } } }
    }
}

internal fun androidx.compose.foundation.lazy.LazyListScope.computerRows(list: List<ComputerRow>?, wrong: String?, retry: () -> Unit) {
    if (wrong != null) item("wrong") { CompanyWrong(wrong); CompanyButton("Try again", "companyComputersRetry") { retry() } }
    else if (list == null) item("wait") { CompanyText("Looking for your computers", quiet = true) }
    else if (list.isEmpty()) item("empty") { CompanyText("No computer yet. Your bots need one to do work.", quiet = true) }
    list.orEmpty().forEach { p -> item("c-${p.id}") { CompanyLine(p.name, when (p.status) { "running" -> "On"; "stopped" -> "Off"; "creating" -> "Starting"; "error" -> "Not working"; else -> p.status.replaceFirstChar { it.uppercase() } }) { CompanyIcon(DesignR.drawable.ph_desktop) } } }
}

// MARK: - Renewals

/** The day it renews in [month], or null when a yearly one renews in another month. Day 31 is the last day of a short month. */
internal fun Renewal.dateIn(month: YearMonth): LocalDate? = if (yearly && this.month != month.monthValue) null else month.atDay(day.coerceIn(1, month.lengthOfMonth()))

@Composable
internal fun RenewalsPage(ctx: CompanyContext) {
    var ahead by rememberSaveable { mutableIntStateOf(0) }
    var adding by remember { mutableStateOf(false) }
    val today = LocalDate.now()
    val month = YearMonth.from(today).plusMonths(ahead.toLong())
    val all = ctx.company.renewals()
    val shown = all.mapNotNull { r -> r.dateIn(month)?.let { r to it } }.sortedBy { it.second }
    val next = (0L until 12L).sumOf { m -> val at = YearMonth.from(today).plusMonths(m); all.filter { it.dateIn(at) != null }.sumOf { it.amount } }
    CompanyList("companyRenewals") {
        item("month") {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                LibraryIconButton(DesignR.drawable.ph_caret_left, "Earlier month", "companyMonthBack", enabled = ahead > 0) { ahead-- }
                CompanyText("${month.month.getDisplayName(TextStyle.FULL, Locale.US)} ${month.year}", modifier = Modifier.weight(1f).padding(horizontal = 8.dp))
                LibraryIconButton(DesignR.drawable.ph_caret_right, "Later month", "companyMonthNext", enabled = ahead < 11) { ahead++ }
            }
        }
        if (all.isNotEmpty()) item("sum") { CompanyText("${money(shown.sumOf { it.first.amount })} this month. ${money(next)} over the next 12 months.", quiet = true) }
        item("add") { CompanyButton("Add a renewal", "companyRenewalAdd", main = true) { adding = true } }
        if (all.isEmpty()) item("none") { CompanyEmpty(ctx, "Nothing here yet", "Add what you pay for and see what is due each month.", EmptyArtKind.Calendar) }
        else if (shown.isEmpty()) item("free") { CompanyText("Nothing renews this month.", quiet = true) }
        shown.forEach { (r, on) ->
            item("r-${r.id}") {
                Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                    androidx.compose.foundation.layout.Box(Modifier.weight(1f)) {
                        CompanyLine(r.name, "${on.month.getDisplayName(TextStyle.SHORT, Locale.US)} ${on.dayOfMonth}, ${if (r.yearly) "every year" else "every month"}${if (on < today) ". Date passed" else ""}", trailing = money(r.amount)) { CompanyIcon(DesignR.drawable.ph_calendar_blank) }
                    }
                    LibraryIconButton(DesignR.drawable.ph_trash, "Remove ${r.name}", "companyRenewalRemove") { ctx.edit { it.removeRenewal(r.id) } }
                }
            }
        }
    }
    if (adding) RenewalSheet(month, onDismiss = { adding = false }) { name, day, amount, yearly -> ctx.edit { it.addRenewal("added-${System.currentTimeMillis()}", name, day, amount, if (yearly) month.monthValue else null) }; adding = false }
}

@Composable
private fun RenewalSheet(month: YearMonth, onDismiss: () -> Unit, onAdd: (String, Int, Double, Boolean) -> Unit) {
    var name by remember { mutableStateOf("") }
    var day by remember { mutableStateOf("") }
    var price by remember { mutableStateOf("") }
    var yearly by remember { mutableStateOf(false) }
    val d = day.trim().toIntOrNull()?.takeIf { it in 1..31 }
    val a = price.replace(",", "").removePrefix("$").trim().toDoubleOrNull()?.takeIf { it >= 0 && it < 1e12 }
    LibrarySheet(
        "Add a renewal", "companyRenewalSheet", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction("Add", enabled = name.isNotBlank() && d != null && a != null, bold = true, testTag = "companyRenewalSave") { if (d != null && a != null) onAdd(name.trim(), d, a, yearly) },
    ) {
        androidx.compose.foundation.layout.Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            LibraryField("What it is", name, "Office internet", "companyRenewalName") { name = it }
            LibraryField("Day of the month", day, "1 to 31", "companyRenewalDay") { day = it }
            if (day.isNotBlank() && d == null) CompanyWrong("Pick a day from 1 to 31.")
            LibraryField("Price", price, "49", "companyRenewalPrice") { price = it }
            if (price.isNotBlank() && a == null) CompanyWrong("Write the price as a number.")
            CompanySwitch("Once a year", if (yearly) "Every ${month.month.getDisplayName(TextStyle.FULL, Locale.US)}" else "Every month", yearly, "companyRenewalYearly") { yearly = it }
        }
    }
}
