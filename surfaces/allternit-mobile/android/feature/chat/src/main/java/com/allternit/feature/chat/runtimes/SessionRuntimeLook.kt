package com.allternit.feature.chat.runtimes

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import com.allternit.core.data.Prefs
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatSendRequest
import com.allternit.feature.chat.ChatViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/*
 * SessionRuntimeLook (Runtime views everywhere, steps 18 and 19; plan D1; iOS SessionRuntimeLook.swift is the reference).
 *
 * ONE host that draws a chat's transcript as its runtime's own screen ([RuntimeLookView]) over the real chat, which
 * stays mounted underneath (remounting would reload the session and stop a running reply). Bot chats, plain chats and
 * Code threads all use it, so the gate and the default live here.
 *
 * The switch is ONE cycling icon in the header's white capsule ([SessionRuntimeSwitchIcons]), like the List, Grid,
 * Deck button: the icon shows the view the next tap gives and its label reads "Show as <view>". A second cycling icon
 * (Terminal, Desktop) shows only while the Runtime view is on and the runtime has both looks. There is no Split on a
 * phone and no rail tab.
 *
 * How the runtime is found ([findSessionRuntime]): the session's `metadata.runtime`, then its source harness matched
 * against the registry (id, tool, aliases); a chat with no session yet uses the runtime the composer picked; a bot
 * chat falls back to the runtime of its brain.
 *
 * Choice order: this screen's tap, the bot's saved view, the runtime-wide choice in DataStore, then the default
 * (Runtime when the runtime has a look).
 */

/** The runtime a chat runs on, or null for the native Allternit chat. [runtimes] is the registry list. */
fun findSessionRuntime(
    runtimes: List<RuntimeEntry>,
    /** `metadata.runtime` of the session. */
    sessionRuntime: String?,
    /** `metadata.sourceRef.harness` of the session. */
    sourceHarness: String?,
    /** A chat with no session yet: the runtime the composer picked (ChatRuntime.runtimeId). */
    pickedRuntime: String?,
    hasSession: Boolean,
    /** A bot chat: the runtime of the bot's brain. */
    botRuntime: RuntimeEntry? = null,
): RuntimeEntry? {
    fun byId(id: String?): RuntimeEntry? {
        if (id.isNullOrEmpty() || id == "allternit") return null
        val key = id.lowercase()
        return runtimes.firstOrNull { it.id.lowercase() == key } ?: runtimes.firstOrNull { r -> r.aliases.any { it.lowercase() == key } }
    }
    byId(sessionRuntime)?.let { return it }
    val harness = sourceHarness?.takeIf { it.isNotEmpty() && it != "gizzi-tui" }?.lowercase()
    if (harness != null) {
        runtimes.firstOrNull { r ->
            r.id.lowercase() == harness || r.tool?.lowercase() == harness || r.legacyHarness?.lowercase() == harness ||
                r.aliases.any { it.lowercase() == harness } || r.toolAliases.any { it.lowercase() == harness }
        }?.let { return it }
    }
    if (!hasSession) byId(pickedRuntime)?.let { return it }
    return botRuntime?.takeIf { it.id != "allternit" }
}

/** The looks a runtime has, in order: terminal then desktop. */
fun lookNamesOf(runtime: RuntimeEntry?): List<String> =
    listOfNotNull("terminal".takeIf { runtime?.terminal != null }, "desktop".takeIf { runtime?.desktop != null })

/**
 * The view and look state of one chat screen. [botView] and [botLook] are a bot's saved choice (its saved view wins over
 * the runtime-wide one); [onSave] lets a bot write its tap back to its own config.
 */
@Stable
class SessionRuntimeLookModel internal constructor(
    val runtime: RuntimeEntry?,
    private val botView: String?,
    private val botLook: String?,
    private val prefs: Prefs,
    private val scope: CoroutineScope,
    private val onSave: State<((view: String, look: String) -> Unit)?>,
) {
    private var viewChoice by mutableStateOf<String?>(null)
    private var lookChoice by mutableStateOf<String?>(null)
    private var storedView by mutableStateOf<String?>(null)
    private var storedLook by mutableStateOf<String?>(null)

    val looks: List<String> get() = lookNamesOf(runtime)
    val hasLook: Boolean get() = looks.isNotEmpty()

    private fun key(kind: String) = "runtimeLook.$kind.${runtime?.id}"

    internal suspend fun load() {
        if (runtime == null) return
        runCatching {
            storedView = prefs.string(key("view")).first()
            storedLook = prefs.string(key("look")).first()
        }
    }

    /** "runtime" or "allternit". Split is not offered on a phone: a saved Split shows Runtime. */
    val view: String
        get() {
            if (!hasLook) return "allternit"
            val v = viewChoice ?: botView ?: storedView ?: "runtime"
            return if (v == "allternit") "allternit" else "runtime"
        }

    val look: String
        get() {
            val want = lookChoice ?: botLook ?: storedLook ?: runtime?.lookDefault ?: "terminal"
            return if (want in looks) want else looks.firstOrNull() ?: "terminal"
        }

    /** True while the runtime's screen is drawn over the chat. */
    val showsRuntime: Boolean get() = runtime != null && view == "runtime" && runtime.tokens(look) != null

    val nextView: String get() = if (view == "runtime") "allternit" else "runtime"
    val nextLook: String get() = if (looks.size > 1) (if (look == "terminal") "desktop" else "terminal") else look

    fun cycleView() = set(nextView, look)
    fun cycleLook() = set(view, nextLook)

    private fun set(view: String, look: String) {
        if (runtime == null) return
        viewChoice = view
        lookChoice = look
        storedView = view
        storedLook = look
        scope.launch { runCatching { prefs.setString(key("view"), view); prefs.setString(key("look"), look) } }
        onSave.value?.invoke(view, look)
    }
}

