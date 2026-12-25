package com.allternit.feature.shell.backdrop

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.feature.bots.BotAccentPalette
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotSaves
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.shell.look.PublishLookScreen
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

/** A bot's screen look: a Classic backdrop and an optional background colour (hex). */
internal data class BotStageLook(val variant: String, val color: String?)

/**
 * Reads and saves a bot's look (allternit-ai bot-look.ts + bot-look-save.ts, iOS BotLookStore).
 * Precedence: the Look sheet's choice being saved, then the synced `botProfile.stage`, then the
 * device-local copy (scope variant + colour) older builds wrote.
 */
internal object BotLookStore {
    /** The Look sheet's choice while it is being saved, shown live on the bot's own screen. */
    private val drafts = mutableStateMapOf<String, BotStageLook>()
    /** Device colours, read once per bot and kept live across readers. */
    private val localColors = mutableStateMapOf<String, String>()

    private fun colorKey(botId: String) = "appearance.stageColor.for.bot:$botId"
    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences("allternit_shell", Context.MODE_PRIVATE)

    /** Bots whose look is being taken off. */
    private val cleared = mutableStateMapOf<String, Boolean>()

    fun setDraft(botId: String, look: BotStageLook) { cleared.remove(botId); drafts[botId] = look }
    fun showNone(botId: String) { drafts.remove(botId); cleared[botId] = true }
    fun clearDraft(botId: String) { drafts.remove(botId); cleared.remove(botId) }

    private fun localColor(context: Context, botId: String): String? {
        localColors[botId]?.let { return it.ifEmpty { null } }
        val stored = BotAccentPalette.normalize(prefs(context).getString(colorKey(botId), null))
        localColors[botId] = stored ?: ""
        return stored
    }

    fun resolve(context: Context, backdrops: StageBackdropStore, bot: BotRecord): BotStageLook {
        drafts[bot.id]?.let { return it }
        val synced = bot.stageVariant.takeIf { cleared[bot.id] != true }
        if (synced != null && StageBackdrops.isVariant(synced)) return BotStageLook(synced, BotAccentPalette.normalize(bot.stageColor))
        return BotStageLook(backdrops.variantFor(BackdropSurface.Bot, BackdropScope.bot(bot.id)), localColor(context, bot.id))
    }

    /** The bot's own look for the Look panel: the open draft, else the synced `botProfile.stage`; null while it has neither. */
    fun stage(bot: BotRecord): BotStageLook? =
        drafts[bot.id] ?: bot.stageVariant?.takeIf { cleared[bot.id] != true && StageBackdrops.isVariant(it) }?.let { BotStageLook(it, BotAccentPalette.normalize(bot.stageColor)) }

    enum class SaveResult { Synced, DeviceOnly }

    /**
     * Saves (or, with null, clears) `botProfile.stage` only, for the Look panel: the old device keys
     * are never written there. [SaveResult.DeviceOnly] then means the account did not confirm it, and
     * nothing on this phone holds it: say so and let the person try again.
     */
    suspend fun saveStage(bot: BotRecord, look: BotStageLook?): SaveResult {
        try {
            val stage = if (look == null) JsonNull else buildJsonObject {
                put("variant", JsonPrimitive(look.variant))
                put("color", look.color?.let { JsonPrimitive(it) } ?: JsonNull)
            }
            // In turn with the bot's name and colours, so neither save drops the other.
            if (BotSaves.profile(bot.id, mapOf("stage" to stage)) is BotsResult.Failed) return SaveResult.DeviceOnly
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
