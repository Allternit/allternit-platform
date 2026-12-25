package com.allternit.feature.shell.look

import android.content.Context
import android.graphics.BitmapFactory
import android.os.Build
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.key
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookLogoStyle
import com.allternit.core.design.LookPanelTab
import com.allternit.core.design.LookPanelTarget
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.ThemeMode
import com.allternit.feature.bots.BotAccentPalette
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.settings.AppearancePrefs
import com.allternit.feature.shell.backdrop.AsciiCharMode
import com.allternit.feature.shell.backdrop.AsciiCharSize
import com.allternit.feature.shell.backdrop.AsciiColourMode
import com.allternit.feature.shell.backdrop.BackdropFamily
import com.allternit.feature.shell.backdrop.BackdropMotion
import com.allternit.feature.shell.backdrop.BackdropSize
import com.allternit.feature.shell.backdrop.BotLookStore
import com.allternit.feature.shell.backdrop.BotStageLook
import com.allternit.feature.shell.backdrop.StageBackdrop
import com.allternit.feature.shell.backdrop.StageBackdrops
import com.allternit.feature.shell.backdrop.parseHexInt
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** A colour is typed or tapped many times in a row; a bot is saved once it rests. */
private const val BOT_SAVE_DELAY_MS = 600L

/** The logo's own colours in the panel (allternit-ai LookLogoTab COLOURS). */
private val LOGO_COLOURS: List<Pair<String?, String>> = listOf(
    null to "From style", "#ffffff" to "White", "#8E8E8A" to "Grey", "#E8B84A" to "Gold", "#E07A3F" to "Orange", "#E5484D" to "Red",
    "#D6409F" to "Pink", "#8E6BE8" to "Violet", "#4C8DF6" to "Blue", "#2FB8A6" to "Teal", "#3DDC84" to "Green",
)

private val SURFACE_LABELS = listOf(
    LookSurface.Home to "Home", LookSurface.Bot to "Bot chats", LookSurface.Group to "Group chats",
    LookSurface.Project to "Projects", LookSurface.Code to "Code", LookSurface.Other to "Other views",
)

/** A phone has no side pane, so that slider is not shown; its saved value is left alone. */
private val PHONE_PARTS = listOf(
    LookPart.Rail to "Chat list", LookPart.Main to "Main view", LookPart.Composer to "Message box",
    LookPart.Cards to "Cards", LookPart.Menus to "Menus",
)

private enum class Source(val label: String) { Photo("Photo"), Ascii("ASCII"), Classic("Classic") }

/** The way back from a choice that turned the Look on. [botId]: a bot screen, with its drawn look as it was. */
private class LookUndo(val key: String?, val restore: () -> Unit, val botId: String?, val stage: BotStageLook?)

/** While the Look is off a slider applies on release, so dragging it back changes nothing. */
private val LocalHoldSliders = compositionLocalOf { false }

/** Saves a bot's drawn look and colour (`botProfile.stage`); they are not part of the Look document. */
private object BotStageSaver {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val waiting = mutableMapOf<String, Job>()
    private val latest = mutableMapOf<String, BotStageLook?>()
    /** Bots whose last save did not reach the account. */
    val failed = mutableStateMapOf<String, Boolean>()

    /** One request at a time per bot, so an Undo cannot be overtaken by the save it undoes. */
    private val sending = mutableMapOf<String, Mutex>()
    /** Takes back a choice that turned the Look on, if the bot's save fails. */
    private val onFailed = mutableMapOf<String, () -> Unit>()

    fun forgetFailure(botId: String) { onFailed.remove(botId) }

    fun save(context: Context, bot: BotRecord, look: BotStageLook?, delayMs: Long, onSaved: () -> Unit, onFail: (() -> Unit)? = null) {
        val app = context.applicationContext
        waiting.remove(bot.id)?.cancel()
        latest[bot.id] = look
        failed.remove(bot.id)
        if (onFail != null) onFailed.getOrPut(bot.id) { onFail }
        if (look != null) BotLookStore.setDraft(bot.id, look) else BotLookStore.clearDraft(bot.id)
        waiting[bot.id] = scope.launch {
            delay(delayMs)
            val result = sending.getOrPut(bot.id) { Mutex() }.withLock {
                // Once it has started, a newer choice must not cut the request off half way.
                withContext(NonCancellable) { BotLookStore.saveStage(bot, look) }
            }
            val newer = latest[bot.id]
            // saveStage drops the draft; keep showing the choice until the bot is read again.
            if (newer != look && newer != null) BotLookStore.setDraft(bot.id, newer)
            if (newer != look) return@launch
            if (result == BotLookStore.SaveResult.DeviceOnly) {
                failed[bot.id] = true
                onFailed.remove(bot.id)?.invoke()
                Toast.makeText(app, "${bot.displayName}'s look was not saved to your account. Try again.", Toast.LENGTH_LONG).show()
            } else {
                onFailed.remove(bot.id)
                if (look != null) BotLookStore.setDraft(bot.id, look)
                onSaved()
            }
        }
    }
}