/**
 * The model for the chat on screen. Pass the runtime from [findSessionRuntime]; it is rebuilt (the tap resets) when the
 * runtime, the bot's saved view or look change.
 */
@Composable
fun rememberSessionRuntimeLook(
    runtime: RuntimeEntry?,
    botView: String? = null,
    botLook: String? = null,
    onSave: ((view: String, look: String) -> Unit)? = null,
): SessionRuntimeLookModel {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val save = rememberUpdatedState(onSave)
    val model = remember(runtime, botView, botLook) { SessionRuntimeLookModel(runtime, botView, botLook, Prefs(context), scope, save) }
    LaunchedEffect(model) { model.load() }
    return model
}

private fun viewName(view: String) = if (view == "runtime") "Runtime" else "Allternit"

/**
 * The switch icons for a header capsule: View (Runtime, Allternit) and, while the Runtime view is on and the runtime has
 * two looks, Look (Terminal, Desktop). Draws nothing when the runtime has no look of its own.
 */
@Composable
fun SessionRuntimeSwitchIcons(model: SessionRuntimeLookModel, tint: Color = Color.Unspecified) {
    if (!model.hasLook) return
    // The icon shows the view the next tap gives: in the Runtime view a chat bubble (tap for Allternit), in the
    // Allternit view a terminal (tap for Runtime), like iOS.
    CycleIcon(
        icon = if (model.view == "runtime") DesignR.drawable.ph_chat_circle else DesignR.drawable.ph_terminal,
        label = "Show as ${viewName(model.nextView)}", state = viewName(model.view), testTag = "runtimeViewButton", tint = tint,
    ) { model.cycleView() }
    if (model.view == "runtime" && model.looks.size > 1) {
        val next = model.nextLook
        CycleIcon(
            icon = if (next == "desktop") DesignR.drawable.ph_desktop else DesignR.drawable.ph_terminal,
            label = "Show as ${if (next == "desktop") "Desktop" else "Terminal"}", state = if (model.look == "desktop") "Desktop" else "Terminal",
            testTag = "runtimeLookButton", tint = tint,
        ) { model.cycleLook() }
    }
}

/** One 44 dp cycling icon, 22 dp glyph (the same piece as LibraryIconButton in the header capsule). */
@Composable
private fun CycleIcon(icon: Int, label: String, state: String, testTag: String, tint: Color, onClick: () -> Unit) {
    val view = LocalView.current
    Box(
        Modifier.size(44.dp).clip(CircleShape).testTag(testTag)
            .clickable(role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .semantics { contentDescription = label; stateDescription = state },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(icon), null, tint = if (tint == Color.Unspecified) AllternitTheme.colors.textPrimary else tint, modifier = Modifier.size(22.dp))
    }
}

/**
 * Draws [content] (the chat) and, while the Runtime view is on, the runtime's look over it. The chat stays mounted and
 * is hidden from touch and from screen readers. [enabled] false (Code's own bound terminal) draws the chat alone.
 */
@Composable
fun SessionRuntimeLook(
    model: SessionRuntimeLookModel,
    viewModel: ChatViewModel,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** A bot chat names the bot in the look's input label. */
    botName: String? = null,
    onSend: (String) -> Unit = { viewModel.send(ChatSendRequest(text = it, personTurn = true)) },
    /**
     * The same composer the Allternit view uses (Desktop keeps it under the runtime look too). Pinned at the bottom
     * of the look and sending into the same session. Null falls back to the look's own plain input.
     */
    composer: (@Composable () -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val runtime = model.runtime
    val showLook = enabled && model.showsRuntime && runtime != null
    Box(modifier) {
        Box(
            Modifier.fillMaxSize().alpha(if (showLook) 0f else 1f)
                .then(if (showLook) Modifier.clearAndSetSemantics {} else Modifier),
        ) { content() }
        if (showLook && runtime != null) {
            // A layer that takes every touch, so nothing reaches the hidden chat under the look.
            Box(
                Modifier.matchParentSize().pointerInput(Unit) {
                    awaitPointerEventScope { while (true) awaitPointerEvent().changes.forEach { it.consume() } }
                },
            )
            val items = remember(viewModel.messages) { lookItems(viewModel.messages) }
            RuntimeLookView(
                runtime = runtime, look = model.look, items = items, isStreaming = viewModel.isStreaming,
                onSend = onSend, onStop = viewModel::stopStreaming, modifier = Modifier.fillMaxSize(), botName = botName,
                composer = composer,
            )
        }
    }
}
