package com.allternit.feature.shell.look

import android.graphics.Bitmap
import android.os.Build
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.isSupported
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.shell.backdrop.BackdropArt
import com.allternit.feature.shell.backdrop.BackdropMotion
import com.allternit.feature.shell.backdrop.StageBackdrop
import com.allternit.feature.shell.backdrop.StageBackdrops
import com.allternit.feature.shell.backdrop.parseHexInt
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first

/** 15 frames a second: enough behind glass, and easy on the battery. */
private const val FRAME_MS = 66L
/** The Movement slider's default, where a drawn look moves as designed. */
private const val NORMAL_MOVEMENT = 60.0
/** Blur per step of the slider, in dp: the same scale as the web. */
private const val BLUR_DP = 0.4f

/**
 * The one wallpaper behind the whole shell: a photo with blur, dim and moving light, or an ASCII or
 * Classic look. Draws nothing while the Look is off or every veil is solid. It holds still when
 * animations are off or the battery saver is on, and pauses while the app is not in front.
 */
@Composable
internal fun LookWallpaper(modifier: Modifier = Modifier) {
    val frame = LocalLookFrame.current?.takeIf { it.visible } ?: return
    val look = frame.resolved.look
    Box(modifier.background(AllternitTheme.colors.bgPrimary).clipToBounds().clearAndSetSemantics {}) {
        val photo = frame.resolved.photo
        if (photo != null) PhotoWallpaper(photo, look.tune) else DrawnWallpaper(frame)
        if (look.tune.dim > 0) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = look.tune.dim / 100f)))
        if (photo != null && look.tune.light > 0) MovingLight(look.tune.light, frame.device)
    }
}

@Composable
private fun PhotoWallpaper(photo: LookPhoto, tune: LookTune) {
    val image = rememberLookPhoto(photo.id, tune.blur)
    Canvas(Modifier.fillMaxSize()) {
        // Until the photo is here, its own light and dark tones: text already has the right colour.
        if (image == null) drawRect(Brush.verticalGradient(listOf(photo.tone.hi.color, photo.tone.lo.color))) else drawCover(image)
    }
}

private val Rgb.color: Color get() = Color(r.roundToInt(), g.roundToInt(), b.roundToInt())

private fun DrawScope.drawCover(image: ImageBitmap) {
    val scale = max(size.width / image.width, size.height / image.height)
    val w = (size.width / scale).roundToInt().coerceIn(1, image.width)
    val h = (size.height / scale).roundToInt().coerceIn(1, image.height)
    drawImage(
        image,
        srcOffset = IntOffset((image.width - w) / 2, (image.height - h) / 2), srcSize = IntSize(w, h),
        dstOffset = IntOffset.Zero, dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()),
    )
}

/**
 * The photo ready to draw, blurred once ahead of time. Null while it first loads and when it cannot
 * be had. Changing the photo or the blur keeps the old picture until the new one is ready.
 */
@Composable
private fun rememberLookPhoto(id: String, blur: Int): ImageBitmap? {
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    val user = runtime.store.user
    // Read again when the phone turns.
    val turn = LocalConfiguration.current.orientation
    val metrics = context.resources.displayMetrics
    var sharp by remember(user) { mutableStateOf<Bitmap?>(null) }
    var ready by remember(user) { mutableStateOf<ImageBitmap?>(null) }

    LaunchedEffect(user, id, turn) {
        while (true) {
            val jpeg = runtime.sync.loadPhoto(id)
            val bitmap = jpeg?.let { LookImages.open(it, metrics.widthPixels, metrics.heightPixels) }
            if (bitmap != null) {
                sharp = bitmap
                break
            }
            sharp = null
            ready = null
            // Try again with the next connection.
            snapshotFlow { runtime.sync.connections }.drop(1).first()
        }
    }
    LaunchedEffect(sharp, blur) {
        val source = sharp ?: return@LaunchedEffect
        // A slider being dragged: wait for it to rest a moment.
        if (ready != null) delay(80)
        // From the slider's dp on screen to the photo's own pixels.
        val scale = max(metrics.widthPixels.toDouble() / source.width, metrics.heightPixels.toDouble() / source.height)
        ready = LookImages.blurred(source, blur * BLUR_DP * metrics.density / scale).asImageBitmap()
    }
    return ready
}

