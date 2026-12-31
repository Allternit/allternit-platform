package com.allternit.feature.office.company

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotRecord
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * A team of the owner's own: its name, what it is for, who leads it, and its bots (web OwnTeamEditor.tsx). The same before and
 * after the company is made.
 */

private val CAST = listOf("originals/pip", "originals/bloom", "originals/dia", "originals/drip", "originals/cubo", "originals/twinkle")

/** What is typed, as the team itself, so saved fields this app does not know stay. Only `ask` and `owns` differ: text with one item on a line. */
private val TYPED = Saver<JsonObject, String>(save = { it.toString() }, restore = { Json.parseToJsonElement(it) as? JsonObject })

private fun blankBot(n: Int): JsonObject = buildJsonObject { put("id", newOwnId("b")); put("n", ""); put("art", CAST[n % CAST.size]); put("job", ""); put("first", ""); put("ask", ""); put("owns", "") }
private fun typedOf(t: OwnTeam?): JsonObject = if (t == null) buildJsonObject { put("id", newOwnId("own")); put("name", "") }.with("bots", listOf(blankBot(0)).toJson())
    else t.raw.with("bots", t.bots.map { it.raw.with("ask", it.ask.joinToString("\n")).with("owns", it.owns.joinToString("\n")) }.toJson())
private fun lines(text: String?): List<String> = text.orEmpty().split('\n').map { it.trim() }.filter { it.isNotEmpty() }
private fun teamOf(typed: JsonObject): OwnTeam = OwnTeam(typed.with("bots", typed.bots().map { b -> b.with("ask", texts(lines(b.str("ask")))).with("owns", texts(lines(b.str("owns")))) }.toJson()))
private fun JsonObject.bots(): List<JsonObject> = items("bots").mapNotNull { it as? JsonObject }
private fun JsonObject.typed(key: String): String = str(key).orEmpty()

