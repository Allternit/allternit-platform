package com.allternit.feature.bots.runtimes

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.ProviderLogoMark
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.bots.BotAvatar
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.allternit.core.design.R as DesignR

/*
 * The hybrid Runtime · Brain · Bot sheet (desktop BRIEF "Runtime·Brain·Bot selector = HYBRID",
 * m/selH.jsx; iOS RuntimeSheetView):
 *
 *   Bot row
 *   Runtime  4-column grid of the registry's choices (real logos, a kind badge Cloud / Plan / CLI),
 *            a "Set up" tile, and "All runtimes ›" that steps into the full list. A `cli` choice is
 *            never ready on the phone: "Needs a computer".
 *   Brain    only the picked runtime's models; the picked brain expands its thinking levels
 *            (RuntimeRegistry.thinkingFor).
 *   Footer   one summary line + Done.
 *
 * It reads and writes through the same [AgentLayersModel] / [LayersChange] the chips already use,
 * so a pick lands exactly where the old picker's did. The sheet never closes on a pick.
 */

private val Coral = Color(0xFFD9694F)

/** A choice starts this runtime: cloud is Allternit, a plan or CLI choice names its runtime (plans without one run on Allternit). */
internal fun runtimeIdOf(choice: RuntimeChoice): String = if (choice.kind == ChoiceKind.Cloud) "allternit" else choice.runtime ?: "allternit"

private fun kindLabel(kind: ChoiceKind) = when (kind) { ChoiceKind.Cloud -> "Cloud"; ChoiceKind.Plan -> "Plan"; ChoiceKind.Cli -> "CLI" }

/** Is a plan's brain among the signed-in brains? Plan brains come as `subs-<vendor>` or the vendor's CLI/provider id. */
internal fun planConnectedIn(brains: List<BrainOption>, plan: String): Boolean {
    val aliases = when (plan) {
        "claude" -> setOf("claude", "anthropic", "claude-cli")
        "chatgpt" -> setOf("chatgpt", "openai", "codex", "codex-cli")
        "gemini" -> setOf("gemini", "google", "gemini-cli")
        "kimi" -> setOf("kimi", "moonshot", "kimi-cli")
        "grok" -> setOf("grok", "xai")
        else -> setOf(plan)
    }
    return brains.any { it.access == "plan" && it.providerId.removePrefix("subs-") in aliases }
}

