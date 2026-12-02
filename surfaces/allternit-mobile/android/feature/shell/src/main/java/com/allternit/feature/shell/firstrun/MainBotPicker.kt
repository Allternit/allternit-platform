package com.allternit.feature.shell.firstrun

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.text.style.TextAlign
import com.allternit.core.design.BlockText
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * "Set up your main bot" (PLAN-1201 65, Desktop PrimaryBotSetupDialog phone layout, iOS MainBotSetupSheet): the dot-word
 * "MAIN BOT" and its chip, a large character stage, the look tiles, then the bots you already use and the ways to add one.
 * "Set up <Name>" applies the same [MeetMainBot.applyChoice] the first-run finish uses; "Not now" closes. Reaches the
 * Bots home through `BotsHost.mainBotPicker`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MainBotPickerSheet(onDismiss: () -> Unit, onDone: () -> Unit) {
    val c = setupColors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val model = remember { MeetYourBotsModel(context, scope) }
    val botsStore = remember { com.allternit.feature.bots.BotModeStore(context) }
    var saving by remember { mutableStateOf(false) }
    var finished by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var leadSheet by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(model) { model.loadRoster() }
    LaunchedEffect(finished) { if (finished) { delay(1400); onDone() } }
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    fun adopt(ids: List<String>) {
        leadSheet = null
        scope.launch { model.loadRoster(); ids.firstOrNull()?.let { model.mainChoice = MeetMainChoice.Bot(it) } }
    }
    when (leadSheet) {
        "vendor" -> com.allternit.feature.bots.VendorConnectSheet(offerMain = true, onDismiss = { leadSheet = null }) { first, main -> adopt(listOfNotNull(main ?: first)) }
        "new" -> com.allternit.feature.bots.NewBotSheet(store = botsStore, onBrowseTemplates = null, onDismiss = { leadSheet = null }, onCreated = { ids -> adopt(ids) })
        "import" -> com.allternit.feature.bots.ImportBotSheet(onDismiss = { leadSheet = null }) { ids -> adopt(ids) }
    }

    ModalBottomSheet(onDismissRequest = { if (!saving) onDismiss() }, sheetState = sheet, containerColor = c.bg) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().testTag("mainBotPicker")) {
            when {
                finished -> Column(Modifier.fillMaxWidth().height(260.dp).testTag("mainBotPickerDone"), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                    Box(Modifier.size(56.dp).clip(CircleShape).background(c.okBg), contentAlignment = Alignment.Center) { Text("\u2713", color = c.okFg, fontSize = 26.sp) }
                    Text("Main bot set", color = c.ink, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 14.dp).semantics { liveRegion = LiveRegionMode.Polite })
                    Text("Pinned to the top of the Bots rail.", color = c.sub, fontSize = 14.sp, modifier = Modifier.padding(top = 4.dp))
                }
                model.rosterState == MeetYourBotsModel.RosterState.Loading -> Box(Modifier.fillMaxWidth().height(200.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp, color = c.sub)
                }
                model.rosterState is MeetYourBotsModel.RosterState.Failed -> Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text("Couldn't load your bots. ${(model.rosterState as MeetYourBotsModel.RosterState.Failed).why}", color = c.sub, fontSize = 14.sp)
                    PickerButton("Try again", "mainBotPickerRetry", busy = false) { scope.launch { model.loadRoster() } }
                }
                else -> {
                    Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 4.dp)) {
                        SetupBody(model, onNew = { leadSheet = it })
                    }
                    error?.let {
                        Text(it, color = c.errFg, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp).semantics { liveRegion = LiveRegionMode.Polite })
                    }
                    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        PickerButton(if (saving) "Saving\u2026" else "Set up ${model.leader}", "mainBotPickerSave", busy = saving) {
                            saving = true
                            error = null
                            scope.launch {
                                try {
                                    model.applyMainChoice()
                                    saving = false
                                    finished = true
                                } catch (e: kotlinx.coroutines.CancellationException) {
                                    throw e
                                } catch (e: Exception) {
                                    saving = false
                                    error = (e as? SetupError)?.message?.takeIf { it.isNotBlank() } ?: "Couldn't set your main bot. Try again."
                                }
                            }
                        }
                        Text(
                            "Not now", color = c.sub, fontSize = 15.sp, textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag("mainBotPickerNotNow").clickable(enabled = !saving, role = Role.Button, onClickLabel = "Not now", onClick = onDismiss)
                                .padding(top = 12.dp),
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SetupBody(model: MeetYourBotsModel, onNew: (String) -> Unit) {
    val c = setupColors
    val choice = model.mainChoice
    Row(Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
        BlockText("MAIN BOT", height = 22.dp, color = c.ink)
        Text(
            "Bots \u00B7 main bot", color = c.sub, fontSize = 12.sp, maxLines = 1,
            modifier = Modifier.clip(CircleShape).background(c.fill).padding(horizontal = 10.dp, vertical = 5.dp),
        )
    }
    // The large character stage.
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.fill).padding(vertical = 18.dp).testTag("mainBotStage"), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        when (choice) {
            MeetMainChoice.Primary -> MeetLookTile("a", model.catalog, 128.dp, live = true)
            is MeetMainChoice.Look -> MeetLookTile(choice.id, model.catalog, 128.dp, live = true)
            is MeetMainChoice.Bot -> model.roster.firstOrNull { it.id == choice.id }?.let { MeetBotTile(it, 128.dp) } ?: MeetLookTile("a", model.catalog, 128.dp, live = true)
        }
        com.allternit.core.design.BotNameText(model.leader, color = c.ink, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
    Text(
        "Your main bot sits at the top of the Bots rail and is your first stop for anything.",
        color = c.sub, fontSize = 14.sp, lineHeight = 19.sp, modifier = Modifier.padding(top = 12.dp, bottom = 14.dp),
    )
    // Look tiles.
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.testTag("mainBotLooks")) {
        LookPick("A://", choice == MeetMainChoice.Primary, { model.mainChoice = MeetMainChoice.Primary }) { MeetLookTile("a", model.catalog, 52.dp, live = choice == MeetMainChoice.Primary) }
        model.catalog.looks.forEach { look ->
            val on = (choice as? MeetMainChoice.Look)?.id == look.id
            LookPick(look.label, on, {
                if (model.lookName.isEmpty() || model.catalog.looks.any { it.label == model.lookName }) model.lookName = look.label
                model.mainChoice = MeetMainChoice.Look(look.id, model.lookName)
            }) { MeetLookTile(look.id, model.catalog, 52.dp, live = on) }
        }
    }
    if (model.roster.isNotEmpty()) {
        OptionLabel("Bots you already use")
        model.roster.forEach { bot ->
            val on = (choice as? MeetMainChoice.Bot)?.id == bot.id
            OptionRow(bot.displayName, "Keeps its own memory and leads your team", on, "mainBotPick${bot.id}", { model.mainChoice = MeetMainChoice.Bot(bot.id) }) { MeetBotTile(bot, 40.dp) }
        }
    }
    OptionLabel("Bring your own")
    OptionRow("Connected bot", "Use a bot from another runtime", false, "mainBotVendor", { onNew("vendor") }) { OptionIcon(DesignR.drawable.ph_plugs_connected) }
    OptionRow("New bot", "Build one from scratch", false, "mainBotNew", { onNew("new") }) { OptionIcon(DesignR.drawable.ph_plus) }
    OptionRow("Import", "Bring a bot in from a file", false, "mainBotImport", { onNew("import") }) { OptionIcon(DesignR.drawable.ph_download_simple) }
}

