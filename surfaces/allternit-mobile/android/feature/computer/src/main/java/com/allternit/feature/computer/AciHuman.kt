package com.allternit.feature.computer

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitVerticalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.verticalDrag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.personProof
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

// "Needs you, one app" (CONTRACT.md 2026-12-26): an ask with an `ask_id` shows that app's window only. The phone never
// brings the app; it looks, taps and types. Typed text goes into one request body and is never logged or stored.

/** `app.name` of an ask, or null when the app is unknown. */
internal fun humanAppName(o: JsonObject): String? = (o["app"] as? JsonObject)?.str("name")?.takeIf { it.isNotBlank() }

internal fun humanPictureFlag(o: JsonObject): Boolean = (o["picture"] as? JsonPrimitive)?.booleanOrNull == true

internal fun humanSteps(o: JsonObject): List<String> = (o["steps"] as? JsonArray).orEmpty().mapNotNull { st ->
    (st as? JsonPrimitive)?.contentOrNull ?: (st as? JsonObject)?.let { it.str("text") ?: it.str("title") ?: it.str("label") }
}

/** The answer of `GET …/human-window`: [ask] is the oldest open ask with the run it belongs to, or null when none is open. */
internal data class AciHumanLookup(val ask: AciRunGate.NeedsYou?) {
    companion object {
        /** Null when the body is not this route's answer. */
        fun parse(o: JsonObject): AciHumanLookup? {
            if ("ask" !in o) return null
            val a = o["ask"] as? JsonObject ?: return AciHumanLookup(null)
            val askId = a.str("ask_id") ?: return null
            return AciHumanLookup(AciRunGate.NeedsYou(a.str("run_id"), a.str("reason").orEmpty(), secret = false, kind = a.str("kind"),
                steps = humanSteps(a), askId = askId, app = humanAppName(a), picture = humanPictureFlag(a)))
        }
    }
}

internal sealed interface AciHumanPicture {
    class Image(val base64: String, val hash: String?) : AciHumanPicture
    data object Unchanged : AciHumanPicture
    /** The ask is over. */
    data object Closed : AciHumanPicture
    /** The computer answered, but has no picture right now. */
    class Unavailable(val message: String) : AciHumanPicture
    /** No answer. */
    data object Lost : AciHumanPicture
}

private fun humanPath(computerId: String) = "/api/v1/computers/" + Uri.encode(computerId) + "/human-window"

/** Null when it could not be asked (offline, or 404 from an older server): do nothing then. */
internal suspend fun AciAgentClient.humanAsk(computerId: String, target: String?): AciHumanLookup? {
    val r = backend.runtimeJson("GET", humanPath(computerId), targetRuntimeId = target) as? RuntimeCall.Ok ?: return null
    return (r.body as? JsonObject)?.let { AciHumanLookup.parse(it) }
}

/** `POST …/human-window` with `done` or `stop`. */
internal suspend fun AciAgentClient.humanWindow(computerId: String, askId: String, action: String, target: String?): RuntimeCall {
    val body = buildJsonObject { put("ask_id", askId); put("action", action) }.toString()
    return backend.runtimeJson("POST", humanPath(computerId), body, target, headers = personProof())
}

internal suspend fun AciAgentClient.humanPicture(computerId: String, askId: String, after: String?, target: String?): AciHumanPicture {
    val path = humanPath(computerId) + "/picture?ask_id=" + Uri.encode(askId) + (after?.let { "&after=" + Uri.encode(it) } ?: "")
    return when (val r = backend.runtimeJson("GET", path, targetRuntimeId = target, headers = personProof())) {
        is RuntimeCall.Ok -> {
            val o = r.body as? JsonObject
            val png = o?.str("png_base64")
            when {
                png != null -> AciHumanPicture.Image(png, o.str("hash"))
                (o?.get("unchanged") as? JsonPrimitive)?.booleanOrNull == true -> AciHumanPicture.Unchanged
                else -> AciHumanPicture.Unavailable("No picture of the app yet.")
            }
        }
        is RuntimeCall.Http -> when {
            r.code == "no_open_ask" || r.code == "ask_changed" -> AciHumanPicture.Closed
            r.status == 401 || r.status == 403 -> AciHumanPicture.Unavailable("Sign in to Allternit again to see the app.")
            r.code == "app_not_running" -> AciHumanPicture.Unavailable("The app isn't running.")
            else -> AciHumanPicture.Unavailable("No picture of the app right now.")
        }
        else -> AciHumanPicture.Lost
    }
}

/**
 * One tap, scroll, text or key into the ask's window. `x`, `y` are fractions of the picture (where a scroll began); `dy` is a
 * fraction of the picture's height, positive scrolls down, -5..5.
 */
internal suspend fun AciAgentClient.humanInput(
    computerId: String, askId: String, kind: String, target: String?,
    x: Float? = null, y: Float? = null, text: String? = null, key: String? = null, dy: Float? = null,
): RuntimeCall {
    val body = buildJsonObject {
        put("ask_id", askId)
        put("kind", kind)
        if (x != null) put("x", x)
        if (y != null) put("y", y)
        if (text != null) put("text", text)
        if (key != null) put("key", key)
        if (dy != null) put("dy", dy)
    }.toString()
    return backend.runtimeJson("POST", humanPath(computerId) + "/input", body, target, headers = personProof())
}