/** [id]: an own team, or null for a new one. [onSaved] gets the team's id. [onClose] always runs first. */
@Composable
internal fun OwnTeamEditor(ctx: CompanyContext, id: String?, onClose: () -> Unit, onSaved: (String) -> Unit = {}, onRemoved: () -> Unit = {}) {
    val first = remember(id) { ctx.own.firstOrNull { it.id == id } }
    var start by rememberSaveable(stateSaver = TYPED) { mutableStateOf(typedOf(first)) }
    var typed by rememberSaveable(stateSaver = TYPED) { mutableStateOf(start) }
    var at by rememberSaveable { mutableStateOf(if (first == null) start.bots().firstOrNull()?.typed("id") else null) }
    var sure by rememberSaveable { mutableStateOf<String?>(null) }
    var wrong by remember { mutableStateOf<List<Wrong>>(emptyList()) }
    var bad by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    // A sheet that was pulled down is gone for good, so one that has to stay is a new one.
    var again by remember { mutableIntStateOf(0) }
    var choosing by remember { mutableStateOf<String?>(null) }
    var drawing by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val list = rememberLazyListState()

    val team = typed.typed("id")
    val bots = typed.bots()
    val lead = typed.typed("lead")
    val dirty = typed != start
    fun why(where: String, field: WrongField): String? = wrong.firstOrNull { it.at == where && it.field == field }?.why
    fun set(key: String, value: String) { typed = typed.with(key, value); wrong = wrong.filter { it.at != "team" }; bad = null }
    fun setLead(bot: String) { typed = typed.with("lead", if (bot.isEmpty()) null else JsonPrimitive(bot)); bad = null }
    fun setBot(bot: String, change: (JsonObject) -> JsonObject) {
        typed = typed.with("bots", typed.bots().map { if (it.typed("id") == bot) change(it) else it }.toJson())
        wrong = wrong.filter { it.at != bot }
        bad = null
    }
    fun leave() { if (busy) return; if (dirty) sure = "leave" else onClose() }
    fun save() {
        if (busy) return
        sure = null
        val next = teamOf(typed)
        val found = wrongIn(next, ctx.own)
        wrong = found
        if (found.isNotEmpty()) {
            val row = found.firstOrNull { it.at != "team" }?.at
            if (row != null) at = row
            bad = if (found.size == 1) found[0].why else "Some things need a change before this can be saved."
            val inTeam = found.any { it.at == "team" && it.field == WrongField.Name }
            scope.launch { list.animateScrollToItem(if (inTeam || row == null) 0 else 2 + bots.indexOfFirst { it.typed("id") == row }.coerceAtLeast(0)) }
            return
        }
        val sent = typed
        busy = true
        bad = null
        scope.launch {
            try {
                ctx.store.saveOwnTeam(ctx.bots, next)
                onClose()
                onSaved(team)
            } catch (e: CompanyProblem) {
                bad = e.message
                // The team itself can be saved while one of its bots did not get the change.
                if (ctx.store.company?.own().orEmpty().any { it == tidyOwn(next) }) start = sent
            } finally { busy = false }
        }
    }

    // A bot has one place. One that only this device knows can't get work from the others.
    val here = ctx.company.crew(team).values.toSet()
    val taken = ctx.company.crews().filterKeys { it != team }.values.flatMap { it.values }.toSet() + ctx.own.filter { it.id != team }.flatMap { t -> t.bots.mapNotNull { it.use } }
    val free = ctx.bots.bots.filter { !it.id.startsWith(DEVICE_BOT) && it.id !in taken }
    fun choices(b: JsonObject): List<BotRecord> = free.filter { x -> x.id == b.str("use") || (x.id !in here && bots.none { it.str("use") == x.id }) }

    key(again) {
        LibrarySheet(
            if (first != null) "Edit ${first.name}" else "Make your own team", "companyOwnTeam", { leave(); again++ },
            leading = LibrarySheetAction("Cancel", enabled = !busy, testTag = "companyOwnCancel") { leave() },
            trailing = LibrarySheetAction(if (busy) "Saving" else "Save team", enabled = !busy, bold = true, testTag = "companyOwnSave") { save() },
        ) {
            LazyColumn(Modifier.weight(1f, fill = false).fillMaxWidth().imePadding(), state = list, contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 16.dp)) {
                item("team") {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        CompanyText("Say what the team is for, then give each bot one clear job.", quiet = true)
                        LibraryField("Team name", typed.typed("name"), "Morning bake", "companyOwnName") { set("name", it.take(Most.NAME)) }
                        why("team", WrongField.Name)?.let { CompanyWrong(it) }
                        LibraryField("What it does", typed.typed("line"), "Plans and checks each day’s baking", "companyOwnLine") { set("line", it.take(Most.LINE)) }
                        LibraryField("Goal", typed.typed("goal"), "Fresh bread by seven, little left over", "companyOwnGoal") { set("goal", it.take(Most.GOAL)) }
                        CompanyLine("Who leads it", bots.firstOrNull { it.typed("id") == lead }?.typed("n")?.ifBlank { null } ?: "Nobody", "companyOwnLead", onClick = { choosing = "lead" })
                        CompanyText(if (lead.isNotEmpty()) "The lead splits a job, hands out the parts and checks what comes back." else "You pick the bot each time you give a job.", quiet = true)
                    }
                }
                item("bots") {
                    CompanyTitle("Bots", "${bots.size} of up to ${Most.BOTS}")
                    why("team", WrongField.Bots)?.let { CompanyWrong(it) }
                }
                bots.forEachIndexed { i, b ->
                    val bot = b.typed("id")
                    item("b-$bot") {
                        OwnBotCard(
                            ctx, b, b.typed("n").ifBlank { "Bot ${i + 1}" }, open = at == bot, leads = lead == bot, canPick = b.str("use") != null || choices(b).isNotEmpty(), why = { why(bot, it) },
                            onOpen = { at = if (at == bot) null else bot }, onPick = { choosing = bot }, onDraw = { drawing = bot }, onChange = { setBot(bot, it) },
                            onDrop = {
                                typed = typed.with("bots", typed.bots().filter { it.typed("id") != bot }.toJson())
                                if (lead == bot) setLead("")
                                wrong = emptyList()
                                bad = null
                            },
                        )
                    }
                }
                item("add") {
                    Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (bots.size < Most.BOTS) CompanyButton("Add a bot", "companyOwnBotAdd") {
                            val new = blankBot(bots.size)
                            typed = typed.with("bots", (typed.bots() + new).toJson())
                            at = new.typed("id")
                            bad = null
                        }
                        if (ctx.catalog.teams.any { it.name.equals(typed.typed("name").trim(), true) }) CompanyText("There is a built-in team with this name too. Both can be in your company.", quiet = true)
                        if (first != null) CompanyButton("Remove team", "companyOwnRemove", Modifier.padding(top = 16.dp), enabled = !busy) { sure = "remove" }
                    }
                }
            }
            val said = bad
            if (sure != null || said != null) Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                when (sure) {
                    "remove" -> Sure(
                        "Remove ${first?.name}? " + when (here.size) { 0 -> "None of its bots are made yet."; 1 -> "Its bot stays in your account, under Your other bots."; else -> "Its ${here.size} bots stay in your account, under Your other bots." },
                        "Keep it", "Remove team", { sure = null },
                    ) { if (ctx.store.removeOwnTeam(team)) { onClose(); onRemoved() } else { sure = null; bad = ctx.store.problem; ctx.store.problem = null } }
                    "leave" -> Sure("Your changes are not saved.", "Keep editing", "Leave without saving", { sure = null }) { onClose() }
                    else -> if (said != null) CompanyWrong(said)
                }
            }
        }
    }

    val picking = bots.firstOrNull { it.typed("id") == choosing }
    if (choosing == "lead") ChoiceSheet("Who leads it", listOf("" to "Nobody") + bots.filter { it.typed("n").isNotBlank() }.map { it.typed("id") to it.typed("n") }, lead, { choosing = null }) { setLead(it) }
    else if (picking != null) {
        val offered = choices(picking)
        val now = picking.str("use")
        // The picked bot can be gone from the account. It stays in the list until another one is picked.
        val lost = if (now != null && offered.none { it.id == now }) listOf(now to picking.typed("n")) else emptyList()
        ChoiceSheet("Which bot", listOf("" to "Make a new bot") + lost + offered.map { it.id to it.displayName }, now.orEmpty(), { choosing = null }) { v ->
            val bot = offered.firstOrNull { it.id == v }
            if (v.isEmpty()) setBot(picking.typed("id")) { it.with("use", null as JsonElement?) }
            else if (bot != null) setBot(picking.typed("id")) { b ->
                b.with("use", bot.id).with("n", bot.displayName.take(Most.NAME)).with("job", b.typed("job").ifBlank { (bot.profile.str("tagline") ?: bot.description).orEmpty().take(Most.JOB) })
            }
        }
    }
    val drawn = bots.firstOrNull { it.typed("id") == drawing }
    if (drawn != null) LookSheet(ctx, drawn.typed("art"), { drawing = null }) { art -> setBot(drawn.typed("id")) { it.with("art", art) } }
}