/**
 * The Look sheet (allternit-ai LookPanel, phone presentation): Wallpaper, Glass and Logo, applied as
 * they are changed. [screen] is what "This screen" edits; [bot] is its bot when it is a bot's.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LookSheet(
    screen: LookScreen,
    bot: BotRecord?,
    tab: LookPanelTab,
    target: LookPanelTarget,
    onBotSaved: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    val look = LocalLookChrome.current
    // Half the screen or so, so the choices show on the screen behind as they are made; large text needs more.
    val share = if (LocalDensity.current.fontScale > 1.3f) 0.85f else 0.62f
    val tall = (LocalConfiguration.current.screenHeightDp * share).dp
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = look.fill(LookPart.Menus, c.bgPrimary),
        scrimColor = Color.Black.copy(alpha = 0.05f),
    ) {
        LookPanel(screen, bot, tab, target, onBotSaved, onDismiss, Modifier.heightIn(max = tall).navigationBarsPadding())
    }
}

/** The panel itself, also drawn inline in a project's Customize page ([onClose] null there). */
@Composable
internal fun LookPanel(
    screen: LookScreen,
    bot: BotRecord?,
    tab: LookPanelTab,
    target: LookPanelTarget,
    onBotSaved: () -> Unit,
    onClose: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    val chrome = LocalLookChrome.current
    var shownTab by remember(tab) { mutableStateOf(tab) }
    var picked by remember(target) { mutableStateOf(target) }

    val botNow by rememberUpdatedState(bot)
    val scopeId = screen.scope?.takeIf { !screen.opaque }
    val own = if (picked == LookPanelTarget.Screen) scopeId else null
    val ownBot = bot?.takeIf { own == "bot:${it.id}" }
    // The bot's look as it is now, so a choice shows before the account answers.
    val stage = bot?.let { BotLookStore.stage(it) }
    val shown = if (bot == null) screen else screen.copy(
        botVariant = stage?.variant, botColor = stage?.color, colors = screen.colors.ifEmpty { listOf(bot.accentHex) },
    )
    val doc = runtime.store.doc
    val resolved = runtime.store.resolve(if (scopeId == null) LookScreen(LookSurface.Home, null) else shown)
    val value = if (own != null) resolved.look else doc.allLook
    val photo = if (value.wallpaper.photo) doc.photoList.firstOrNull { it.id == value.wallpaper.photoId } else null

    // Whether the Look is on for what is being edited. No control waits for it.
    val showing = if (own != null) resolved.show else doc.allLook.on
    var undo by remember { mutableStateOf<LookUndo?>(null) }

    fun saveBot(look: BotStageLook?, delayMs: Long = BOT_SAVE_DELAY_MS, onFail: (() -> Unit)? = null) {
        val b = botNow ?: return
        BotStageSaver.save(context, b, look, delayMs, onBotSaved, onFail)
    }
    DisposableEffect(bot?.id) { onDispose { bot?.id?.let { BotLookStore.clearDraft(it) } } }

    /** Before a choice that turns the Look on: keep the way back. Null while there is nothing to turn on. */
    fun offerUndo(): LookUndo? {
        if (showing || runtime.store.user !is LookStore.User.Known) return null
        val next = LookUndo(own, runtime.store.snapshot(own), ownBot?.id, ownBot?.let { BotLookStore.stage(it) })
        if (undo == null || undo?.key != next.key) undo = next
        return next
    }
    /** A choice applies at once; while the Look is off it turns it on in the same write. */
    fun patch(p: JsonObject): LookUndo? {
        val back = offerUndo()
        val change = if (showing) p else JsonObject(p + ("on" to JsonPrimitive(true)))
        if (own != null) runtime.store.setScreen(own, change) else runtime.store.setAll(change)
        return back
    }
    fun LookUndo.onBotFail(): () -> Unit = { restore(); undo = null }

    // A bot's drawn look lives on the bot, so nothing can be chosen until it has been read.
    val waitingForBot = own?.startsWith("bot:") == true && ownBot == null

    fun pickDrawn(variant: String) {
        if (waitingForBot) return
        val back = patch(lookPatch { drawnLook(variant, value.wallpaper.baseColor) })
        if (ownBot != null) saveBot(BotStageLook(variant, value.wallpaper.baseColor), onFail = back?.onBotFail())
    }
    fun pickColour(colour: String?) {
        if (waitingForBot) return
        if (own == null || ownBot == null) {
            patch(lookPatch { baseColor(colour) })
            return
        }
        val back = offerUndo()
        if (back != null) runtime.store.setScreenOn(own, true)
        saveBot(BotStageLook(value.wallpaper.variant, colour), onFail = back?.onBotFail())
    }
    fun turn(on: Boolean) {
        undo = null
        if (own != null) runtime.store.setScreenOn(own, on) else runtime.store.setAll(lookPatch { on(on) })
    }
    fun undoTurnOn() {
        val back = undo ?: return
        undo = null
        back.restore()
        val b = botNow?.takeIf { it.id == back.botId } ?: return
        BotStageSaver.forgetFailure(b.id)
        if (BotLookStore.stage(b) != back.stage) saveBot(back.stage, delayMs = 0)
    }
    fun reset() {
        if (own != null) {
            runtime.store.resetScreen(own)
            if (ownBot != null) saveBot(null, delayMs = 0)
            return
        }
        // The switch, the chosen wallpaper and "Show on" stay.
        val kept = setOf("tune", "art", "glass", "text", "readable", "logo", "greeting")
        runtime.store.setAll(JsonObject(DEFAULT_ALL.filterKeys { it in kept } + ("wallpaper" to JsonObject(mapOf("baseColor" to JsonNull)))))
    }

    // Large text: the footer scrolls with the choices, so they keep their room.
    val roomy = LocalDensity.current.fontScale <= 1.3f
    val edge = if (onClose == null) 0.dp else 16.dp
    val footer: @Composable () -> Unit = {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (scopeId != null) {
                Seg("Apply to", listOf(LookPanelTarget.All to "All screens", LookPanelTarget.Screen to "This screen"), picked, "lookTarget") { picked = it }
            } else {
                Hint("This screen follows All screens.")
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                val sync = runtime.sync.state
                val note = when {
                    runtime.store.user !is LookStore.User.Known -> "Loading your account…"
                    bot != null && BotStageSaver.failed[bot.id] == true -> "${bot.displayName}'s look was not saved. Pick it again."
                    sync is LookSyncState.OnDevice -> "Saved on this device. " + when (sync.reason) {
                        LookDeviceReason.SignedOut -> "Sign in to sync it."
                        LookDeviceReason.Offline -> "You are offline. It syncs when you reconnect."
                        LookDeviceReason.Unavailable -> "Your account could not be reached."
                        LookDeviceReason.StorageFull -> "Your file storage is full, so the photo stays here."
                        LookDeviceReason.Photo -> "Your account could not accept this photo."
                    }
                    sync == LookSyncState.Saving -> "Saving…"
                    else -> "Saved"
                }
                Text(note, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.weight(1f))
                TextAction("Reset", "lookReset") { reset() }
            }
        }
    }

    Column(modifier.fillMaxWidth().testTag("lookPanel")) {
        Row(Modifier.fillMaxWidth().padding(horizontal = edge), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            val where = if (own != null) "this screen" else "all screens"
            Column(Modifier.weight(1f)) {
                Text("Look", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
                Hint("${if (showing) "On" else "Off"} for $where")
            }
            LookSwitch(showing, "Look on $where", "lookOn") { turn(it) }
            if (onClose != null) {
                Box(
                    Modifier.size(44.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onClose).testTag("lookClose")
                        .semantics { contentDescription = "Close" },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_x), null, tint = c.textPrimary, modifier = Modifier.size(16.dp)) }
            }
        }
        Box(Modifier.padding(horizontal = edge, vertical = 4.dp)) {
            Seg("Look settings", LookPanelTab.entries.map { it to it.name }, shownTab, "lookTab") { shownTab = it }
        }
        Column(
            Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = edge, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (!showing) Hint("Pick anything to turn Look on.")
            // The wallpaper is behind the screen on show; anywhere else gets a small picture of it.
            if (onClose == null || !chrome.active || (own != null && runtime.screens.current.scope != own)) Preview(value, photo, shown.colors)
            if (waitingForBot) Hint("This bot is still loading. Try again in a moment.")
            CompositionLocalProvider(LocalHoldSliders provides !showing) {
                when (shownTab) {
                    LookPanelTab.Wallpaper -> key(own) {
                        WallpaperTab(runtime, value, photo, doc.photoList, shown.colors, own == null, showing, { patch(it) }, ::pickDrawn, ::pickColour)
                    }
                    LookPanelTab.Glass -> GlassTab(value, photo, showing) { patch(it) }
                    LookPanelTab.Logo -> LogoTab(value, own == null) { patch(it) }
                }
            }
            if (!roomy) footer()
        }
        undo?.let { back ->
            Row(Modifier.fillMaxWidth().padding(horizontal = edge), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "Look is now on for ${if (back.key == null) "all screens" else "that screen only"}.",
                    color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f),
                )
                TextAction("Undo", "lookUndo") { undoTurnOn() }
            }
        }
        if (roomy) Box(Modifier.padding(horizontal = edge, vertical = 8.dp)) { footer() }
    }
}

