package com.allternit.feature.bots

import android.content.ContentResolver
import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.ChatAttachmentInput
import com.allternit.feature.chat.ChatBackend
import java.io.ByteArrayOutputStream
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import com.allternit.core.design.R as DesignR

/*
 * Point and ask on a bot's computer (web MarkOverlay.tsx + BotComputerViewport): freeze the picture, box a part of it
 * or take the whole screen, and send it with a question. The picture stays on the phone until Send.
 */

/** The web's mark colour (MarkOverlay.tsx). */
private val MarkColor = Color(0xFFD9672B)
private val PillInk = Color(0xFF1F1E1D)

/** The part of the screen the person marked: [box] in the pixels of a [pictureWidth] by [pictureHeight] picture. */
internal data class ScreenMark(val image: Bitmap, val box: IntRect, val pictureWidth: Int, val pictureHeight: Int, val whole: Boolean) {
    /** The question as sent: for a part, it says where on the screen the picture was. */
    fun question(text: String): String = if (whole) text else "$text\n\n${place(box, pictureWidth, pictureHeight)}"

    companion object {
        fun place(box: IntRect, pictureWidth: Int, pictureHeight: Int): String =
            "(The picture is part of your screen: left ${box.left}, top ${box.top}, ${box.width} by ${box.height}, on a $pictureWidth by $pictureHeight screen.)"
    }
}

/** Where a picture is drawn when it fits whole inside [frame]. */
internal fun containRect(frame: IntSize, pictureWidth: Int, pictureHeight: Int): Rect {
    if (pictureWidth <= 0 || pictureHeight <= 0 || frame.width <= 0 || frame.height <= 0) return Rect.Zero
    val scale = min(frame.width.toFloat() / pictureWidth, frame.height.toFloat() / pictureHeight)
    val w = pictureWidth * scale
    val h = pictureHeight * scale
    val left = (frame.width - w) / 2f
    val top = (frame.height - h) / 2f
    return Rect(left, top, left + w, top + h)
}

/** A drag from [a] to [b] in the picture's own pixels; null when it is shorter than [minSize] either way (a stray tap). */
internal fun boxOnPicture(a: Offset, b: Offset, shown: Rect, pictureWidth: Int, pictureHeight: Int, minSize: Float): IntRect? {
    val w = abs(a.x - b.x)
    val h = abs(a.y - b.y)
    if (shown.width <= 0f || w < minSize || h < minSize) return null
    val scale = pictureWidth / shown.width
    val left = ((min(a.x, b.x) - shown.left) * scale).roundToInt().coerceIn(0, pictureWidth - 1)
    val top = ((min(a.y, b.y) - shown.top) * scale).roundToInt().coerceIn(0, pictureHeight - 1)
    val width = (w * scale).roundToInt().coerceIn(1, pictureWidth - left)
    val height = (h * scale).roundToInt().coerceIn(1, pictureHeight - top)
    return IntRect(left, top, left + width, top + height)
}

/**
 * The frozen [picture] over the live screen. Lifting the finger takes the box; "Whole screen" is the way without
 * dragging. Drawn above the canvas and filling it, so no touch here reaches the computer; the bot keeps working behind.
 */
