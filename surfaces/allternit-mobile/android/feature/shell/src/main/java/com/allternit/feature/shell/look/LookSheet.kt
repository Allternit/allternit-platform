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
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.CustomizeField
import com.allternit.core.design.CustomizeFold
import com.allternit.core.design.CustomizeHint
import com.allternit.core.design.CustomizeLabel
import com.allternit.core.design.CustomizeSeg
import com.allternit.core.design.CustomizeSwatches
import com.allternit.core.design.CustomizeSwitchRow
import com.allternit.core.design.CustomizeTextAction
import com.allternit.core.design.LookLogoStyle
import com.allternit.core.design.LookPanelTab
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.ThemeMode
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

/** The way back from a choice that turned the Look on. [key] is the screen, null for every screen; [restoreBot] puts a bot's drawn look back. */
internal class LookUndo(val key: String?, val restore: () -> Unit, val restoreBot: (() -> Unit)?)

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
    fun isSaving(botId: String) = waiting[botId]?.isActive == true
    private fun show(botId: String, look: BotStageLook?) { if (look != null) BotLookStore.setDraft(botId, look) else BotLookStore.showNone(botId) }

    fun save(context: Context, bot: BotRecord, look: BotStageLook?, delayMs: Long, onSaved: () -> Unit, onFail: (() -> Unit)? = null) {
        val app = context.applicationContext
        waiting.remove(bot.id)?.cancel()
        latest[bot.id] = look
        failed.remove(bot.id)
        if (onFail != null) onFailed.getOrPut(bot.id) { onFail }
        show(bot.id, look)
        waiting[bot.id] = scope.launch {
            delay(delayMs)
            val result = sending.getOrPut(bot.id) { Mutex() }.withLock {
                // Once it has started, a newer choice must not cut the request off half way.
                withContext(NonCancellable) { BotLookStore.saveStage(bot, look) }
            }
            val newer = latest[bot.id]
            // saveStage drops the draft; keep showing the choice until the bot is read again.
            if (newer != look) {
                show(bot.id, newer)
                return@launch
            }
            if (result == BotLookStore.SaveResult.DeviceOnly) {
                failed[bot.id] = true
                onFailed.remove(bot.id)?.invoke()
                Toast.makeText(app, "${bot.displayName}'s look was not saved to your account. Try again.", Toast.LENGTH_LONG).show()
            } else {
                onFailed.remove(bot.id)
                show(bot.id, look)
                onSaved()
            }
        }
    }
}

/** Held by the Customize sheet for all its tabs, so Undo stays when another tab is opened. */
internal class LookSession {
    var undo: LookUndo? by mutableStateOf(null)
}

/** Reads and writes one look: every screen's, or one screen's own. */
internal class LookEditing(
    val runtime: LookRuntime,
    val value: Look,
    val photo: LookPhoto?,
    /** Whether the Look is on for what is being edited. No control waits for it. */
    val showing: Boolean,
    /** Whether [value] is every screen's look. */
    val all: Boolean,
    val colors: List<String?>,
    /** A bot's drawn look lives on the bot, so nothing can be chosen until it has been read. */
    val waitingForBot: Boolean,
    /** Whether this screen's wallpaper is its own. */
    val ownWallpaper: Boolean,
    val patch: (JsonObject) -> Unit,
    val pickDrawn: (String) -> Unit,
    val pickColour: (String?) -> Unit,
    val turn: (Boolean) -> Unit,
    /** Only the wallpaper goes back to the one every screen has. */
    val followWallpaper: () -> Unit,
    val reset: () -> Unit,
)

