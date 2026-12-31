package com.allternit.feature.office.company

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryOrbClearance
import com.allternit.feature.bots.BotAvatar
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotsOfficeKit
import com.allternit.feature.office.OfficeNeeds
import com.allternit.feature.office.officeSwitchColors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** What every company page reads: the record, the catalog and the account's real bots. */
internal class CompanyContext(
    val store: CompanyStore, val catalog: CompanyCatalog, val company: JsonObject, val bots: BotModeStore, val kit: BotsOfficeKit, val needs: OfficeNeeds,
) {
    val seats: List<Seat> get() = company.seats()
    /** Set up's one saved draft, the same one 3D shows. */
    val draft: CompanyDraft get() = CompanyDraft(company.section("setup"), catalog, own)
    val own: List<OwnTeam> by lazy { company.own() }
    /** Every team there is: the owner's own first, then the built-in ones. */
    val allTeams: List<CatalogTeam> by lazy { catalog.allTeams(own) }
    /** The teams in the company, in the same order. */
    val teams: List<CatalogTeam> by lazy { company.inCompany().let { on -> allTeams.filter { it.id in on } } }
    fun team(id: String?): CatalogTeam? = allTeams.firstOrNull { it.id == id }

    fun go(page: String, item: String? = null) = store.go(page, item)
    fun edit(change: (JsonObject) -> JsonObject) = store.edit(change)
    fun teamName(t: CatalogTeam) = nameOfTeam(t, company::nameOf)
    /** The bot that leads it, once it is made. */
    fun leadOf(t: CatalogTeam): BotRecord? = t.leadKey?.let { company.crew(t.id)[it] }?.let { bots.bot(it) }
    /** Empty when nobody leads. */
    fun leadName(t: CatalogTeam) = leadOf(t)?.displayName ?: nameOfLead(t, company::nameOf)

    /** The bots a team really has, its lead first. One that was deleted elsewhere is not listed. */
    fun crewOf(team: String): List<BotRecord> {
        val made = company.crew(team)
        val lead = this.team(team)?.leadKey
        return (listOfNotNull(lead?.let { made[it] }) + made.filterKeys { it != lead }.values).distinct().mapNotNull { bots.bot(it) }
    }

    /** The bots a team still misses: never made, or deleted since. */
    fun missing(team: String): List<Place> {
        val made = company.crew(team)
        return company.planTeam(catalog, team)?.places.orEmpty().filter { p -> made[p.key].let { it == null || (bots.bots.isNotEmpty() && bots.bot(it) == null) } }
    }

    /** A bot of this account by its holder's name, so a seat shows the bot's own face. */
    fun botNamed(name: String): BotRecord? = bots.bots.firstOrNull { it.displayName.equals(name, true) }
}

/** Runs [work] and shows why it failed. [onDone] runs only when it worked. */
internal fun CoroutineScope.attempt(store: CompanyStore, busy: (Boolean) -> Unit = {}, onDone: () -> Unit = {}, work: suspend () -> Unit) {
    launch {
        busy(true)
        try { work(); onDone() } catch (e: CompanyProblem) { store.problem = e.message } finally { busy(false) }
    }
}

@Composable
internal fun CompanyList(testTag: String, state: LazyListState = rememberLazyListState(), content: LazyListScope.() -> Unit) {
    LazyColumn(
        Modifier.fillMaxSize().imePadding().testTag(testTag), state = state,
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = LibraryOrbClearance), content = content,
    )
}

@Composable
internal fun CompanyTitle(text: String, note: String? = null) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(top = 22.dp, bottom = 6.dp).semantics(mergeDescendants = true) { heading() }) {
        Text(text, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
        if (note != null) Text(note, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
    }
}

@Composable
internal fun CompanyText(text: String, quiet: Boolean = false, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Text(text, color = if (quiet) c.textSecondary else c.textPrimary, fontSize = 15.sp, lineHeight = 21.sp, modifier = modifier.fillMaxWidth().padding(vertical = 4.dp))
}

@Composable
internal fun CompanyLine(title: String, sub: String? = null, testTag: String? = null, trailing: String? = null, selected: Boolean? = null, onClick: (() -> Unit)? = null, leading: (@Composable () -> Unit)? = null) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp))
            .then(if (onClick != null) Modifier.clickable(role = if (selected != null) Role.RadioButton else Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onClick() } else Modifier)
            .semantics(mergeDescendants = true) { if (selected != null) this.selected = selected }
            .then(if (testTag != null) Modifier.testTag(testTag) else Modifier).padding(vertical = 8.dp, horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leading?.invoke()
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, lineHeight = 21.sp)
            if (!sub.isNullOrEmpty()) Text(sub, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
        }
        if (trailing != null) Text(trailing, color = c.textSecondary, fontSize = 13.sp)
        when {
            selected == true -> Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
            selected == null && onClick != null -> Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
        }
    }
}

@Composable
internal fun CompanyIcon(icon: Int) {
    val c = AllternitTheme.colors
    Box(Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
    }
}

@Composable
internal fun CompanyCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val c = AllternitTheme.colors
    Column(
        modifier.fillMaxWidth().padding(vertical = 6.dp).clip(RoundedCornerShape(16.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp), content = content,
    )
}