@Composable
internal fun MarkOverlay(picture: Bitmap, onMark: (ScreenMark) -> Unit, onError: () -> Unit, onCancel: () -> Unit) {
    val image = remember(picture) { picture.asImageBitmap() }
    var size by remember { mutableStateOf(IntSize.Zero) }
    // A box drawn at the old size would point at something else after a rotation.
    var drawn by remember(size) { mutableStateOf<Rect?>(null) }
    val shown = containRect(size, picture.width, picture.height)
    val minBox = with(LocalDensity.current) { 20.dp.toPx() }
    fun take(part: IntRect?) {
        val box = part ?: IntRect(0, 0, picture.width, picture.height)
        val cut = if (part == null) picture else runCatching { Bitmap.createBitmap(picture, box.left, box.top, box.width, box.height) }.getOrNull()
        if (cut == null) onError() else onMark(ScreenMark(cut, box, picture.width, picture.height, whole = part == null))
    }
    Box(Modifier.fillMaxSize().background(Color.Black).onSizeChanged { size = it }.testTag("botPointOverlay")) {
        Canvas(
            Modifier.fillMaxSize()
                // A box can start at the very edge of the picture without going back.
                .systemGestureExclusion { shown }
                .semantics { contentDescription = "A still picture of the screen. Drag over what you want to ask about, or choose Whole screen." }
                .pointerInput(picture, shown) {
                    fun onPicture(p: Offset) = Offset(p.x.coerceIn(shown.left, shown.right), p.y.coerceIn(shown.top, shown.bottom))
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        down.consume()
                        val start = onPicture(down.position)
                        var end = start
                        // A second finger or a touch the system took back is not a box.
                        var dropped = shown.width <= 0f
                        drawn = null
                        while (true) {
                            val event = awaitPointerEvent()
                            if (event.changes.any { it.isConsumed } || event.changes.count { it.pressed } > 1) dropped = true
                            event.changes.firstOrNull { it.id == down.id }?.let { end = onPicture(it.position) }
                            event.changes.forEach { it.consume() }
                            drawn = if (dropped) null else Rect(min(start.x, end.x), min(start.y, end.y), max(start.x, end.x), max(start.y, end.y))
                            if (event.changes.none { it.pressed }) break
                        }
                        val box = if (dropped) null else boxOnPicture(start, end, shown, picture.width, picture.height, minBox)
                        if (box == null) drawn = null else take(box)
                    }
                },
        ) {
            if (shown.width <= 0f) return@Canvas
            drawImage(
                image = image, srcOffset = IntOffset.Zero, srcSize = IntSize(image.width, image.height),
                dstOffset = IntOffset(shown.left.toInt(), shown.top.toInt()), dstSize = IntSize(shown.width.toInt(), shown.height.toInt()),
            )
            drawRect(Color.Black.copy(alpha = 0.12f), shown.topLeft, shown.size)
            drawn?.let { b ->
                val corner = CornerRadius(6.dp.toPx())
                drawRoundRect(MarkColor.copy(alpha = 0.12f), b.topLeft, b.size, corner)
                drawRoundRect(MarkColor, b.topLeft, b.size, corner, style = Stroke(2.dp.toPx()))
            }
        }
        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding().padding(horizontal = 8.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                "Drag over what you want to ask about", color = Color.White, fontSize = 13.sp, textAlign = TextAlign.Center,
                modifier = Modifier.clip(CircleShape).background(PillInk).padding(horizontal = 14.dp, vertical = 6.dp),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OverlayPill("Whole screen", "botPointWhole") { take(null) }
                OverlayPill("Cancel", "botPointCancel", onCancel)
            }
        }
    }
}

@Composable
private fun OverlayPill(title: String, testTag: String, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Color.White)
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 18.dp).testTag(testTag),
        contentAlignment = Alignment.Center,
    ) { Text(title, color = PillInk, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
}

/** The bar under the live screen: what was marked, the question, Send. The keyboard pushes it up. */
@Composable
internal fun PointAskBar(botName: String, mark: ScreenMark, text: String, sending: Boolean, error: String?, onText: (String) -> Unit, onRemove: () -> Unit, onSend: () -> Unit) {
    val c = AllternitTheme.colors
    val focus = remember { FocusRequester() }
    val thumb = remember(mark) { mark.image.asImageBitmap() }
    LaunchedEffect(mark) { focus.requestFocus() }
    Column(
        Modifier.fillMaxWidth().background(c.bgPrimary).imePadding().navigationBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp).testTag("botPointAsk"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Image(
                thumb, "The part you marked", contentScale = ContentScale.Crop,
                modifier = Modifier.size(width = 56.dp, height = 40.dp).clip(RoundedCornerShape(8.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(8.dp)),
            )
            Text(if (mark.whole) "Whole screen" else "Part of the screen", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
            BarButton(DesignR.drawable.ph_x, "Remove the picture", "botPointRemove", enabled = !sending, onClick = onRemove)
        }
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            BasicTextField(
                text, onText, enabled = !sending, maxLines = 5,
                textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp), cursorBrush = SolidColor(c.textPrimary),
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                modifier = Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = "Message $botName about this" }.testTag("botPointText"),
                decorationBox = { field ->
                    Box(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.fillNeutral).padding(horizontal = 16.dp, vertical = 12.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if (text.isEmpty()) Text("Ask about this…", color = c.textTertiary, fontSize = 16.sp)
                        field()
                    }
                },
            )
            val ready = text.isNotBlank() && !sending
            Box(
                Modifier.size(48.dp).clip(CircleShape).background(if (ready || sending) c.accentPrimary else c.fillNeutral)
                    .clickable(enabled = ready, role = Role.Button, onClick = onSend).testTag("botPointSend"),
                contentAlignment = Alignment.Center,
            ) {
                if (sending) CircularProgressIndicator(Modifier.size(20.dp).semantics { contentDescription = "Sending…" }, color = c.onAccent, strokeWidth = 2.dp)
                else Icon(painterResource(DesignR.drawable.ph_arrow_up), "Send", tint = if (ready) c.onAccent else c.textTertiary, modifier = Modifier.size(20.dp))
            }
        }
        if (error != null) Text(error, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("botPointError"))
    }
}