/** [screen] null edits every screen. [bot] is the screen's bot when it is a bot's. */
@Composable
internal fun rememberLookEditing(session: LookSession, screen: LookScreen?, bot: BotRecord?, onBotSaved: () -> Unit): LookEditing {
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    val botNow by rememberUpdatedState(bot)
    val own = screen?.scope
    val ownBot = bot?.takeIf { own == "bot:${it.id}" }
    // The bot's look as it is now, so a choice shows before the account answers.
    val stage = ownBot?.let { BotLookStore.stage(it) }
    val shown = (screen ?: LookScreen(LookSurface.Home, null)).let { s ->
        if (ownBot == null) s else s.copy(botVariant = stage?.variant, botColor = stage?.color, colors = s.colors.ifEmpty { listOf(ownBot.accentHex) })
    }
    val doc = runtime.store.doc
    val resolved = runtime.store.resolve(shown)
    val value = if (own != null) resolved.look else doc.allLook
    val photo = if (value.wallpaper.photo) doc.photoList.firstOrNull { it.id == value.wallpaper.photoId } else null
    val showing = if (own != null) resolved.show else doc.allLook.on
    val waitingForBot = own?.startsWith("bot:") == true && ownBot == null

    DisposableEffect(ownBot?.id) { onDispose { ownBot?.id?.takeIf { !BotStageSaver.isSaving(it) }?.let { BotLookStore.clearDraft(it) } } }

    fun saveBot(look: BotStageLook?, delayMs: Long = BOT_SAVE_DELAY_MS, onFail: (() -> Unit)? = null) {
        val b = botNow ?: return
        BotStageSaver.save(context, b, look, delayMs, onBotSaved, onFail)
    }
    /** Before a choice that turns the Look on: keep the way back. Null while there is nothing to turn on. */
    fun offerUndo(): LookUndo? {
        if (showing || runtime.store.user !is LookStore.User.Known) return null
        val before = stage
        val putBotBack: () -> Unit = {
            ownBot?.let { b ->
                BotStageSaver.forgetFailure(b.id)
                if (BotLookStore.stage(b) != before) BotStageSaver.save(context, b, before, 0, onBotSaved)
            }
        }
        val next = LookUndo(own, runtime.store.snapshot(own), if (ownBot != null) putBotBack else null)
        if (session.undo == null || session.undo?.key != next.key) session.undo = next
        return next
    }
    /** A choice applies at once; while the Look is off it turns it on in the same write. */
    fun patch(p: JsonObject): LookUndo? {
        val back = offerUndo()
        val change = if (showing) p else JsonObject(p + ("on" to JsonPrimitive(true)))
        if (own != null) runtime.store.setScreen(own, change) else runtime.store.setAll(change)
        return back
    }
    fun LookUndo.onBotFail(): () -> Unit = { restore(); session.undo = null }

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
        session.undo = null
        if (own != null) runtime.store.setScreenOn(own, on) else runtime.store.setAll(lookPatch { on(on) })
    }
    fun followApp() {
        val scope = own ?: return
        session.undo = null
        val wasOn = doc.screens[scope]?.get("on") == JsonPrimitive(true)
        // A save that fails brings the bot's look back, so it has to be on again.
        if (stage != null) saveBot(null, delayMs = 0, onFail = { if (wasOn) runtime.store.setScreenOn(scope, true) })
        runtime.store.setScreen(scope, lookPatch { followWallpaper() })
        // With the Look off everywhere else, following the others means off here too.
        if (!doc.allLook.on) runtime.store.setScreenOn(scope, false)
    }
    fun reset() {
        if (own != null) {
            session.undo = null
            runtime.store.resetScreen(own)
            if (stage != null) saveBot(null, delayMs = 0)
            return
        }
        // The switch, the chosen wallpaper and "Show on" stay. The greeting is Home's, and Home's Reset takes it back.
        val kept = setOf("tune", "art", "glass", "text", "readable", "logo")
        runtime.store.setAll(JsonObject(DEFAULT_ALL.filterKeys { it in kept } + ("wallpaper" to JsonObject(mapOf("baseColor" to JsonNull)))))
    }

    return LookEditing(
        runtime, value, photo, showing, own == null, shown.colors, waitingForBot,
        ownWallpaper = own != null && runtime.store.hasOwnWallpaper(own, stage?.variant),
        patch = { patch(it) }, pickDrawn = ::pickDrawn, pickColour = ::pickColour, turn = ::turn,
        followWallpaper = ::followApp, reset = ::reset,
    )
}