@Composable
private fun WallpaperTab(
    runtime: LookRuntime,
    value: Look,
    chosen: LookPhoto?,
    photos: List<LookPhoto>,
    colors: List<String?>,
    all: Boolean,
    showing: Boolean,
    patch: (JsonObject) -> Unit,
    pickDrawn: (String) -> Unit,
    pickColour: (String?) -> Unit,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var removing by remember(chosen?.id) { mutableStateOf(false) }
    var pickedFor by remember { mutableStateOf<LookStore.User?>(null) }
    val patchNow by rememberUpdatedState(patch)

    val drawn = if (StageBackdrops.family(value.wallpaper.variant) == BackdropFamily.Ascii) Source.Ascii else Source.Classic
    // A type being looked through: nothing to select in it yet, or the Look is off.
    var browse by remember(value.wallpaper.photo, value.wallpaper.variant) { mutableStateOf<Source?>(null) }
    val source = browse ?: if (value.wallpaper.photo) Source.Photo else drawn

    // The system photo picker: no permission to ask for.
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        val owner = pickedFor
        if (uri == null || owner == null) return@rememberLauncherForActivityResult
        busy = true
        error = null
        scope.launch {
            try {
                val prepared = LookImages.prepare(context, uri)
                val added = runtime.store.addPhoto(owner, LookImages.name(context, uri), prepared)
                patchNow(lookPatch { photo(added.id) })
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = e.message ?: "This photo could not be added."
            } finally {
                busy = false
            }
        }
    }
    fun add() {
        pickedFor = runtime.store.user
        picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
    }

    Seg("Wallpaper type", Source.entries.map { it to it.label }, source, "lookSource") { next ->
        if (next == source) return@Seg
        browse = next
        // Looking is not choosing: with the Look off, only a pick turns it on.
        if (!showing) return@Seg
        if (next == Source.Photo) {
            val id = photos.firstOrNull { it.id == value.wallpaper.photoId }?.id ?: photos.lastOrNull()?.id
            if (id != null) patch(lookPatch { photo(id) })
        } else {
            pickDrawn(
                if (drawn.label == next.label) value.wallpaper.variant
                else StageBackdrops.list(if (next == Source.Ascii) BackdropFamily.Ascii else BackdropFamily.Classic).first().id,
            )
        }
    }

    if (source == Source.Photo) {
        Grid(photos.map { it.id } + "", 4) { id, cell ->
            if (id.isEmpty()) {
                Box(
                    cell.aspectRatio(4f / 3f).clip(RoundedCornerShape(9.dp)).border(1.dp, c.borderStrong, RoundedCornerShape(9.dp))
                        .clickable(enabled = !busy, role = Role.Button) { add() }.testTag("lookAddPhoto").semantics { contentDescription = "Add a photo" },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textPrimary, modifier = Modifier.size(18.dp)) }
            } else {
                val item = photos.first { it.id == id }
                val isOn = chosen?.id == id
                val name = item.name.ifBlank { "Photo" }
                Box(
                    cell.aspectRatio(4f / 3f).clip(RoundedCornerShape(9.dp)).background(c.fillNeutral)
                        .border(if (isOn) 2.dp else 1.dp, if (isOn) c.textPrimary else c.borderSubtle, RoundedCornerShape(9.dp))
                        .clickable(role = Role.RadioButton) { patch(lookPatch { photo(id) }) }
                        .semantics { contentDescription = name; selected = isOn },
                ) {
                    rememberThumb(runtime, id)?.let { Image(it, null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
                }
            }
        }
        if (photos.isEmpty()) Hint("Add one to use it as your wallpaper.")
        if (busy) Hint("Preparing your photo…")
        error?.let { Hint(it) }
        if (photos.size >= LookLimits.PHOTOS) Hint("You have ${LookLimits.PHOTOS} photos. A new one replaces the oldest unused.")
        if (chosen != null) {
            TextAction(if (removing) "Tap again to remove this photo" else "Remove this photo", "lookRemovePhoto") {
                if (removing) runtime.store.removePhoto(chosen.id) else removing = true
            }
        }
    } else {
        val groups = if (source == Source.Ascii) listOf("" to StageBackdrops.ascii.map { it.id }) else StageBackdrops.lookGroups
        val base = value.wallpaper.baseColor?.takeIf { source == Source.Classic }?.let { Color(parseHexInt(it)) }
        // As many columns as the longest word of a name allows, so no name is broken or cut.
        val measurer = rememberTextMeasurer()
        val nameStyle = LocalTextStyle.current.merge(TextStyle(fontSize = 11.sp, fontWeight = FontWeight.SemiBold))
        val longest = with(LocalDensity.current) {
            groups.flatMap { it.second }.flatMap { StageBackdrops.name(it).split(' ') }
                .maxOfOrNull { measurer.measure(it, nameStyle).size.width }?.toDp() ?: 0.dp
        }
        groups.forEach { (label, ids) ->
            if (label.isNotEmpty()) Label(label)
            BoxWithConstraints(Modifier.fillMaxWidth()) {
            val columns = ((maxWidth + 8.dp) / (maxOf(longest, 56.dp) + 8.dp)).toInt().coerceIn(1, 4)
            Grid(ids.filter { StageBackdrops.isVariant(it) }, columns) { id, cell ->
                val isOn = value.wallpaper.variant == id
                val name = StageBackdrops.name(id)
                Column(
                    cell.clickable(role = Role.RadioButton) { pickDrawn(id) }.testTag("lookTile$id").semantics { contentDescription = name; selected = isOn },
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Box(
                        Modifier.fillMaxWidth().aspectRatio(4f / 3f).clip(RoundedCornerShape(9.dp))
                            .border(if (isOn) 2.dp else 1.dp, if (isOn) c.textPrimary else c.borderSubtle, RoundedCornerShape(9.dp)),
                    ) {
                        StageBackdrop(
                            variant = id, modifier = Modifier.fillMaxSize(), colors = colors, size = BackdropSize.Tile,
                            still = true, veil = false, veilColor = base ?: c.bgPrimary, darkOverride = base?.let { it.luminance() < 0.5f },
                        )
                    }
                    Text(name, color = if (isOn) c.textPrimary else c.textSecondary, fontSize = 11.sp, fontWeight = if (isOn) FontWeight.SemiBold else FontWeight.Normal)
                }
            }
            }
        }
    }

    // Below Android 12 a drawn look cannot be blurred; a photo is blurred here, ahead of time.
    if (source == Source.Photo || Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        SliderRow("Blur", value.tune.blur) { v -> patch(lookPatch { blur(v) }) }
    } else {
        Hint("Blurring a drawn look needs Android 12 or newer.")
    }
    SliderRow("Dim", value.tune.dim) { v -> patch(lookPatch { dim(v) }) }
    SliderRow(if (source == Source.Photo) "Moving light" else "Movement", value.tune.light) { v -> patch(lookPatch { light(v) }) }
    if (source != Source.Photo) {
        Label("Speed")
        Seg("Speed", BackdropMotion.entries.map { it to it.name }, value.art.motion, "lookSpeed") { v -> patch(lookPatch { motion(v) }) }
        Hint("Still draws one frame. Reduce motion always wins.")
    }
    if (source == Source.Ascii) {
        Label("Colours")
        Seg(
            "Colours", listOf(AsciiColourMode.Scene to "As designed", AsciiColourMode.Accent to "Bot's colour", AsciiColourMode.Mono to "Mono"),
            value.art.colour, "lookColours",
        ) { v -> patch(lookPatch { colour(v) }) }
        Label("Characters")
        Seg(
            "Characters", listOf(AsciiCharMode.Design to "As designed", AsciiCharMode.Text to "Text", AsciiCharMode.Tiles to "Tiles"),
            value.art.chars, "lookChars",
        ) { v -> patch(lookPatch { chars(v) }) }
        Label("Character size")
        Seg("Character size", AsciiCharSize.entries.map { it to it.name }, value.art.charSize, "lookCharSize") { v -> patch(lookPatch { charSize(v) }) }
        SliderRow("Density", (value.art.density * 10).roundToInt(), 4..16, shownValue = { "${it / 10.0}" }) { v -> patch(lookPatch { density(v / 10.0) }) }
        SliderRow("Veil", value.art.veil, 20..70) { v -> patch(lookPatch { veil(v) }) }
        Hint("The veil is a soft fade behind messages.")
    }
    if (source == Source.Classic) {
        Label("Background colour")
        Swatches("Background colour", value.wallpaper.baseColor, StageBackdrops.lookColours, pickColour)
        HexField("Background colour hex", value.wallpaper.baseColor, pickColour)
    }
    if (all) {
        Label("Show on")
        SURFACE_LABELS.forEach { (surface, label) ->
            val isOn = value.surfaces[surface] == true
            Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(label, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f).padding(end = 8.dp))
                LookSwitch(isOn, label, "lookShow${surface.raw}") { v -> patch(lookPatch { showOn(surface, v) }) }
            }
        }
        Hint("Off shows the plain app colour there.")
    } else {
        Hint("“Show on” is set under All screens.")
    }
}