/** The one button these pages use: ink when it is the main action, neutral otherwise. */
@Composable
internal fun CompanyButton(title: String, testTag: String, modifier: Modifier = Modifier, main: Boolean = false, enabled: Boolean = true, busy: Boolean = false, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val on = enabled && !busy
    val ink = (if (main) c.bgPrimary else c.textPrimary).let { if (on || busy) it else it.copy(alpha = 0.5f) }
    Row(
        modifier.heightIn(min = 44.dp).clip(CircleShape).background(if (!main) c.fillNeutral else if (on || busy) c.textPrimary else c.textTertiary)
            .clickable(enabled = on, role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }.padding(horizontal = 18.dp, vertical = 10.dp).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = ink)
        Text(title, color = ink, fontSize = 15.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
internal fun CompanySwitch(title: String, sub: String? = null, checked: Boolean, testTag: String, leading: (@Composable () -> Unit)? = null, onChange: (Boolean) -> Unit) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(vertical = 4.dp, horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        leading?.invoke()
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium)
            if (!sub.isNullOrEmpty()) Text(sub, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
        }
        Switch(checked, onChange, modifier = Modifier.semantics { contentDescription = title }.testTag(testTag), colors = officeSwitchColors())
    }
}

/** A value that is saved only when Save is pressed. [onSave] returns why it could not be saved, or null. */
@Composable
internal fun CompanyEdit(label: String, value: String, testTag: String, singleLine: Boolean = true, onSave: (String) -> String?) {
    var text by remember(value) { mutableStateOf(value) }
    var wrong by remember(value) { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        LibraryField(label, text, "", testTag, singleLine = singleLine) { text = it; wrong = null }
        wrong?.let { CompanyWrong(it) }
        if (text.trim() != value && text.isNotBlank()) CompanyButton("Save", "${testTag}Save") { wrong = onSave(text.trim()) }
    }
}

/** One field and its button. The text stays until [onAdd] took it. */
@Composable
internal fun CompanyAdd(placeholder: String, button: String, testTag: String, busy: Boolean = false, onAdd: (text: String, clear: () -> Unit) -> Unit) {
    var text by remember { mutableStateOf("") }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        LibraryField("", text, placeholder, testTag) { text = it }
        if (text.isNotBlank()) CompanyButton(button, "${testTag}Go", main = true, busy = busy) { onAdd(text.trim()) { text = "" } }
    }
}

@Composable
internal fun CompanyWrong(text: String) =
    Text(text, color = AllternitStatic.StatusError, fontSize = 13.sp, lineHeight = 18.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })

/** A notice above the page's bottom: something did not save, or did not work. */
@Composable
internal fun CompanyNotice(text: String, action: String, testTag: String, modifier: Modifier = Modifier, onAction: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).clip(RoundedCornerShape(16.dp)).background(c.bgPrimary).border(1.dp, c.borderStrong, RoundedCornerShape(16.dp))
            .padding(start = 14.dp, end = 8.dp, top = 8.dp, bottom = 8.dp).semantics { liveRegion = LiveRegionMode.Polite }.testTag(testTag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(text, color = c.textPrimary, fontSize = 14.sp, lineHeight = 19.sp, modifier = Modifier.weight(1f))
        CompanyButton(action, "${testTag}Action") { onAction() }
    }
}

/** A face for a seat: the bot's own when this account has it, the catalog's art, or a person's initials. */
@Composable
internal fun HolderFace(ctx: CompanyContext, holder: Holder?, size: Dp = 36.dp) {
    val c = AllternitTheme.colors
    if (holder?.isBot == true) {
        val real = holder.botId?.let { ctx.bots.bot(it) } ?: ctx.botNamed(holder.name)
        if (real != null) BotAvatar(real, size)
        else ArtFace(holder.name, holder.art ?: ctx.company.ownPlaceOf(null, holder.name)?.second?.art ?: ctx.catalog.teams.firstOrNull { nameOfLead(it, ctx.company::nameOf) == holder.name }?.art, size)
        return
    }
    Box(Modifier.size(size).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
        val initials = holder?.name.orEmpty().split(' ').filter { it.isNotBlank() }.take(2).joinToString("") { it.take(1).uppercase() }
        if (initials.isEmpty()) Icon(painterResource(DesignR.drawable.ph_user), null, tint = c.textSecondary, modifier = Modifier.size(size * 0.5f))
        else Text(initials, color = c.textPrimary, fontSize = (size.value * 0.36f).sp, fontWeight = FontWeight.SemiBold)
    }
}

/** A team's own look: its lead's, or its first bot's when nobody leads. */
@Composable
internal fun TeamFace(ctx: CompanyContext, t: CatalogTeam, size: Dp = 36.dp) = ArtFace(t.lead.ifEmpty { t.name }, ctx.catalog.artOf(t.art), size)

/** The bot that has a place, or the place's picture while there is none. */
@Composable
internal fun PlaceFace(ctx: CompanyContext, name: String, art: String, bot: String?, size: Dp = 36.dp) {
    val real = bot?.let { ctx.bots.bot(it) }
    if (real != null) BotAvatar(real, size) else ArtFace(name, ctx.catalog.artOf(art), size)
}

/** A bot nobody has made yet, drawn from the catalog's art. */
@Composable
internal fun ArtFace(name: String, art: String?, size: Dp = 36.dp) {
    val bot = remember(name, art) {
        BotRecord(buildJsonObject { put("id", "catalog:$name"); put("name", name); put("config", buildJsonObject { avatarOf(art)?.let { put("avatar", it) } }) })
    }
    BotAvatar(bot, size)
}