@Composable
fun RuntimeSheet(
    model: AgentLayersModel,
    onDismiss: () -> Unit,
    onChange: (LayersChange) -> Unit,
    modifier: Modifier = Modifier,
    note: String? = null,
    registryNotice: RegistryNotice? = null,
    brainsLoading: Boolean = false,
    signedIn: Boolean = true,
    /** The "Set up" tile and a not-ready plan tile. */
    onOpenConnections: (() -> Unit)? = null,
    /** Bot row tap (the bot's own page); null hides the chevron. */
    onPickBot: (() -> Unit)? = null,
    /** Show the Bot row (bot chats); a plain chat has none. */
    showBot: Boolean = true,
    extra: (@Composable () -> Unit)? = null,
    /** Start anywhere: the Computer row, shown first in a plain chat. */
    top: (@Composable () -> Unit)? = null,
    /** When set, the sheet shows this page (the shared device list) instead of the layers. */
    page: (@Composable () -> Unit)? = null,
    /** A Code terminal that can't switch its model (Claude Code, Codex): brain rows show but don't change. */
    brainsReadOnly: Boolean = false,
) {
    val c = AllternitTheme.colors
    val registry by RuntimeRegistry.state.collectAsState()
    val serverChoices by RuntimeRegistry.choices.collectAsState()
    val thinkingTable by RuntimeRegistry.thinking.collectAsState()
    val choices = remember(serverChoices, registry) { choicesOf(serverChoices, model.runtimes) }
    var showAll by remember { mutableStateOf(false) }
    var pickedChoiceId by remember { mutableStateOf<String?>(null) }
    var effort by remember { mutableStateOf(model.current.s("effort")) }

    fun readiness(ch: RuntimeChoice) = readinessOf(ch, signedIn) { planConnectedIn(model.brains, it) }
    val picked: RuntimeChoice? = choices.firstOrNull { it.id == pickedChoiceId }
        ?: choices.firstOrNull { runtimeIdOf(it) == model.runtimeId && readiness(it).isReady }
        ?: choices.firstOrNull { runtimeIdOf(it) == model.runtimeId }
    val planFilter = picked?.takeIf { it.kind == ChoiceKind.Plan }?.plan
    val brains = model.brains.filter { b ->
        fits(model.runtime, b.providerId) && (planFilter == null || planConnectedIn(listOf(b), planFilter))
    }

    fun pick(ch: RuntimeChoice) {
        pickedChoiceId = ch.id
        val r = model.runtimes.firstOrNull { it.id == runtimeIdOf(ch) } ?: return
        if (r.id != model.runtimeId) onChange(model.pickRuntime(r))
    }
    fun setEffort(level: String) {
        effort = level
        onChange(model.pickView(model.view).copy(botBrain = JsonObject(model.current + ("effort" to JsonPrimitive(level)))))
    }

    LibrarySheet(title = "", testTag = "runtimeSheet", onDismiss = onDismiss) {
        if (page != null) {
            Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp)) { page() }
        } else if (showAll) {
            AllRuntimes(choices, ::readiness, picked, onBack = { showAll = false }, onPick = { pick(it); showAll = false }, onSetUp = onOpenConnections)
        } else {
            Column(
                modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                top?.invoke()
                if (showBot) BotRow(model, onPickBot)
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        SectionTitle("Runtime", Modifier.weight(1f))
                        Row(
                            Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { showAll = true }.testTag("runtimeSheetAll"),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text("All runtimes", color = c.textSecondary, fontSize = 12.5.sp)
                            Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textSecondary, modifier = Modifier.size(10.dp))
                        }
                    }
                    registryNotice?.let { NoticeLine(it.message, "Try again", it.onRetry, warn = true) }
                    // A null entry is the "Set up" tile.
                    val tiles: List<RuntimeChoice?> = choices + listOf(null)
                    tiles.chunked(4).forEach { rowTiles ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            rowTiles.forEach { ch ->
                                if (ch == null) SetUpTile(Modifier.weight(1f)) { onOpenConnections?.invoke() }
                                else {
                                    val rd = readiness(ch)
                                    ChoiceTile(ch, rd, picked?.id == ch.id && rd.isReady, Modifier.weight(1f)) {
                                        if (rd.isReady) pick(ch) else if (ch.kind != ChoiceKind.Cli) onOpenConnections?.invoke()
                                    }
                                }
                            }
                            repeat(4 - rowTiles.size) { Box(Modifier.weight(1f)) }
                        }
                    }
                    // N19: the CLI requirement, said once for the group.
                    if (choices.any { it.kind == ChoiceKind.Cli }) Row(
                        Modifier.fillMaxWidth().testTag("runtimeSheetCliCaption"), verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("CLI runtimes run on your computer", color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (onOpenConnections != null) Text(
                            " · Connect", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.heightIn(min = 48.dp).wrapContentHeight(Alignment.CenterVertically).clickable(role = Role.Button) { onOpenConnections() },
                        )
                    }
                }
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionTitle("Brain")
                    if (brains.isEmpty()) {
                        if (brainsLoading) Text("Loading brains…", color = c.textSecondary, fontSize = 13.sp)
                        else NoticeLine("No brains for this runtime yet. Connect a plan, an API key or a local model.", if (onOpenConnections != null) "Open Connections" else null, onOpenConnections, warn = false)
                    } else {
                        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)) {
                            brains.forEach { b ->
                                BrainRow(
                                    b, selected = b.key == model.brainKey, levels = thinkingTable?.thinking(b.modelId), effort = effort,
                                    onPick = { if (!brainsReadOnly) onChange(model.pickBrain(b)) }, onEffort = ::setEffort,
                                )
                            }
                        }
                    }
                }
                note?.let { SwitchNote(it) }
                extra?.invoke()
            }
            Footer(model.sentence, onDismiss)
        }
    }
}