@Composable
private fun Sure(text: String, keep: String, go: String, onKeep: () -> Unit, onGo: () -> Unit) {
    CompanyWrong(text)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        CompanyButton(keep, "companyOwnKeep", Modifier.weight(1f)) { onKeep() }
        CompanyButton(go, "companyOwnGo", Modifier.weight(1f), main = true) { onGo() }
    }
}

/** One bot of the team. [b] is what is typed; closed, it shows its name and job. */
@Composable
private fun OwnBotCard(
    ctx: CompanyContext, b: JsonObject, name: String, open: Boolean, leads: Boolean, canPick: Boolean, why: (WrongField) -> String?,
    onOpen: () -> Unit, onPick: () -> Unit, onDraw: () -> Unit, onChange: ((JsonObject) -> JsonObject) -> Unit, onDrop: () -> Unit,
) {
    val use = b.str("use")
    val art = b.typed("art").ifEmpty { PLAIN_ART }
    fun set(key: String, value: String) = onChange { it.with(key, value) }
    CompanyCard {
        CompanyLine(name, b.typed("job").trim().ifEmpty { "No job yet" } + if (leads) ". Leads the team" else "", "companyOwnBot", onClick = onOpen) { PlaceFace(ctx, name, art, use) }
        if (open) {
            if (canPick) CompanyLine("Which bot", if (use != null) name else "Make a new bot", "companyOwnBotPick", onClick = onPick)
            if (use != null) CompanyText("It joins the team as it is. Its picture, instructions and settings stay yours.", quiet = true)
            why(WrongField.Use)?.let { CompanyWrong(it) }
            if (use == null) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    PlaceFace(ctx, name, art, null, 56.dp)
                    CompanyButton("Change picture", "companyOwnBotDraw") { onDraw() }
                }
                LibraryField("Name", b.typed("n"), "Mila", "companyOwnBotName") { set("n", it.take(Most.NAME)) }
            }
            why(WrongField.Name)?.let { CompanyWrong(it) }
            LibraryField("Its job", b.typed("job"), "Plans what to bake tomorrow from orders and what sold last week", "companyOwnBotJob", singleLine = false, minHeight = 72) { set("job", it.take(Most.JOB)) }
            why(WrongField.Job)?.let { CompanyWrong(it) }
            LibraryField("Work it takes from other bots", b.typed("owns"), "Baking plan\nIngredient list", "companyOwnBotOwns", singleLine = false, minHeight = 72) { set("owns", it) }
            CompanyText("One on a line, up to ${Most.OWNS}. Your other bots see this and hand it that work. Empty uses its job.", quiet = true)
            LibraryField("Always ask me before", b.typed("ask"), "Ordering from a supplier", "companyOwnBotAsk", singleLine = false, minHeight = 72) { set("ask", it) }
            CompanyText("One on a line, up to ${Most.ASK}.", quiet = true)
            LibraryField("First job, if you like", b.typed("first"), "Make a baking plan for this Saturday", "companyOwnBotFirst") { set("first", it.take(Most.FIRST)) }
            CompanyText("Offered in its chat. It never starts by itself.", quiet = true)
            if (!leads) CompanySwitch("Hands out work", "It splits big jobs, gives the parts to other bots and checks them.", b.flag("splits"), "companyOwnBotSplits") { on -> onChange { it.with("splits", if (on) JsonPrimitive(true) else null) } }
            CompanyButton("Take $name out of the team", "companyOwnBotDrop") { onDrop() }
        }
    }
}

