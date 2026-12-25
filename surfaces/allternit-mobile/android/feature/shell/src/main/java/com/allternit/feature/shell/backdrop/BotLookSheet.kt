package com.allternit.feature.shell.backdrop

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.bots.BotAccentPalette
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.shell.look.PublishLookScreen
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

/** A bot's screen look: a Classic backdrop and an optional background colour (hex). */
internal data class BotStageLook(val variant: String, val color: String?)

/**
 * Reads and saves a bot's look (allternit-ai bot-look.ts + bot-look-save.ts, iOS BotLookStore).
 * Precedence: the open Look sheet's draft, then the synced `botProfile.stage`, then the
 * device-local copy (scope variant + colour) kept for a backend that does not store `stage` yet.
 */
internal object BotLookStore {
    /** The Look sheet's unsaved choice, shown live on the bot's own screen. */
    private val drafts = mutableStateMapOf<String, BotStageLook>()
    /** Device colours, read once per bot and kept live across readers. */
    private val localColors = mutableStateMapOf<String, String>()

    private fun colorKey(botId: String) = "appearance.stageColor.for.bot:$botId"
    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences("allternit_shell", Context.MODE_PRIVATE)

    fun setDraft(botId: String, look: BotStageLook) { drafts[botId] = look }
    fun clearDraft(botId: String) { drafts.remove(botId) }

    private fun localColor(context: Context, botId: String): String? {
        localColors[botId]?.let { return it.ifEmpty { null } }
        val stored = BotAccentPalette.normalize(prefs(context).getString(colorKey(botId), null))
        localColors[botId] = stored ?: ""
        return stored
    }

    private fun setLocalColor(context: Context, botId: String, color: String?) {
        localColors[botId] = color ?: ""
        val edit = prefs(context).edit()
        if (color != null) edit.putString(colorKey(botId), color) else edit.remove(colorKey(botId))
        edit.apply()
    }

    fun resolve(context: Context, backdrops: StageBackdropStore, bot: BotRecord): BotStageLook {
        drafts[bot.id]?.let { return it }
        val synced = bot.stageVariant
        if (synced != null && StageBackdrops.isVariant(synced)) return BotStageLook(synced, BotAccentPalette.normalize(bot.stageColor))
        return BotStageLook(backdrops.variantFor(BackdropSurface.Bot, BackdropScope.bot(bot.id)), localColor(context, bot.id))
    }

    /** The bot's own look for the Look panel: the open draft, else the synced `botProfile.stage`; null while it has neither. */
    fun stage(bot: BotRecord): BotStageLook? =
        drafts[bot.id] ?: bot.stageVariant?.takeIf { StageBackdrops.isVariant(it) }?.let { BotStageLook(it, BotAccentPalette.normalize(bot.stageColor)) }

    enum class SaveResult { Synced, DeviceOnly }

    /**
     * Saves (or, with null, resets to Settings) this bot's look: the device copy first, then the
     * synced profile. [SaveResult.DeviceOnly] when the save failed or the server did not keep `stage`.
     */
    suspend fun save(context: Context, bot: BotRecord, look: BotStageLook?): SaveResult {
        StageBackdropStore.get(context).setOwn(BackdropScope.bot(bot.id), look?.variant)
        setLocalColor(context, bot.id, look?.color)
        return saveStage(bot, look)
    }