@Composable
private fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, modifier = modifier)
}

@Composable
private fun BotRow(model: AgentLayersModel, onPickBot: (() -> Unit)?) {
    val c = AllternitTheme.colors
    val record = model.bots.firstOrNull { it.id == model.botId }?.record
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)
            .then(if (onPickBot != null) Modifier.clickable(role = Role.Button) { onPickBot() } else Modifier)
            .padding(10.dp).semantics(mergeDescendants = true) { contentDescription = "Bot: ${model.botName}" }.testTag("runtimeSheetBot"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (record != null) BotAvatar(record, 32.dp)
        else Box(Modifier.size(32.dp).clip(CircleShape).background(Coral), contentAlignment = Alignment.Center) {
            Text(model.botName.take(1).uppercase(), color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.Bold)
        }
        Column(Modifier.weight(1f)) {
            Text("Bot", color = c.textTertiary, fontSize = 11.sp)
            Text(model.botName, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (onPickBot != null) Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
    }
}

@Composable
private fun KindBadge(kind: ChoiceKind) {
    val c = AllternitTheme.colors
    Text(
        kindLabel(kind).uppercase(), color = c.textSecondary, fontSize = 8.5.sp, fontWeight = FontWeight.Bold,
        modifier = Modifier.clip(RoundedCornerShape(50)).background(c.bgPanel).padding(horizontal = 5.dp, vertical = 1.5.dp),
    )
}

@Composable
private fun ChoiceMark(ch: RuntimeChoice, size: androidx.compose.ui.unit.Dp) {
    // Allternit Cloud is the Allternit logo like on web (runtimeLogo("cloud")); a missing logo is the neutral glyph.
    ProviderLogoMark(if (ch.kind == ChoiceKind.Cloud) "cloud" else ch.logo ?: ch.tool ?: ch.runtime ?: ch.plan?.let { "plan-$it" } ?: ch.id, size)
}

@Composable
private fun ChoiceTile(ch: RuntimeChoice, readiness: ChoiceReadiness, selected: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val needs = (readiness as? ChoiceReadiness.Needs)?.action
    val desc = "${ch.name}, ${kindLabel(ch.kind)}" + (needs?.let { ", $it" } ?: "")
    Column(
        // N19: only CLI tiles with no computer are muted; a plan tile that needs Connect looks tappable.
        modifier.heightIn(min = 48.dp).alpha(if (readiness.isReady || ch.kind != ChoiceKind.Cli) 1f else 0.55f)
            .clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)
            .border(1.5.dp, if (selected) Coral else Color.Transparent, RoundedCornerShape(14.dp))
            .clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .semantics(mergeDescendants = true) { contentDescription = desc; this.selected = selected }
            .padding(vertical = 8.dp, horizontal = 2.dp).testTag("runtimeSheet-${ch.id}"),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        ChoiceMark(ch, 34.dp)
        Text(ch.name, color = c.textPrimary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
        KindBadge(ch.kind)
        // "Needs a computer" is said once as a group caption under the grid, not in every CLI tile.
        if (ch.kind != ChoiceKind.Cli) needs?.let { Text(it, color = c.textTertiary, fontSize = 9.5.sp, maxLines = 1, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 2.dp)) }
    }
}