@Composable
private fun LookPick(label: String, selected: Boolean, onClick: () -> Unit, tile: @Composable () -> Unit) {
    val c = setupColors
    Column(
        Modifier.width(70.dp).clickable(role = Role.RadioButton, onClick = onClick).semantics(mergeDescendants = true) { contentDescription = label + if (selected) ", selected" else "" },
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(Modifier.border(if (selected) 2.dp else 0.dp, if (selected) c.ink else Color.Transparent, RoundedCornerShape(16.dp)).padding(3.dp)) { tile() }
        com.allternit.core.design.BotNameText(label, fontSize = 11.5.sp, color = if (selected) c.ink else c.sub, maxLines = 1)
    }
}

@Composable
private fun OptionLabel(text: String) {
    Text(text.uppercase(), style = mono(11.5.sp, FontWeight.SemiBold), letterSpacing = 0.7.sp, color = setupColors.mut, modifier = Modifier.padding(top = 18.dp, bottom = 8.dp).semantics { heading() })
}

@Composable
private fun OptionIcon(res: Int) {
    val c = setupColors
    Box(Modifier.size(40.dp).clip(CircleShape).background(c.fill), contentAlignment = Alignment.Center) {
        Icon(painterResource(res), null, tint = c.sub, modifier = Modifier.size(20.dp))
    }
}

@Composable
private fun OptionRow(title: String, sub: String, selected: Boolean, tag: String, onClick: () -> Unit, icon: @Composable () -> Unit) {
    val c = setupColors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag(tag).clickable(role = Role.Button, onClickLabel = title, onClick = onClick).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        icon()
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            com.allternit.core.design.BotNameText(title, color = c.ink, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1)
            Text(sub, color = c.sub, fontSize = 12.5.sp, maxLines = 1)
        }
        if (selected) Text("\u2713", color = c.ink, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun PickerButton(title: String, testTag: String, busy: Boolean, onClick: () -> Unit) {
    val c = setupColors
    Row(
        Modifier.fillMaxWidth().height(48.dp).clip(CircleShape).background(c.ink)
            .clickable(enabled = !busy, onClickLabel = title, role = Role.Button, onClick = onClick).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = c.bg)
        Text(title, color = c.bg, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
}