    /**
     * Saves (or, with null, clears) `botProfile.stage` only, for the Look panel: the old device keys
     * are never written there. [SaveResult.DeviceOnly] then means the account did not confirm it, and
     * nothing on this phone holds it: say so and let the person try again.
     */
    suspend fun saveStage(bot: BotRecord, look: BotStageLook?): SaveResult {
        try {
            val base = bot.profile ?: JsonObject(mapOf("displayName" to JsonPrimitive(bot.displayName)))
            val stage = if (look == null) JsonNull else buildJsonObject {
                put("variant", JsonPrimitive(look.variant))
                put("color", look.color?.let { JsonPrimitive(it) } ?: JsonNull)
            }
            val profile = JsonObject(base + ("stage" to stage))
            val body = JsonObject(mapOf("bot_profile" to profile, "config" to JsonObject(bot.config + ("botProfile" to profile))))
            if (BotsApi.updateAgent(bot.id, body) is BotsResult.Failed) return SaveResult.DeviceOnly
            if (look == null) return SaveResult.Synced
            // GAP (backend): until platform #3760 is live the saved profile comes back without `stage`.
            val fresh = when (val r = BotsApi.getAgent(bot.id)) { is BotsResult.Ok -> r.value; is BotsResult.Failed -> null }
            return if (fresh?.stageVariant != null) SaveResult.Synced else SaveResult.DeviceOnly
        } finally {
            clearDraft(bot.id)
        }
    }
}

/** The bot chat's backdrop (iOS BotChatSessionView background): the look's colour is the page, the look draws over it. */
@Composable
internal fun BotLookBackdrop(bot: BotRecord) {
    val stage = BotLookStore.stage(bot)
    PublishLookScreen(LookScreen(LookSurface.Bot, "bot:${bot.id}", listOf(bot.accentHex), botVariant = stage?.variant, botColor = stage?.color))
    // The Look draws its wallpaper behind the whole shell instead.
    if (LocalLookChrome.current.active) return
    val context = LocalContext.current
    val backdrops = remember(context) { StageBackdropStore.get(context) }
    val look = BotLookStore.resolve(context, backdrops, bot)
    val own = look.color?.let { BotAccentPalette.color(it) }
    when {
        own != null -> StageBackdrop(
            variant = look.variant, modifier = Modifier.fillMaxSize(), colors = listOf(bot.accentHex),
            veilColor = own, darkOverride = own.luminance() < 0.5f,
        )
        look.variant != "plain" -> StageBackdrop(variant = look.variant, modifier = Modifier.fillMaxSize(), colors = listOf(bot.accentHex))
    }
}