/** The app's picture (tap it, drag to scroll), a text field and keys. Polls only while the ask is open and the app is in the foreground. */
@Composable
internal fun AciHumanAskContent(model: AciRunModel, ask: AciRunGate.NeedsYou) {
    val askId = ask.askId ?: return
    if (!ask.picture) return
    val c = AllternitTheme.colors
    val appName = ask.app ?: "App"
    var image by remember(askId) { mutableStateOf<ImageBitmap?>(null) }
    var hash by remember(askId) { mutableStateOf<String?>(null) }
    var problem by remember(askId) { mutableStateOf<String?>(null) }
    var attempt by remember(askId) { mutableIntStateOf(0) }
    var text by remember(askId) { mutableStateOf("") }

    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var foreground by remember { mutableStateOf(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) }
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_START) foreground = true
            if (e == Lifecycle.Event.ON_STOP) foreground = false
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(askId, foreground, attempt) {
        if (!foreground) return@LaunchedEffect
        while (true) {
            var wait = 1000L
            when (val r = model.humanPicture(askId, hash)) {
                is AciHumanPicture.Image -> {
                    val bmp = withContext(Dispatchers.Default) {
                        runCatching { android.util.Base64.decode(r.base64, android.util.Base64.DEFAULT).let { BitmapFactory.decodeByteArray(it, 0, it.size) } }.getOrNull()
                    }
                    if (bmp != null) { image = bmp.asImageBitmap(); hash = r.hash; problem = null }
                }
                AciHumanPicture.Unchanged -> problem = null
                AciHumanPicture.Closed -> { model.humanClosed(askId); return@LaunchedEffect }
                is AciHumanPicture.Unavailable -> { problem = r.message; wait = 3000L }
                AciHumanPicture.Lost -> { problem = "Connection lost."; wait = 5000L }
            }
            delay(wait)
        }
    }

    fun send() {
        if (text.isEmpty()) return
        model.humanType(askId, text)
        text = ""
    }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val shot = image
        Box(Modifier.fillMaxWidth().heightIn(min = 48.dp), contentAlignment = Alignment.Center) {
            if (shot != null) {
                /** From the middle of the picture, by [dy] of its height: what a TalkBack "scroll" action does. */
                fun page(dy: Float): Boolean {
                    model.humanScroll(askId, 0.5f, 0.5f, dy)
                    return true
                }
                Image(shot, contentDescription = "$appName window. Tap to click there, drag to scroll.", contentScale = ContentScale.FillBounds,
                    modifier = Modifier.heightIn(max = 360.dp).aspectRatio(shot.width.toFloat() / shot.height.coerceAtLeast(1))
                        .clip(RoundedCornerShape(12.dp))
                        .semantics {
                            customActions = listOf(
                                CustomAccessibilityAction("Scroll up") { page(-0.5f) },
                                CustomAccessibilityAction("Scroll down") { page(0.5f) },
                            )
                        }
                        .pointerInput(askId) {
                            detectTapGestures { p ->
                                if (size.width > 0 && size.height > 0) {
                                    model.humanTap(askId, (p.x / size.width).coerceIn(0f, 1f), (p.y / size.height).coerceIn(0f, 1f))
                                }
                            }
                        }
                        // Inner to the tap detector, so it sees moves first. Consuming them keeps the sheet still.
                        .pointerInput(askId, shot.width, shot.height) {
                            awaitEachGesture {
                                val down = awaitFirstDown(requireUnconsumed = false)
                                val drag = awaitVerticalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }
                                    ?: return@awaitEachGesture
                                if (size.width <= 0 || size.height <= 0) return@awaitEachGesture
                                val x = (down.position.x / size.width).coerceIn(0f, 1f)
                                val y = (down.position.y / size.height).coerceIn(0f, 1f)
                                // Finger up is positive: the page scrolls down. The distance as a part of the shown picture's height.
                                fun move(pixels: Float) = model.humanScroll(askId, x, y, -pixels / size.height)
                                move(drag.position.y - down.position.y)
                                verticalDrag(drag.id) { change ->
                                    move(change.positionChange().y)
                                    change.consume()
                                }
                            }
                        }.testTag("aciHumanPicture"))
            } else if (problem == null) {
                CircularProgressIndicator(Modifier.padding(16.dp).widthIn(max = 28.dp).heightIn(max = 28.dp), color = c.textSecondary, strokeWidth = 2.dp)
            }
        }
        problem?.let {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                HumanKey("Retry", "Retry loading the app picture", "aciHumanRetry") { problem = null; attempt++ }
            }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp), contentAlignment = Alignment.CenterStart) {
                if (text.isEmpty()) Text("Type into $appName", color = c.textTertiary, fontSize = 16.sp)
                // Password keyboard: what is typed may be a code, so the keyboard must not learn or suggest it.
                BasicTextField(text, { text = it }, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp), cursorBrush = SolidColor(c.textPrimary),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { send() }), modifier = Modifier.fillMaxWidth().testTag("aciHumanText"))
            }
            HumanKey("Send", "Send the text", "aciHumanSend") { send() }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            HumanKey("Return", "Press Return", "aciHumanReturn") { model.humanKey(askId, "ENTER") }
            HumanKey("Delete", "Press Delete", "aciHumanDelete") { model.humanKey(askId, "BACKSPACE") }
            HumanKey("Tab", "Press Tab", "aciHumanTab") { model.humanKey(askId, "TAB") }
        }
    }
}

@Composable
private fun HumanKey(title: String, label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.heightIn(min = 48.dp).widthIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
        .clickable(onClickLabel = label, role = Role.Button, onClick = onClick).padding(horizontal = 14.dp).testTag(tag), contentAlignment = Alignment.Center) {
        Text(title, color = c.textPrimary, fontSize = 14.sp)
    }
}