@Composable
private fun GlassTab(value: Look, photo: LookPhoto?, showing: Boolean, patch: (JsonObject) -> Unit) {
    // The tone and floor the shell works with (LookHost.lookFrame).
    val savedDark = when (AppearancePrefs.mode) {
        ThemeMode.Light -> false
        ThemeMode.Dark -> true
        ThemeMode.System -> isSystemInDarkTheme()
    }
    val themeDark = if (value.text == LookText.Auto) savedDark else value.text == LookText.Light
    val tone = photo?.tone ?: LookTones.ofLook(value.wallpaper.variant, value.wallpaper.baseColor, themeDark)
    val held = frost(value, tone, LookTones.usesDarkTheme(value.text, tone)).held

    Seg("Glass preset", GlassPreset.entries.map<GlassPreset, Pair<GlassPreset?, String>> { it to it.label }, if (showing) GlassPreset.of(value.glass) else null, "lookPreset") { preset ->
        if (preset != null) patch(lookPatch { glass(preset) })
    }
    Hint("Higher shows more of the wallpaper.")
    PHONE_PARTS.forEach { (part, label) -> SliderRow(label, value.glass[part] ?: 0) { v -> patch(lookPatch { glass(part, v) }) } }
    Label("Text")
    Seg("Text", LookText.entries.map { it to it.name }, value.text, "lookText") { v -> patch(lookPatch { text(v) }) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 8.dp)) {
            Text("Keep text readable", color = c.textPrimary, fontSize = 14.sp)
            Hint(
                if (!value.readable) "Off. Text can get hard to read."
                else {
                    val names = PHONE_PARTS.filter { it.first in held }.joinToString { it.second }
                    if (names.isEmpty()) "No change needed" else "Holding back: $names"
                },
            )
        }
        LookSwitch(value.readable, "Keep text readable", "lookReadable") { v -> patch(lookPatch { readable(v) }) }
    }
}