/**
 * The Look sheet (allternit-ai BotLookSheet.tsx, iOS BotLookSheet, Shell IA M4), opened from "Look"
 * in the bot's ⋯ menu: a background colour block on top and all 22 looks in three groups (Soft,
 * Pattern, Scene). Every choice shows live on the bot's screen behind the sheet (a draft); Save keeps
 * it for this bot and syncs it through `botProfile.stage`, Cancel puts the screen back.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun BotLookSheet(bot: BotRecord, onSaved: () -> Unit, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val backdrops = remember(context) { StageBackdropStore.get(context) }
    val start = remember(bot.id) { BotLookStore.resolve(context, backdrops, bot) }
    var variant by remember(bot.id) { mutableStateOf(start.variant.takeIf { v -> StageBackdrops.lookGroups.any { v in it.second } } ?: "plain") }
    var color by remember(bot.id) { mutableStateOf(start.color) }
    var hex by remember(bot.id) { mutableStateOf(start.color.orEmpty()) }
    var busy by remember { mutableStateOf(false) }

    LaunchedEffect(bot.id, variant, color) { BotLookStore.setDraft(bot.id, BotStageLook(variant, color)) }
    // Cancel, swipe-down and Save all end here: the draft never outlives the sheet.
    DisposableEffect(bot.id) { onDispose { BotLookStore.clearDraft(bot.id) } }

    fun commit(reset: Boolean) {
        busy = true
        scope.launch {
            val result = BotLookStore.save(context, bot, if (reset) null else BotStageLook(variant, color))
            busy = false
            if (result == BotLookStore.SaveResult.DeviceOnly) {
                Toast.makeText(context, "${bot.displayName}'s look is saved on this device only. It syncs once the server keeps looks.", Toast.LENGTH_LONG).show()
            }
            onSaved()
            onDismiss()
        }
    }

    LibrarySheet(
        title = "Look", testTag = "botLookSheet", onDismiss = onDismiss, barSubtitle = bot.displayName,
        leading = LibrarySheetAction("Cancel", testTag = "botLookCancel") { onDismiss() },
        trailing = LibrarySheetAction("Save", enabled = !busy, bold = true, testTag = "botLookSave") { commit(false) },
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            // Colour block.
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("Background colour", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                    StageBackdrops.lookColours.forEach { (swatch, name) ->
                        val on = color.equals(swatch, ignoreCase = true) || (color == null && swatch == null)
                        Box(
                            Modifier.size(44.dp).clip(CircleShape).testTag("botLookColour$name")
                                .clickable(role = Role.RadioButton) { color = swatch?.let { BotAccentPalette.normalize(it) }; hex = color.orEmpty() }
                                .semantics { contentDescription = name; selected = on },
                            contentAlignment = Alignment.Center,
                        ) {
                            Box(
                                Modifier.size(28.dp).clip(CircleShape)
                                    .background(swatch?.let { BotAccentPalette.color(it) } ?: c.bgPrimary)
                                    .border(if (on) 2.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle, CircleShape),
                            )
                        }
                    }
                }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).background(c.bgPrimary)
                        .border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(Modifier.size(18.dp).clip(CircleShape).background(color?.let { BotAccentPalette.color(it) } ?: c.borderStrong))
                    Text("Pick any colour", color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                    BasicTextField(
                        value = hex,
                        onValueChange = { v -> hex = v.take(7); BotAccentPalette.normalize(v)?.let { color = it } },
                        singleLine = true,
                        textStyle = TextStyle(color = c.textSecondary, fontSize = 13.sp, fontFamily = FontFamily.Monospace),
                        cursorBrush = SolidColor(c.textPrimary),
                        modifier = Modifier.size(width = 84.dp, height = 24.dp).testTag("botLookHex").semantics { contentDescription = "Background colour hex" },
                        decorationBox = { inner ->
                            Box(contentAlignment = Alignment.CenterEnd) {
                                if (hex.isEmpty()) Text("#RRGGBB", color = c.textTertiary, fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                                inner()
                            }
                        },
                    )
                }
            }
            // The 22 looks in three groups, four to a row.
            StageBackdrops.lookGroups.forEach { (label, ids) ->
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(label.uppercase(), color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.5.sp)
                    ids.filter { StageBackdrops.isVariant(it) }.chunked(4).forEach { row ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            row.forEach { id -> LookTile(id, on = variant == id, color = color, accent = bot.accentHex, modifier = Modifier.weight(1f)) { variant = id } }
                            repeat(4 - row.size) { Spacer(Modifier.weight(1f)) }
                        }
                    }
                }
            }
            Text(
                "Reset to Settings", color = c.textSecondary, fontSize = 13.sp,
                modifier = Modifier.heightIn(min = 44.dp).clickable(enabled = !busy, role = Role.Button) { commit(true) }
                    .padding(vertical = 12.dp).testTag("botLookReset"),
            )
        }
    }
}

@Composable
private fun LookTile(id: String, on: Boolean, color: String?, accent: String?, modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val base = color?.let { BotAccentPalette.color(it) }
    val name = StageBackdrops.name(id)
    Column(
        modifier.clickable(role = Role.RadioButton, onClick = onClick).testTag("botLook$id").semantics { contentDescription = name; selected = on },
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(
            Modifier.fillMaxWidth().aspectRatio(4f / 3f).clip(RoundedCornerShape(9.dp))
                .border(if (on) 2.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle, RoundedCornerShape(9.dp)),
        ) {
            StageBackdrop(
                variant = id, modifier = Modifier.fillMaxSize(), colors = listOf(accent), size = BackdropSize.Tile,
                still = true, veil = false, veilColor = base ?: c.bgPrimary, darkOverride = base?.let { it.luminance() < 0.5f },
            )
            if (on) {
                Box(
                    Modifier.align(Alignment.TopEnd).padding(4.dp).size(16.dp).clip(CircleShape).background(c.textPrimary),
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.bgPrimary, modifier = Modifier.size(10.dp)) }
            }
        }
        Text(
            name, color = if (on) c.textPrimary else c.textSecondary, fontSize = 10.5.sp,
            fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
    }
}