@Composable
private fun SetUpTile(modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(14.dp)).border(BorderStroke(1.dp, c.borderStrong), RoundedCornerShape(14.dp))
            .clickable(role = Role.Button) { onClick() }.semantics(mergeDescendants = true) { contentDescription = "Set up a runtime" }
            .padding(vertical = 8.dp).testTag("runtimeSheetSetUp"),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(Modifier.size(34.dp), contentAlignment = Alignment.Center) {
            Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
        }
        Text("Set up", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun BrainRow(
    b: BrainOption, selected: Boolean, levels: ThinkingLevels?, effort: String?,
    onPick: () -> Unit, onEffort: (String) -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onPick() }
                .semantics(mergeDescendants = true) { this.selected = selected }.testTag("runtimeSheetBrain-${b.key}"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f)) {
                Text(b.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(providerName(b.providerId), color = c.textTertiary, fontSize = 11.5.sp)
            }
            if (selected) Icon(painterResource(DesignR.drawable.ph_check), null, tint = Coral, modifier = Modifier.size(16.dp))
        }
        if (selected && levels != null && levels.levels.isNotEmpty()) {
            val current = effort?.takeIf { it in levels.levels } ?: levels.defaultLevel ?: levels.levels.first()
            Text(levels.term ?: "Thinking", color = c.textSecondary, fontSize = 11.5.sp)
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                levels.levels.forEach { lv ->
                    val on = lv == current
                    Text(
                        levels.label(lv), color = if (on) Color.White else c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium,
                        modifier = Modifier.heightIn(min = 36.dp).clip(RoundedCornerShape(50)).background(if (on) Coral else c.bgPanel)
                            .clickable(role = Role.RadioButton) { Haptics.perform(view, Haptics.Kind.Tap); onEffort(lv) }
                            .semantics { this.selected = on }.padding(horizontal = 12.dp, vertical = 9.dp).testTag("runtimeSheetEffort-$lv"),
                    )
                }
            }
        }
    }
}

@Composable
private fun AllRuntimes(
    choices: List<RuntimeChoice>, readiness: (RuntimeChoice) -> ChoiceReadiness, picked: RuntimeChoice?,
    onBack: () -> Unit, onPick: (RuntimeChoice) -> Unit, onSetUp: (() -> Unit)?,
) {
    val c = AllternitTheme.colors
    val ready = choices.filter { readiness(it).isReady }
    val more = choices.filter { !readiness(it).isReady }
    Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { onBack() }.testTag("runtimeSheetBack"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
            Text("Back", color = c.textPrimary, fontSize = 15.sp)
        }
        if (ready.isNotEmpty()) {
            SectionTitle("Ready")
            ready.forEach { ListRow(it, readiness(it), picked?.id == it.id) { onPick(it) } }
        }
        if (more.isNotEmpty()) {
            SectionTitle("Set up more")
            more.forEach { ch -> ListRow(ch, readiness(ch), false) { if (ch.kind != ChoiceKind.Cli) onSetUp?.invoke() } }
        }
    }
}

@Composable
private fun ListRow(ch: RuntimeChoice, readiness: ChoiceReadiness, selected: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val needs = (readiness as? ChoiceReadiness.Needs)?.action
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)
            .border(1.5.dp, if (selected) Coral else Color.Transparent, RoundedCornerShape(14.dp))
            .clickable(role = Role.Button) { onClick() }.padding(horizontal = 12.dp, vertical = 8.dp)
            .semantics(mergeDescendants = true) { this.selected = selected }.testTag("runtimeSheetRow-${ch.id}"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ChoiceMark(ch, 32.dp)
        Column(Modifier.weight(1f)) {
            Text(ch.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            needs?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp) }
        }
        KindBadge(ch.kind)
    }
}

@Composable
private fun Footer(summary: String, onDone: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(summary, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).testTag("runtimeSheetSummary"))
        Text(
            "Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.fillNeutral)
                .clickable(role = Role.Button) { onDone() }.padding(horizontal = 20.dp, vertical = 13.dp).testTag("runtimeSheetDone"),
        )
    }
}