@Composable
private fun LogoTab(value: Look, all: Boolean, patch: (JsonObject) -> Unit) {
    val c = AllternitTheme.colors
    Label("Style")
    // Picking a style drops a custom colour, so the style shows as named.
    Seg("Logo style", LookLogoStyle.entries.map { it to it.name }, value.logo.style, "lookLogo") { v -> patch(lookPatch { logoStyle(v); logoColor(null) }) }
    Label("Colour")
    Swatches("Logo colour", value.logo.color, LOGO_COLOURS) { v -> patch(lookPatch { logoColor(v) }) }
    SliderRow("Opacity", value.logo.opacity) { v -> patch(lookPatch { logoOpacity(v) }) }
    if (!all) {
        Hint("The greeting is set under All screens.")
        return
    }
    Label("Greeting")
    GreetingField(value.greeting) { v -> patch(lookPatch { greeting(v) }) }
}

/** Applied on Done or when the field is left, not per keystroke. */
@Composable
private fun GreetingField(saved: String, onApply: (String) -> Unit) {
    val c = AllternitTheme.colors
    var draft by remember { mutableStateOf<String?>(null) }
    val savedNow by rememberUpdatedState(saved)
    val applyNow by rememberUpdatedState(onApply)
    fun apply() {
        val typed = draft ?: return
        draft = null
        if (typed != savedNow) applyNow(typed)
    }
    // Closing the sheet or leaving the tab also leaves the field.
    DisposableEffect(Unit) { onDispose { apply() } }
    val focus = LocalFocusManager.current
    val shown = draft ?: saved
    Box(Modifier.fillMaxWidth().heightIn(min = 44.dp).border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
        BasicTextField(
            value = shown,
            onValueChange = { v -> draft = v.take(LookLimits.GREETING) },
            singleLine = true,
            textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp),
            cursorBrush = SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { apply(); focus.clearFocus() }),
            modifier = Modifier.fillMaxWidth().onFocusChanged { if (!it.isFocused) apply() }
                .testTag("lookGreeting").semantics { contentDescription = "Greeting" },
            decorationBox = { inner ->
                Box {
                    if (shown.isEmpty()) Text("Changes with the day", color = c.textTertiary, fontSize = 14.sp)
                    inner()
                }
            },
        )
    }
}