@Composable
private fun DrawnWallpaper(frame: LookFrame) {
    val look = frame.resolved.look
    val variant = look.wallpaper.variant
    val ascii = StageBackdrops.isAscii(variant)
    val page = AllternitTheme.colors.bgPrimary
    val speed = when {
        frame.device.still || look.art.motion == BackdropMotion.Still -> 0.0
        look.art.motion == BackdropMotion.Slow -> look.tune.light / NORMAL_MOVEMENT * 0.5
        else -> look.tune.light / NORMAL_MOVEMENT
    }
    // Live blur is Android 12 and up only (Modifier.blur draws through RenderEffect); older phones show the look sharp.
    val blur = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && look.tune.blur > 0) Modifier.blur((look.tune.blur * BLUR_DP).dp) else Modifier
    StageBackdrop(
        variant = variant,
        modifier = Modifier.fillMaxSize().then(blur),
        colors = frame.screen.colors,
        veil = false,
        veilColor = if (ascii) page else look.wallpaper.baseColor?.let { Color(parseHexInt(it)) } ?: page,
        // The look's own tone, so it is never drawn flipped: the glass keeps text readable.
        darkOverride = if (ascii) frame.tone.avg < LookTones.DARK_LUMINANCE else frame.dark,
        art = BackdropArt(
            colour = look.art.colour, chars = look.art.chars, charSize = look.art.charSize, density = look.art.density,
            rate = speed, running = frame.device.resumed, frameMillis = FRAME_MS,
        ),
    )
    if (ascii) {
        // The look's own fade behind the conversation (Veil): clear at the sides, full in the middle.
        val fade = page.copy(alpha = look.art.veil / 100f)
        val clear = page.copy(alpha = 0f)
        Box(Modifier.fillMaxSize().background(Brush.horizontalGradient(0f to clear, 0.18f to fade, 0.82f to fade, 1f to clear)))
    }
}

/** A soft light that crosses the photo and back in 32 seconds. */
@Composable
private fun MovingLight(light: Int, device: LookDevice) {
    var seconds by remember { mutableDoubleStateOf(0.0) }
    LaunchedEffect(device.resumed, device.still) {
        if (!device.resumed || device.still) return@LaunchedEffect
        var last = withFrameNanos { it }
        while (true) {
            delay(FRAME_MS)
            withFrameNanos { now ->
                seconds += (now - last) / 1_000_000_000.0
                last = now
            }
        }
    }
    // Soft light needs Android 10; Overlay is its harder twin, so it is drawn weaker.
    val soft = BlendMode.Softlight.isSupported()
    Canvas(Modifier.fillMaxSize()) {
        val k = (0.5 - 0.5 * cos(seconds / 16.0 * PI)).toFloat()
        val center = Offset(size.width * (0.5f - 0.38f + 0.76f * k), size.height * (0.5f - 0.18f + 0.38f * k))
        val rx = size.width * 0.38f
        val ry = size.height * 0.52f
        if (rx <= 0f || ry <= 0f) return@Canvas
        val white = Color.White.copy(alpha = 0.55f * 0.55f * light / 100f * (if (soft) 1f else 0.7f))
        withTransform({ scale(1f, ry / rx, center) }) {
            drawCircle(
                Brush.radialGradient(0f to white, 0.7f to white.copy(alpha = 0f), center = center, radius = rx),
                radius = rx * 0.7f, center = center, blendMode = if (soft) BlendMode.Softlight else BlendMode.Overlay,
            )
        }
    }
}