/** One line under the live screen after a send (with the way to the answer) or when no picture could be taken. */
@Composable
internal fun PointNote(text: String, onOpenChat: (() -> Unit)?, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    NoteRow {
        Text(text, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite })
        if (onOpenChat != null) Box(
            Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onOpenChat).padding(horizontal = 12.dp).testTag("botPointOpenChat"),
            contentAlignment = Alignment.Center,
        ) { Text("Open chat", color = c.accentPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
        BarButton(DesignR.drawable.ph_x, "Close", "botPointNoteClose", onClick = onDismiss)
    }
}

@Composable
private fun NoteRow(content: @Composable RowScope.() -> Unit) = Row(
    Modifier.fillMaxWidth().background(AllternitTheme.colors.bgPrimary).navigationBarsPadding().padding(start = 16.dp, end = 4.dp).testTag("botPointNote"),
    verticalAlignment = Alignment.CenterVertically, content = content,
)

@Composable
private fun BarButton(icon: Int, label: String, testTag: String, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.size(48.dp).clip(CircleShape).clickable(enabled = enabled, role = Role.Button, onClick = onClick).testTag(testTag),
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), label, tint = if (enabled) c.textSecondary else c.textTertiary, modifier = Modifier.size(18.dp)) }
}

/** Sends a marked picture and its question into the bot's work. */
internal object PointAtScreen {
    /** Outlives the viewer: closing it right after Send must not drop the question or stop the bot's reply. */
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** The chat it went to, or why it wasn't sent. */
    suspend fun send(backend: ChatBackend, resolver: ContentResolver, store: BotModeStore, bot: BotRecord, text: String, mark: ScreenMark): BotsResult<String> =
        scope.async { deliver(backend, resolver, store, bot, text, mark) }.await()

    private suspend fun deliver(backend: ChatBackend, resolver: ContentResolver, store: BotModeStore, bot: BotRecord, text: String, mark: ScreenMark): BotsResult<String> {
        val png = withContext(Dispatchers.Default) {
            runCatching { ByteArrayOutputStream().also { check(mark.image.compress(Bitmap.CompressFormat.PNG, 100, it)) }.toByteArray() }.getOrNull()
        } ?: return BotsResult.Failed("Couldn't read the picture. Try again.")
        val file = ChatAttachmentInput(if (mark.whole) "screen.png" else "part-of-screen.png", uri = null, kind = "image", bytes = png, mediaType = "image/png")
        val refs = when (val up = BotAttachments.upload(backend, resolver, listOf(file))) {
            is BotsResult.Ok -> up.value
            is BotsResult.Failed -> return up
        }
        // What it is doing now, else its main chat. The running loop reads the question at its next step; no second run starts.
        val working = (BotsApi.listBotThreads(bot.id).orNull() ?: store.threads(bot.id))
            .filter { it.group == "working" && !it.currentSessionId.isNullOrEmpty() }.maxByOrNull { it.lastActivityAt }?.currentSessionId
        val sessionId = working ?: when (val main = store.mainChatSessionId(bot)) {
            is BotsResult.Ok -> main.value
            is BotsResult.Failed -> return main
        }
        // The call answers only when the whole run ends, so only a quick refusal counts as a failure (web steerMessage).
        val call = scope.async { BotsApi.sendUserMessage(sessionId, mark.question(text.trim()), refs, source = "steer") }
        return when (val early = withTimeoutOrNull(5_000) { call.await() }) {
            is BotsResult.Failed -> early
            else -> BotsResult.Ok(sessionId)
        }
    }
}