// MARK: - Controls

@Composable
private fun Preview(value: Look, photo: LookPhoto?, colors: List<String?>) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    Box(
        Modifier.fillMaxWidth().aspectRatio(16f / 7f).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
            .semantics { contentDescription = "Wallpaper preview" },
    ) {
        if (photo != null) {
            rememberThumb(runtime, photo.id)?.let { Image(it, null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
        } else {
            val base = value.wallpaper.baseColor?.let { Color(parseHexInt(it)) }
            StageBackdrop(
                variant = value.wallpaper.variant, modifier = Modifier.fillMaxSize(), colors = colors, size = BackdropSize.Compact,
                still = true, veil = false, veilColor = base ?: c.bgPrimary, darkOverride = base?.let { it.luminance() < 0.5f },
            )
        }
        if (value.tune.dim > 0) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = value.tune.dim / 100f)))
    }
}

/** A small copy of a stored photo, or null while it loads and when it cannot be had. */
@Composable
private fun rememberThumb(runtime: LookRuntime, id: String): ImageBitmap? {
    val image by produceState<ImageBitmap?>(null, id, runtime.store.user, runtime.sync.connections) {
        val jpeg = runtime.sync.loadPhoto(id) ?: return@produceState
        value = withContext(Dispatchers.Default) {
            BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, BitmapFactory.Options().apply { inSampleSize = 4 })?.asImageBitmap()
        }
    }
    return image
}