/** Every character of the app's own packs, by pack or by name. */
@Composable
private fun LookSheet(ctx: CompanyContext, art: String, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    val packs = ctx.catalog.looks
    val now = art.substringBefore('#')
    var find by remember { mutableStateOf("") }
    var pack by remember { mutableStateOf(packs.firstOrNull { it.id == now.substringBefore('/') } ?: packs.firstOrNull()) }
    val f = find.trim()
    val shown = (if (f.isEmpty()) listOfNotNull(pack) else packs).flatMap { p -> p.looks.filter { f.isEmpty() || "${it.second} ${p.name}".contains(f, true) }.map { "${p.id}/${it.first}" to it.second } }
    LibrarySheet("Change picture", "companyLooks", onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss)) {
        Column(Modifier.weight(1f, fill = false).fillMaxWidth().imePadding().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            LibrarySearchField(find, "Search characters", "companyLookSearch") { find = it }
            val on = pack
            if (f.isEmpty() && on != null) PillRow(packs, on, { it.name }, { "companyLookPack-${it.id}" }) { pack = it }
            if (shown.isEmpty()) CompanyText("No character by that name.", quiet = true)
            LazyVerticalGrid(GridCells.Adaptive(84.dp), Modifier.fillMaxWidth().weight(1f, fill = false), contentPadding = PaddingValues(bottom = 24.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                shown.forEach { (look, name) ->
                    item(look) {
                        Column(
                            Modifier.clip(RoundedCornerShape(16.dp)).border(1.5.dp, if (look == now) c.textPrimary else Color.Transparent, RoundedCornerShape(16.dp))
                                .clickable(role = Role.RadioButton) { onPick(look); onDismiss() }.semantics(mergeDescendants = true) { selected = look == now }.testTag("companyLook").padding(8.dp),
                            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            ArtFace(name, look, 56.dp)
                            Text(name, color = c.textSecondary, fontSize = 12.sp, textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}