/** Where the look is kept right now, in words. */
@Composable
internal fun LookSaveNote(editing: LookEditing, bot: BotRecord?) {
    val sync = editing.runtime.sync.state
    val note = when {
        editing.runtime.store.user !is LookStore.User.Known -> "Loading your account…"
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
    CustomizeHint(note, Modifier.testTag("lookSaveNote"))
}

/** The Undo line after the choice that turned the Look on. The sheet keeps it under every tab. */
@Composable
internal fun LookUndoBar(session: LookSession, modifier: Modifier = Modifier) {
    val back = session.undo ?: return
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            "Look is now on for ${if (back.key == null) "all screens" else "that screen only"}.",
            color = AllternitTheme.colors.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
        )
        CustomizeTextAction("Undo", "lookUndo") {
            session.undo = null
            back.restore()
            back.restoreBot?.invoke()
        }
    }
}

/** Customize > Look (allternit-ai LookTab): wallpaper, glass and logo for every screen. */
@Composable
internal fun LookTab(session: LookSession, section: LookPanelTab, onSection: (LookPanelTab) -> Unit) {
    val editing = rememberLookEditing(session, screen = null, bot = null, onBotSaved = {})
    CustomizeResetAction(editing.reset)
    CustomizeSwitchRow("Look on every screen", editing.showing, "lookOn", onChange = editing.turn)
    if (!editing.showing) CustomizeHint("Pick anything to turn Look on.")
    CustomizeSeg("Look settings", LookPanelTab.entries.map { it to it.name }, section, "lookTab", onPick = onSection)
    LookControls(editing, section)
    LookSaveNote(editing, bot = null)
}

/** One screen's own look (allternit-ai ScreenLook): the app's wallpaper or its own, with glass and logo in a closed fold. */
@Composable
internal fun ScreenLook(session: LookSession, screen: LookScreen, bot: BotRecord? = null, onBotSaved: () -> Unit = {}) {
    val editing = rememberLookEditing(session, screen, bot, onBotSaved)
    // Looking is not choosing: with the Look off, "Its own" only opens the choices.
    var browsing by remember(screen.scope) { mutableStateOf(false) }
    var part by remember(screen.scope) { mutableStateOf(LookPanelTab.Glass) }
    CustomizeResetAction { browsing = false; editing.reset() }
    val own = browsing || editing.ownWallpaper

    fun choose(next: Boolean) {
        if (next == own) return
        browsing = next && !editing.showing
        when {
            !next -> editing.followWallpaper()
            !editing.showing -> Unit
            // It starts as a copy of what is showing, so a later change for every screen leaves it alone.
            editing.photo != null -> editing.patch(lookPatch { photo(editing.photo.id) })
            else -> editing.pickDrawn(editing.value.wallpaper.variant)
        }
    }

    CustomizeLabel("Wallpaper")
    CustomizeSeg("Wallpaper", listOf(false to "Same as the app", true to "Its own"), own, "lookOwn", enabled = !editing.waitingForBot) { choose(it) }
    if (editing.waitingForBot) CustomizeHint("This bot is still loading. Try again in a moment.")
    if (!editing.showing) {
        if (editing.runtime.store.doc.allLook.on) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                CustomizeHint("Look is off on this screen.", Modifier.weight(1f))
                CustomizeTextAction("Turn on", "lookTurnOn") { editing.turn(true) }
            }
        } else if (own) CustomizeHint("Pick anything to turn Look on here.")
    }
    if (own) LookControls(editing, LookPanelTab.Wallpaper)
    CustomizeFold("Glass and logo for this screen", "", "lookFold") {
        CustomizeSwitchRow("Look on this screen", editing.showing, "lookOnScreen", onChange = editing.turn)
        CustomizeSeg("Glass or logo", listOf(LookPanelTab.Glass to "Glass", LookPanelTab.Logo to "Logo"), part, "lookPart") { part = it }
        LookControls(editing, part)
    }
    LookSaveNote(editing, bot)
}

/** Customize > Home: the greeting, which every screen shares. */
@Composable
internal fun LookGreeting(session: LookSession, home: LookScreen) {
    val editing = rememberLookEditing(session, screen = null, bot = null, onBotSaved = {})
    val store = editing.runtime.store
    val homeShowing = store.resolve(home).show
    CustomizeResetAction { store.setAll(lookPatch { greeting("") }) }
    CustomizeLabel("Greeting")
    CustomizeField(editing.value.greeting, "Greeting", "Changes with the day", "lookGreeting", LookLimits.GREETING) { typed ->
        val change = lookPatch { greeting(typed) }
        // Clearing it never turns anything on.
        if (typed.isEmpty() || homeShowing) store.setAll(change) else editing.patch(change)
    }
}

