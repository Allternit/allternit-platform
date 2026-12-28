package com.allternit.feature.bots

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.CustomizeField
import com.allternit.core.design.CustomizeHint
import com.allternit.core.design.CustomizeLabel
import com.allternit.core.design.CustomizeLinkRow
import com.allternit.core.design.CustomizeSwatches
import com.allternit.core.design.CustomizeTextAction
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * Saves to one bot, one at a time: its profile holds its name, colours and drawn look together, so two saves on
 * the way at once would drop each other's change (allternit-ai bot-profile-save.ts).
 */
object BotSaves {
    /** Used from the main thread only. */
    private val turns = mutableMapOf<String, Mutex>()

    /** Puts [fields] on the profile as the account has it now; a null takes a field off. */
    suspend fun profile(botId: String, fields: Map<String, JsonElement>): BotsResult<Unit> = change(botId) { now ->
        val next = now.withProfile(fields)
        JsonObject(mapOf("bot_profile" to (next.profile ?: JsonObject(emptyMap())), "config" to next.config))
    }

    suspend fun avatar(botId: String, avatar: JsonElement): BotsResult<Unit> =
        change(botId) { now -> JsonObject(mapOf("config" to JsonObject(now.config + ("avatar" to avatar)))) }

    private suspend fun change(botId: String, body: (BotRecord) -> JsonObject): BotsResult<Unit> =
        turns.getOrPut(botId) { Mutex() }.withLock {
            when (val now = BotsApi.getAgent(botId)) {
                is BotsResult.Ok ->
                    if (now.value.id.isEmpty()) BotsResult.Failed("Couldn't load this bot. Try again.")
                    else BotsApi.updateAgent(botId, body(now.value))
                is BotsResult.Failed -> now
            }
        }
}

/**
 * A bot's name and colours as they are changed in Customize: shown at once, saved once they rest, and put back when
 * they do not reach the account. It outlives the sheet, so closing it loses nothing.
 */
object BotIdentitySaver {
    private const val REST_MS = 600L
    private val WORDS = mapOf("displayName" to "name", "accentColor" to "accent colour", "bannerColor" to "banner colour")

    private class Open {
        /** What the account has, for every part being edited. */
        val saved = mutableMapOf<String, JsonElement>()
        val waiting = mutableMapOf<String, JsonElement>()
        var timer: Job? = null
        var sending = 0
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val open = mutableMapOf<String, Open>()

    /** What went wrong with a bot's last save, in words. */
    val problems = mutableStateMapOf<String, String>()

    fun change(store: BotModeStore, bot: BotRecord, fields: Map<String, JsonElement>, delayMs: Long = REST_MS) {
        val job = open.getOrPut(bot.id) { Open() }
        fields.keys.forEach { key -> job.saved.getOrPut(key) { bot.profile?.get(key) ?: if (key == "displayName") JsonPrimitive(bot.displayName) else JsonNull } }
        job.waiting.putAll(fields)
        problems.remove(bot.id)
        store.showProfile(bot.id, fields)
        job.timer?.cancel()
        job.timer = scope.launch {
            delay(delayMs)
            // In its own coroutine, so a newer change cannot cut a save off half way.
            scope.launch { send(store, bot.id, job) }
        }
    }

    /** Reset: the colours. The name and picture are the bot itself, not how it looks. */
    fun resetColours(store: BotModeStore, bot: BotRecord) {
        val fields = buildMap<String, JsonElement> {
            if (!bot.accentHex.equals(BotAccentPalette.GRAPHITE, ignoreCase = true)) put("accentColor", JsonPrimitive(BotAccentPalette.GRAPHITE))
            if (bot.bannerHex != null) put("bannerColor", JsonNull)
        }
        if (fields.isNotEmpty()) change(store, bot, fields, 0)
    }

