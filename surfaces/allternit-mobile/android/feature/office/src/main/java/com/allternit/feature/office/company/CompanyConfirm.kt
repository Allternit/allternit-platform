package com.allternit.feature.office.company

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.str

/*
 * Every team and bot that is about to be made, by name, before any of them is (web CreateConfirm.tsx). Create in Set up, in
 * Set up over 3D and on a team's page all end here.
 */

/** Asks before the whole company is made or updated from Set up. */
@Composable
internal fun CreateCompany(ctx: CompanyContext, onDismiss: () -> Unit) {
    val made = ctx.company.flag("made")
    val plan = ctx.company.plan(ctx.catalog)
    val name = ctx.draft.name.ifEmpty { ctx.company.str("name").orEmpty() }.ifEmpty { "your company" }
    val leaves = if (made) ctx.teams.filter { t -> plan.none { it.id == t.id } }.map { ctx.teamName(it) } else emptyList()
    val verb = if (made) "Update" else "Create"
    CreateConfirm(ctx, plan, "$verb $name?", verb, leaves, onDismiss) { ctx.store.create(ctx.bots) }
}

/** [leaves]: teams that are in the company now and would not be any more. [onGo] runs after the sheet is closed. */
@Composable
internal fun CreateConfirm(ctx: CompanyContext, plan: List<BuildTeam>, title: String, verb: String, leaves: List<String> = emptyList(), onDismiss: () -> Unit, onGo: () -> Unit) {
    var loaded by remember { mutableStateOf<List<PlaceBot>?>(null) }
    var bad by remember { mutableStateOf<String?>(null) }
    var round by remember { mutableIntStateOf(0) }
    var room by remember { mutableStateOf(true) }
    LaunchedEffect(round) {
        bad = null
        try { loaded = ctx.store.accountBots() } catch (e: CompanyProblem) { bad = e.message }
    }
    LaunchedEffect(plan.map { it.id to it.places.size }) { room = ctx.store.fits(plan) }
    val bots = loaded
    val wrong = bad
    val rows = fillOf(plan, ctx.company.crews(), bots.orEmpty(), ctx.draft.answers)
    val n = countOf(rows)
    LibrarySheet(title, "companyCreateSheet", onDismiss) {
        LazyColumn(Modifier.weight(1f, fill = false).fillMaxWidth().padding(horizontal = 16.dp)) {
            item("sum") {
                val all = "${many(plan.size, "team")}, ${many(n.all, "bot")}."
                CompanyText(if (bots == null) all else "$all ${n.fresh} new, ${n.reused} you already have${if (n.open > 0) ", ${n.open} to choose" else ""}.", quiet = true, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                if (leaves.isNotEmpty()) CompanyText("${leaves.joinToString(", ")} ${if (leaves.size == 1) "leaves" else "leave"} your company. The bots stay in your account.")
                if (plan.isEmpty()) CompanyText("No team is on, so no bot is made. You can add teams later in People and teams.")
            }
            plan.forEach { t ->
                val list = rows.filter { it.team == t.id }
                item("t-${t.id}") { CompanyTitle(t.name, many(list.size, "bot")) }
                list.forEach { p -> item("p-${placeKey(t.id, p.place.key)}") { PlaceRow(ctx, p, known = bots != null) } }
            }
            if (bots != null && n.open == 0 && n.all > 0 && n.fresh == 0) item("same") { CompanyText("All of these bots are there already. Nothing new is made.", quiet = true) }
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            when {
                wrong != null -> CompanyWrong(wrong)
                bots == null -> CompanyText("Looking through the bots you have", quiet = true)
                !room -> CompanyWrong("This is more than your account can keep. Turn a team off, or remove a document you don’t need.")
                n.open > 0 -> CompanyText(if (n.open == 1) "Choose what to do with one bot first." else "Choose what to do with ${n.open} bots first.")
                else -> CompanyText("Nothing starts until you give it work.", quiet = true)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                CompanyButton("Not yet", "companyCreateNot", Modifier.weight(1f)) { onDismiss() }
                if (wrong != null) CompanyButton("Try again", "companyCreateRetry", Modifier.weight(1f), main = true) { round++ }
                else CompanyButton(verb, "companyCreate", Modifier.weight(1f), main = true, enabled = bots != null && n.open == 0 && room) { onDismiss(); onGo() }
            }
        }
    }
}

/** One bot of the plan and where it comes from. [known]: the account's bots are here, so it can be said. */
@Composable
private fun PlaceRow(ctx: CompanyContext, p: Filled, known: Boolean) {
    val place = p.place
    val key = placeKey(p.team, place.key)
    fun say(what: String?) = ctx.store.change { it.answer(key, what) }
    val bot = p.bot
    val sub = when {
        !known -> null
        p.fill == Fill.Clash -> "You already have a bot called ${place.name}${if (p.busy) ", and it has another place" else ""}."
        p.fill == Fill.Gone -> "The bot you picked for this is not in your account any more."
        p.fill == Fill.New -> "New"
        p.fill == Fill.Use -> if (bot != null && bot.name != place.name) "Your bot ${bot.name}, as it is" else "Your bot, as it is"
        else -> "Already made"
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        CompanyLine(place.name, sub, "companyCreateBot", trailing = if (place.lead) "Leads" else null) { PlaceFace(ctx, place.name, place.art, bot?.id) }
        if (known) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val twin = p.twin
            if (p.fill == Fill.Clash && twin != null && !p.busy) CompanyButton("Use it", "companyCreateUse", main = true) { say(twin.id) }
            if (p.fill == Fill.Clash || p.fill == Fill.Gone) CompanyButton("Make a new one", "companyCreateNew") { say("new") }
            else if (p.fill != Fill.Kept && key in ctx.draft.answers) CompanyButton("Change", "companyCreateChange") { say(null) }
        }
    }
}