/** The controls of one section. While the Look is off a slider applies on release. */
@Composable
private fun LookControls(editing: LookEditing, section: LookPanelTab) {
    CompositionLocalProvider(LocalHoldSliders provides !editing.showing) {
        when (section) {
            LookPanelTab.Wallpaper -> key(editing.all) { WallpaperTab(editing) }
            LookPanelTab.Glass -> GlassTab(editing.value, editing.photo, editing.showing, editing.patch)
            LookPanelTab.Logo -> LogoTab(editing.value, editing.patch)
        }
    }
}

@Composable
private fun WallpaperTab(editing: LookEditing) {
    val runtime = editing.runtime
    val value = editing.value
    val chosen = editing.photo
    val photos = runtime.store.doc.photoList
    val showing = editing.showing
    val patch = editing.patch
    val pickDrawn = editing.pickDrawn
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

    CustomizeSeg("Wallpaper type", Source.entries.map { it to it.label }, source, "lookSource") { next ->
        if (next == source) return@CustomizeSeg
        browse = next
        // Looking is not choosing: with the Look off, only a pick turns it on.
        if (!showing) return@CustomizeSeg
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
    Preview(value, chosen, editing.colors)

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
        if (photos.isEmpty()) CustomizeHint("Add one to use it as your wallpaper.")
        if (busy) CustomizeHint("Preparing your photo…")
        error?.let { CustomizeHint(it) }
        if (photos.size >= LookLimits.PHOTOS) CustomizeHint("You have ${LookLimits.PHOTOS} photos. A new one replaces the oldest unused.")
        if (chosen != null) {
            CustomizeTextAction(if (removing) "Tap again to remove this photo" else "Remove this photo", "lookRemovePhoto") {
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
            if (label.isNotEmpty()) CustomizeLabel(label)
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
                            variant = id, modifier = Modifier.fillMaxSize(), colors = editing.colors, size = BackdropSize.Tile,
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
        CustomizeHint("Blurring a drawn look needs Android 12 or newer.")
    }
    SliderRow("Dim", value.tune.dim) { v -> patch(lookPatch { dim(v) }) }
    SliderRow(if (source == Source.Photo) "Moving light" else "Movement", value.tune.light) { v -> patch(lookPatch { light(v) }) }
    if (source != Source.Photo) {
        CustomizeLabel("Speed")
        CustomizeSeg("Speed", BackdropMotion.entries.map { it to it.name }, value.art.motion, "lookSpeed") { v -> patch(lookPatch { motion(v) }) }
        CustomizeHint("Still draws one frame. Reduce motion always wins.")
    }
    if (source == Source.Ascii) {
        CustomizeLabel("Colours")
        CustomizeSeg(
            "Colours", listOf(AsciiColourMode.Scene to "As designed", AsciiColourMode.Accent to "Bot's colour", AsciiColourMode.Mono to "Mono"),
            value.art.colour, "lookColours",
        ) { v -> patch(lookPatch { colour(v) }) }
        CustomizeLabel("Characters")
        CustomizeSeg(
            "Characters", listOf(AsciiCharMode.Design to "As designed", AsciiCharMode.Text to "Text", AsciiCharMode.Tiles to "Tiles"),
            value.art.chars, "lookChars",
        ) { v -> patch(lookPatch { chars(v) }) }
        CustomizeLabel("Character size")
        CustomizeSeg("Character size", AsciiCharSize.entries.map { it to it.name }, value.art.charSize, "lookCharSize") { v -> patch(lookPatch { charSize(v) }) }
        SliderRow("Density", (value.art.density * 10).roundToInt(), 4..16, shownValue = { "${it / 10.0}" }) { v -> patch(lookPatch { density(v / 10.0) }) }
        SliderRow("Veil", value.art.veil, 20..70) { v -> patch(lookPatch { veil(v) }) }
        CustomizeHint("The veil is a soft fade behind messages.")
    }
    if (source == Source.Classic) {
        CustomizeLabel("Background colour")
        CustomizeSwatches("Background colour", value.wallpaper.baseColor, StageBackdrops.lookColours, "lookColour", onPick = editing.pickColour)
    }
    if (editing.all) {
        CustomizeLabel("Show on")
        SURFACE_LABELS.forEach { (surface, label) ->
            CustomizeSwitchRow(label, value.surfaces[surface] == true, "lookShow${surface.raw}") { v -> patch(lookPatch { showOn(surface, v) }) }
        }
        CustomizeHint("Off shows the plain app colour there.")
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

    CustomizeSeg("Glass preset", GlassPreset.entries.map<GlassPreset, Pair<GlassPreset?, String>> { it to it.label }, if (showing) GlassPreset.of(value.glass) else null, "lookPreset") { preset ->
        if (preset != null) patch(lookPatch { glass(preset) })
    }
    CustomizeHint("Higher shows more of the wallpaper.")
    PHONE_PARTS.forEach { (part, label) -> SliderRow(label, value.glass[part] ?: 0) { v -> patch(lookPatch { glass(part, v) }) } }
    CustomizeLabel("Text")
    CustomizeSeg("Text", LookText.entries.map { it to it.name }, value.text, "lookText") { v -> patch(lookPatch { text(v) }) }
    CustomizeSwitchRow("Keep text readable", value.readable, "lookReadable") { v -> patch(lookPatch { readable(v) }) }
    CustomizeHint(
        if (!value.readable) "Off. Text can get hard to read."
        else {
            val names = PHONE_PARTS.filter { it.first in held }.joinToString { it.second }
            if (names.isEmpty()) "No change needed" else "Holding back: $names"
        },
    )
}

@Composable
private fun LogoTab(value: Look, patch: (JsonObject) -> Unit) {
    CustomizeLabel("Style")
    // Picking a style drops a custom colour, so the style shows as named.
    CustomizeSeg("Logo style", LookLogoStyle.entries.map { it to it.name }, value.logo.style, "lookLogo") { v -> patch(lookPatch { logoStyle(v); logoColor(null) }) }
    CustomizeLabel("Colour")
    CustomizeSwatches("Logo colour", value.logo.color, LOGO_COLOURS, "lookLogoColour") { v -> patch(lookPatch { logoColor(v) }) }
    SliderRow("Opacity", value.logo.opacity) { v -> patch(lookPatch { logoOpacity(v) }) }
}

// MARK: - Controls

@Composable
private fun Preview(value: Look, photo: LookPhoto?, colors: List<String?>) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    Box(
        Modifier.fillMaxWidth().aspectRatio(2f).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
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
private fun SliderRow(label: String, value: Int, range: IntRange = 0..100, shownValue: (Int) -> String = { "$it" }, onChange: (Int) -> Unit) {
    val c = AllternitTheme.colors
    val hold = LocalHoldSliders.current
    var draft by remember { mutableStateOf<Int?>(null) }
    val valueNow by rememberUpdatedState(value)
    val changeNow by rememberUpdatedState(onChange)
    val shown = draft ?: value
    val slider: @Composable (Modifier) -> Unit = { modifier ->
        Slider(
            value = shown.toFloat(),
            onValueChange = { v -> val next = v.roundToInt(); if (hold) draft = next else if (next != value) onChange(next) },
            onValueChangeFinished = {
                val last = draft
                draft = null
                if (last != null && last != valueNow) changeNow(last)
            },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            modifier = modifier.semantics { contentDescription = label },
            colors = SliderDefaults.colors(thumbColor = c.textPrimary, activeTrackColor = c.textPrimary, inactiveTrackColor = c.textPrimary.copy(alpha = 0.16f)),
        )
    }
    // Large text: the slider goes under its name, so neither is squeezed.
    if (LocalDensity.current.fontScale > 1.3f) Column {
        Row(Modifier.fillMaxWidth()) {
            Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f).padding(end = 8.dp))
            Text(shownValue(shown), color = c.textSecondary, fontSize = 13.sp)
        }
        slider(Modifier.fillMaxWidth())
    } else Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.width(100.dp))
        slider(Modifier.weight(1f))
        Text(shownValue(shown), color = c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.End, modifier = Modifier.width(32.dp))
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