    private suspend fun send(store: BotModeStore, botId: String, job: Open) {
        val sent = job.waiting.toMap()
        if (sent.isEmpty()) return
        job.waiting.clear()
        job.sending++
        val name = store.bot(botId)?.displayName ?: "This bot"
        when (BotSaves.profile(botId, sent)) {
            is BotsResult.Ok -> {
                job.saved.putAll(sent)
                store.showProfile(botId, sent.filterKeys { it !in job.waiting })
            }
            is BotsResult.Failed -> {
                // A part changed again meanwhile is still on its way, so it stays as it is shown.
                store.showProfile(botId, job.saved.filterKeys { it in sent && it !in job.waiting })
                val parts = sent.keys.mapNotNull { WORDS[it] }
                problems[botId] = "$name's ${parts.joinToString(" and ")} ${if (parts.size > 1) "were" else "was"} not saved to your account. What was there before is back. Try again."
            }
        }
        job.sending--
        if (job.waiting.isEmpty() && job.sending == 0 && open[botId] === job) open.remove(botId)
    }
}

/** The header band's own colour (`botProfile.bannerColor`, drawn on the web and Desktop); null for this bot's default. */
val BotRecord.bannerHex: String? get() = profile.str("bannerColor")?.trim()?.takeIf { it.isNotEmpty() }

private val ACCENTS: List<Pair<String?, String>> = BotAccentPalette.swatches.filter { it.first != BotAccentPalette.LEGACY_TAN }

/** allternit-ai BANNER_SWATCHES. */
private val BANNERS: List<Pair<String?, String>> = listOf<Pair<String?, String>>(null to "Default") + com.allternit.feature.projects.bannerSwatches

/** Customize > a bot, first part: who it is (allternit-ai BotTab Identity). [locked]: signed out. */
@Composable
fun BotIdentityControls(bot: BotRecord, store: BotModeStore, locked: Boolean) {
    var picture by remember { mutableStateOf(false) }
    var tooShort by remember(bot.id) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        BotAvatar(bot, 64.dp)
        Column(Modifier.weight(1f)) {
            CustomizeField(bot.displayName, "Bot name", "Name", "customizeBotName", 60, enabled = !locked) { typed ->
                val name = typed.trim()
                tooShort = name.length < 2
                if (!tooShort && name != bot.displayName) BotIdentitySaver.change(store, bot, mapOf("displayName" to JsonPrimitive(name)), 0)
            }
            CustomizeTextAction("Change picture", "customizeBotPicture", enabled = !locked) { picture = true }
        }
    }
    if (tooShort) CustomizeHint("A name needs at least 2 characters.")
    BotIdentitySaver.problems[bot.id]?.let {
        Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
    }

    fun setAccent(hex: String?) { if (hex != null) BotIdentitySaver.change(store, bot, mapOf("accentColor" to JsonPrimitive(hex))) }
    val accent = bot.accentHex ?: BotAccentPalette.GRAPHITE
    CustomizeLabel("Accent colour")
    CustomizeSwatches("Accent colour", accent, ACCENTS, "customizeBotAccent", enabled = !locked) { setAccent(it) }
    // A colour of your own can be too light or too dark to read. The swatches are always allowed.
    if (BotAccentPalette.normalize(accent) != null && BotAccentPalette.swatches.none { it.first.equals(accent, ignoreCase = true) }) {
        val check = remember(accent) { BotAccentPalette.check(accent) }
        if (!check.ok) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            CustomizeHint(if (check.failsOn == "white") "Too light to read in the light theme." else "Too dark to read in the dark theme.", Modifier.weight(1f))
            check.fix?.let { fix -> CustomizeTextAction("Use nearest", "customizeBotAccentFix", enabled = !locked) { setAccent(fix) } }
        }
    }
    CustomizeLabel("Banner colour")
    CustomizeSwatches("Banner colour", bot.bannerHex, BANNERS, "customizeBotBanner", enabled = !locked) { hex ->
        BotIdentitySaver.change(store, bot, mapOf("bannerColor" to (hex?.let { JsonPrimitive(it) } ?: JsonNull)))
    }
    if (picture) BotPictureSheet(bot, store, onDismiss = { picture = false })
}

/** Customize > a bot, last part: the rest of the bot is in its own editor. */
@Composable
fun BotEditorLink(bot: BotRecord, store: BotModeStore, backend: ChatBackend?, locked: Boolean) {
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    CustomizeLinkRow("Handle, tagline, job and tools", DesignR.drawable.ph_pencil_simple, "customizeBotEditor", enabled = !locked) { open = true }
    if (open) EditBotSheet(bot.id, onDismiss = { open = false }, backend = backend) {
        open = false
        scope.launch { store.refreshAgents() }
    }
}

/** The bot's picture on its own: the same picker as Create bot, saved with Save. */
@Composable
private fun BotPictureSheet(bot: BotRecord, store: BotModeStore, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val model = remember { BotLookModel() }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        model.configure(bot.config["avatar"], bot.accentHex ?: BotAccentPalette.GRAPHITE, bot.displayName, VendorGroupTurn.binding(bot.id)?.takeIf { it.isVendor }?.vendor)
    }
    val picked = model.avatar?.takeIf { model.dirty }
    LibrarySheet(
        "Change picture", "customizeBotPictureSheet", onDismiss = onDismiss,
        leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction(if (saving) "Saving" else "Save", enabled = picked != null && !saving && !model.busy && !model.blocked, bold = true, testTag = "customizeBotPictureSave") {
            if (picked != null) {
                saving = true
                error = null
                scope.launch {
                    when (val r = BotSaves.avatar(bot.id, picked)) {
                        is BotsResult.Ok -> {
                            // The account also keeps a copy of its own; best effort, as in Create bot.
                            model.syncAsset(bot.id)
                            store.refreshAgents()
                            saving = false
                            onDismiss()
                        }
                        is BotsResult.Failed -> { saving = false; error = "The picture was not saved. ${r.message}" }
                    }
                }
            }
        },
    ) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            (error ?: model.error)?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
            BotLookEditor(model)
        }
    }
}