@Composable
private fun Label(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
}

@Composable
private fun Hint(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp)
}

@Composable
private fun TextAction(text: String, tag: String, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 44.dp).clickable(role = Role.Button, onClick = onClick).testTag(tag), contentAlignment = Alignment.CenterStart) {
        Text(text, color = AllternitTheme.colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** One choice of several. A choice that no longer fits its line goes to the next one, so no label is cut. */
@Composable
private fun <T> Seg(label: String, options: List<Pair<T, String>>, selectedValue: T, tag: String, onPick: (T) -> Unit) {
    val c = AllternitTheme.colors
    FillRows(Modifier.fillMaxWidth().semantics { contentDescription = label }, 4.dp) {
        options.forEachIndexed { index, (value, text) ->
            val isOn = value == selectedValue
            Box(
                Modifier.heightIn(min = 40.dp).clip(RoundedCornerShape(10.dp))
                    .background(if (isOn) c.fillNeutral else Color.Transparent)
                    .border(1.dp, if (isOn) c.textPrimary else c.borderSubtle, RoundedCornerShape(10.dp))
                    .clickable(role = Role.RadioButton) { onPick(value) }.testTag("$tag$index")
                    .semantics { selected = isOn }.padding(horizontal = 10.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) { Text(text, color = if (isOn) c.textPrimary else c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.Center) }
        }
    }
}

/** Rows of items at their natural width or more: each row is filled, and nothing is squeezed narrower than its text. */
@Composable
private fun FillRows(modifier: Modifier, gap: Dp, content: @Composable () -> Unit) {
    Layout(content, modifier) { items, constraints ->
        val space = gap.roundToPx()
        val width = constraints.maxWidth
        val rows = mutableListOf<MutableList<Pair<Measurable, Int>>>()
        var used = 0
        items.forEach { item ->
            val natural = item.maxIntrinsicWidth(Constraints.Infinity).coerceAtMost(width)
            if (rows.isEmpty() || used + space + natural > width) {
                rows.add(mutableListOf(item to natural))
                used = natural
            } else {
                rows.last().add(item to natural)
                used += space + natural
            }
        }
        val placed = rows.map { row ->
            val spare = (width - space * (row.size - 1) - row.sumOf { it.second }) / row.size
            row.map { (item, natural) -> item.measure(Constraints(minWidth = natural + spare, maxWidth = natural + spare)) }
        }
        val height = placed.sumOf { row -> row.maxOf { it.height } } + space * (placed.size - 1).coerceAtLeast(0)
        layout(width, height) {
            var y = 0
            placed.forEach { row ->
                var x = 0
                row.forEach { it.placeRelative(x, y); x += it.width + space }
                y += row.maxOf { it.height } + space
            }
        }
    }
}

@Composable
private fun LookSwitch(checked: Boolean, label: String, tag: String, onChange: (Boolean) -> Unit) {
    val c = AllternitTheme.colors
    Switch(
        checked = checked, onCheckedChange = onChange,
        modifier = Modifier.testTag(tag).semantics { contentDescription = label },
        colors = SwitchDefaults.colors(
            checkedTrackColor = c.textPrimary, checkedThumbColor = c.bgPrimary,
            uncheckedTrackColor = c.fillNeutral, uncheckedThumbColor = c.textSecondary, uncheckedBorderColor = c.borderStrong,
        ),
    )
}

@Composable
private fun SliderRow(label: String, value: Int, range: IntRange = 0..100, shownValue: (Int) -> String = { "$it" }, onChange: (Int) -> Unit) {
    val c = AllternitTheme.colors
    val hold = LocalHoldSliders.current
    var draft by remember { mutableStateOf<Int?>(null) }
    val valueNow by rememberUpdatedState(value)
    val changeNow by rememberUpdatedState(onChange)
    val shown = draft ?: value
    Column {
        Row(Modifier.fillMaxWidth()) {
            Text(label, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f).padding(end = 8.dp))
            Text(shownValue(shown), color = c.textSecondary, fontSize = 12.sp)
        }
        Slider(
            value = shown.toFloat(),
            onValueChange = { v -> val next = v.roundToInt(); if (hold) draft = next else if (next != value) onChange(next) },
            onValueChangeFinished = {
                val last = draft
                draft = null
                if (last != null && last != valueNow) changeNow(last)
            },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = label },
            colors = SliderDefaults.colors(thumbColor = c.textPrimary, activeTrackColor = c.textPrimary, inactiveTrackColor = c.fillNeutral),
        )
    }
}

/** [items] in rows of [columns], each cell the same width. */
@Composable
private fun Grid(items: List<String>, columns: Int, cell: @Composable (item: String, modifier: Modifier) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items.chunked(columns).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { cell(it, Modifier.weight(1f)) }
                repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Swatches(label: String, selectedValue: String?, options: List<Pair<String?, String>>, onPick: (String?) -> Unit) {
    val c = AllternitTheme.colors
    FlowRow(Modifier.fillMaxWidth().semantics { contentDescription = label }, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        options.forEach { (swatch, name) ->
            val isOn = selectedValue.equals(swatch, ignoreCase = true)
            Box(
                Modifier.size(44.dp).clip(CircleShape).clickable(role = Role.RadioButton) { onPick(swatch) }
                    .semantics { contentDescription = name; selected = isOn },
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier.size(28.dp).clip(CircleShape)
                        .background(swatch?.let { Color(parseHexInt(it)) } ?: c.bgPrimary)
                        .border(if (isOn) 2.dp else 1.dp, if (isOn) c.textPrimary else c.borderStrong, CircleShape),
                )
            }
        }
    }
}

/** Any colour, typed as a hex value. */
@Composable
private fun HexField(label: String, value: String?, onPick: (String?) -> Unit) {
    val c = AllternitTheme.colors
    var typed by remember(value) { mutableStateOf(value.orEmpty()) }
    Box(Modifier.fillMaxWidth().heightIn(min = 44.dp).border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
        BasicTextField(
            value = typed,
            onValueChange = { v ->
                val next = v.take(7)
                if (next != typed && next.length == 7) BotAccentPalette.normalize(next)?.let { onPick(it) }
                typed = next
            },
            singleLine = true,
            textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp),
            cursorBrush = SolidColor(c.textPrimary),
            modifier = Modifier.fillMaxWidth().testTag("lookHex").semantics { contentDescription = label },
            decorationBox = { inner ->
                Box {
                    if (typed.isEmpty()) Text("Any colour: #RRGGBB", color = c.textTertiary, fontSize = 14.sp)
                    inner()
                }
            },
        )
    }
}
