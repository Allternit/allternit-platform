package com.allternit.core.design

import android.graphics.Bitmap
import android.provider.Settings
import android.view.View
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.platform.LocalDensity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.exp
import kotlin.math.sin

/** The moving pattern of a dot field (the reference clip's `band` and `sine`). */
enum class DotPattern {
    /** A soft light band sweeping diagonally. */
    Band,
    /** Horizontal sine waves (audio). */
    Sine,
}

/** How a real image replaces the dots. */
enum class DotRevealStyle {
    /** Cells bloom into the image in random order. */
    Cells,
    /** The image fades in over whatever was drawn (a halftone preview). */
    Crossfade,
}

/** What a [DotField] draws. Pick one; switch modes as the real state changes. */
sealed interface DotFieldMode {
    /** Dots with a moving pattern; [amplitude] 0..1 (0.45 while queued, 1 while working). */
    data class Field(val pattern: DotPattern = DotPattern.Band, val amplitude: Float = 1f) : DotFieldMode

    /**
     * H1 "blocks then dots" (handoffs/dither-reveal-2026-12-01): the [bitmap] preview drawn as one of seven levels chosen
     * from the REAL progress, see [h1Level]. [fraction] is the real 0..1 progress; while [stage] is Downloading the
     * level follows [bytes] / [totalBytes] and while Saving it is the sharp picture. A level change wipes top to bottom
     * over 600 ms (never down, straight to the newest level); level 0 pops in over 900 ms. Switching from [Field] to this
     * mode wipes too, with the live field below the line. No paper is painted. Reduced motion draws one static level.
     */
    data class Halftone(
        val bitmap: Bitmap,
        val fraction: Float?,
        val stage: DitherStage = DitherStage.Other,
        val bytes: Long? = null,
        val totalBytes: Long? = null,
    ) : DotFieldMode

    /**
     * The real [bitmap] arrives. [DotRevealStyle.Cells] blooms it over the field; [DotRevealStyle.Crossfade] fades it in over
     * [from], the sharp preview that was showing (never dots, D8). Runs for 0.8 s, then calls `onRevealed` once. Reduced
     * motion shows the image at once.
     */
    data class Reveal(val bitmap: Bitmap, val style: DotRevealStyle = DotRevealStyle.Cells, val from: Bitmap? = null) : DotFieldMode

    /**
     * The real result (a player, a page) is ready: the moving [pattern] settles flat, then the dots fade out over 0.8 s
     * and `onRevealed` is called once, so the caller can show the real content underneath. Reduced motion: the dots are
     * gone at once.
     */
    data class Settle(val pattern: DotPattern = DotPattern.Sine) : DotFieldMode
}

/** System animator scale 0 = reduce motion (the same check ThinkingOrb uses). */
@Composable
fun rememberDotReducedMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)
    }
}

private const val BASE_PITCH_DP = 9f
private const val FRAME_MS = 33L
private const val REVEAL_MS = 800

private fun pattern(p: DotPattern, t: Float, nx: Float, ny: Float): Float {
    val cx = nx - 0.5f
    val cy = ny - 0.5f
    return when (p) {
        DotPattern.Band -> {
            val d = (cx + cy * 0.6f) - (((t * 0.35f) % 1.6f) - 0.8f)
            0.25f + 0.75f * exp(-d * d * 40f)
        }
        DotPattern.Sine -> 0.5f + 0.5f * sin(cx * 18f + sin(cy * 9f) * 1.4f - t * 3f)
    }
}

/** A stable 0..1 value for cell (cx, cy), so the reveal order does not flicker between frames. */
private fun cellRandom(cx: Int, cy: Int): Float {
    var h = cx * 73856093 xor cy * 19349663
    h = h xor (h ushr 13); h *= 1274126177; h = h xor (h ushr 16)
    return (h and 0xFFFF) / 65535f
}

/** The bitmap sampled once per (bitmap, grid), as packed ARGB. */
private class Sampled(val cols: Int, val rows: Int, val argb: IntArray)

private fun sample(bmp: Bitmap, cols: Int, rows: Int): Sampled {
    val c = cols.coerceAtLeast(1)
    val r = rows.coerceAtLeast(1)
    val small = Bitmap.createScaledBitmap(bmp, c, r, true)
    val px = IntArray(c * r)
    small.getPixels(px, 0, c, 0, 0, c, r)
    if (small !== bmp) small.recycle()
    return Sampled(c, r, px)
}

private const val WIPE_MS = 600
private const val POP_MS = 900
private const val POP_STEP_MS = 150

private class Rendered(val level: Int, val bitmap: Bitmap) {
    val image: ImageBitmap = bitmap.asImageBitmap()
}

@Stable
private class HalftoneState {
    var shown by mutableStateOf<Rendered?>(null)
    var from by mutableStateOf<Rendered?>(null)
    var wipeMs by mutableFloatStateOf(-1f)
    var target by mutableIntStateOf(-1)
    var popStartNs = 0L
    val wiping: Boolean get() = wipeMs >= 0f
}

private fun Rendered.release() { if (!bitmap.isRecycled) bitmap.recycle() }

/** Renders the H1 levels for [mode] (null = not in this mode): at most the wipe's from and to are alive. */
@Composable
private fun rememberHalftone(mode: DotFieldMode.Halftone?, size: IntSize, ink: Color, reduce: Boolean): HalftoneState {
    val st = remember { HalftoneState() }
    val density = LocalDensity.current.density
    DisposableEffect(Unit) { onDispose { st.shown?.release(); st.from?.release() } }
    if (mode == null) return st
    val level = nextLevel(st.target, h1Level(mode.fraction?.toDouble(), mode.stage, mode.bytes, mode.totalBytes))
    LaunchedEffect(mode.bitmap, level, size, ink, reduce) {
        if (size.width <= 0 || size.height <= 0) return@LaunchedEffect
        st.target = level
        val inkArgb = ink.toArgb()
        val light = ink.luminance() > 0.5f
        suspend fun render(pop: Double) = Rendered(
            level,
            withContext(Dispatchers.Default) { renderLevel(mode.bitmap, size.width, size.height, level, inkArgb, light, density, pop) },
        )
        suspend fun swap(next: Rendered) {
            val old = st.shown
            st.shown = next
            if (old != null && old !== st.from) { withFrameNanos { }; old.release() }
        }
        suspend fun pop() {
            var k = ((System.nanoTime() - st.popStartNs) / 1e6 / POP_STEP_MS).toInt() + 1
            while (k * POP_STEP_MS <= POP_MS) {
                val at = k * POP_STEP_MS
                while ((System.nanoTime() - st.popStartNs) / 1e6 < at) delay(16)
                swap(render(popShare(at.toDouble())))
                k++
            }
        }
        val prev = st.shown
        if (prev != null && prev.level == level && !st.wiping) {
            // Same level, a newer source: swap in place, no wipe; a level-0 pop-in carries on.
            val ms = if (level == 0 && !reduce && st.popStartNs != 0L) (System.nanoTime() - st.popStartNs) / 1e6 else Double.MAX_VALUE
            swap(render(if (level == 0) popShare(ms) else 1.0))
            if (ms < POP_MS) pop()
            return@LaunchedEffect
        }
        val first = render(if (level == 0 && !reduce) popShare(0.0) else 1.0)
        if (reduce) { swap(first); return@LaunchedEffect }
        // D6: the arriving level becomes "from" and the wipe restarts at the top.
        if (prev != null && prev.level == level) {
            // The wipe to this level was interrupted by a newer source: restart it over the same "from".
            st.shown = first
            prev.release()
        } else {
            val older = st.from
            st.from = prev
            st.shown = first
            older?.release()
        }
        val t0 = withFrameNanos { it }
        while (true) {
            val ms = (withFrameNanos { it } - t0) / 1e6
            if (ms >= WIPE_MS) break
            st.wipeMs = ms.toFloat()
        }
        st.wipeMs = -1f
        val gone = st.from
        st.from = null
        withFrameNanos { }
        gone?.release()
        if (level == 0) {
            // D7: 15% of the cells to all of them over 900 ms from the first paint.
            st.popStartNs = System.nanoTime()
            pop()
        }
    }
    return st
}

/**
 * One canvas of dots that says "working". Reusable by every waiting state (generation card, downloads, previews,
 * Files thumbnails, audio). Fills its parent: give it a size. Ink comes from the theme (primary text colour), so it
 * reads in light and graphite dark; the card behind it is the caller's.
 *
 * Frames are capped near 30 fps. It draws one still frame, with no loop, when the system animator scale is 0, and the
 * loop stops while the window is hidden, the box is off screen, or the composable has left composition.
 */
@Composable
fun DotField(
    mode: DotFieldMode,
    modifier: Modifier = Modifier,
    onRevealed: () -> Unit = {},
) {
    val reduce = rememberDotReducedMotion()
    val ink = AllternitTheme.colors.textPrimary
    val view = LocalView.current
    var onScreen by remember { mutableStateOf(true) }
    var t by remember { mutableFloatStateOf(0f) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    val reveal = remember { Animatable(0f) }
    val revealMode = mode as? DotFieldMode.Reveal
    val settleMode = mode as? DotFieldMode.Settle
    val onDone by rememberUpdatedState(onRevealed)

    val hs = rememberHalftone(mode as? DotFieldMode.Halftone, size, ink, reduce)
    val animating = !reduce && (mode is DotFieldMode.Field || mode is DotFieldMode.Reveal || mode is DotFieldMode.Settle ||
        (mode is DotFieldMode.Halftone && (hs.shown == null || (hs.wiping && hs.from == null))))
    if (animating) {
        LaunchedEffect(Unit) {
            var last = 0L
            val t0 = withFrameNanos { it }
            while (true) {
                withFrameNanos { now ->
                    // Window hidden (app in the background) or box scrolled away: keep the loop alive but do no work.
                    val live = onScreen && view.windowVisibility == View.VISIBLE
                    if (live && (now - last) / 1_000_000 >= FRAME_MS) { last = now; t = ((now - t0) / 1e9).toFloat() }
                }
            }
        }
    }
    LaunchedEffect(revealMode?.bitmap, revealMode?.style, settleMode != null) {
        if (revealMode == null && settleMode == null) { reveal.snapTo(0f); return@LaunchedEffect }
        if (reduce) reveal.snapTo(1f) else { reveal.snapTo(0f); reveal.animateTo(1f, tween(REVEAL_MS, easing = LinearEasing)) }
        onDone()
    }

    Canvas(
        modifier.onGloballyPositioned { c ->
            size = c.size
            val b = c.boundsInWindow()
            onScreen = c.isAttached && b.width > 0f && b.bottom > 0f && b.top < view.height && b.right > 0f && b.left < view.width
        },
    ) {
        if (size.width <= 0 || size.height <= 0) return@Canvas
        val base = BASE_PITCH_DP.dp.toPx()
        when (mode) {
            is DotFieldMode.Field -> drawField(mode.pattern, mode.amplitude, base, ink, if (reduce) 3.2f else t, reduce)
            is DotFieldMode.Halftone -> drawH1(hs, base, ink, if (reduce) 3.2f else t, reduce)
            is DotFieldMode.Reveal -> drawReveal(mode, base, ink, if (reduce) 3.2f else t, reveal.value, reduce)
            is DotFieldMode.Settle -> drawSettle(mode.pattern, base, ink, t, reveal.value, reduce)
        }
    }
}

private fun DrawScope.drawField(p: DotPattern, amp: Float, pitch: Float, ink: Color, t: Float, still: Boolean) {
    val w = size.width
    val h = size.height
    var y = pitch / 2
    while (y < h) {
        var x = pitch / 2
        while (x < w) {
            val v = if (still) 0.55f else pattern(p, t, x / w, y / h) * amp
            drawCircle(ink.copy(alpha = 0.18f + 0.6f * v), (pitch * 0.16f + pitch * 0.2f * v).coerceAtLeast(0.6f), Offset(x, y))
            x += pitch
        }
        y += pitch
    }
}

/** First 45% of [q]: the pattern's amplitude eases to 0 (flat dots). The rest: the flat dots fade out. */
private fun DrawScope.drawSettle(p: DotPattern, base: Float, ink: Color, t: Float, q: Float, still: Boolean) {
    if (still || q >= 1f) return
    val amp = (1f - q / 0.45f).coerceIn(0f, 1f)
    val fade = (1f - (q - 0.45f) / 0.55f).coerceIn(0f, 1f)
    val w = size.width
    val h = size.height
    var y = base / 2
    while (y < h) {
        var x = base / 2
        while (x < w) {
            val v = pattern(p, t, x / w, y / h) * amp + 0.15f * (1f - amp)
            drawCircle(ink.copy(alpha = (0.18f + 0.6f * v) * fade), (base * 0.16f + base * 0.2f * v).coerceAtLeast(0.6f), Offset(x, y))
            x += base
        }
        y += base
    }
}

private fun DrawScope.drawSolid(bmp: Bitmap, alpha: Float = 1f) {
    drawImage(bmp.asImageBitmap(), dstSize = androidx.compose.ui.unit.IntSize(size.width.toInt(), size.height.toInt()), alpha = alpha)
}

private fun DrawScope.drawLevel(r: Rendered) {
    drawImage(
        r.image,
        dstSize = IntSize(size.width.toInt(), size.height.toInt()),
        filterQuality = if (r.level <= 2) FilterQuality.None else FilterQuality.Low,
    )
}

/** H1: the shown level, with the 600 ms wipe line; below the line the previous level, or the live field on the first handover. */
private fun DrawScope.drawH1(hs: HalftoneState, base: Float, ink: Color, t: Float, still: Boolean) {
    val shown = hs.shown
    if (shown == null) { drawField(DotPattern.Band, 1f, base, ink, t, still); return }
    if (!hs.wiping) { drawLevel(shown); return }
    val y = wipeY(hs.wipeMs.toDouble(), size.height.toInt()).toFloat()
    clipRect(0f, 0f, size.width, y) { drawLevel(shown) }
    clipRect(0f, y, size.width, size.height) {
        val old = hs.from
        if (old != null) drawLevel(old) else drawField(DotPattern.Band, 1f, base, ink, t, still)
    }
    drawLine(Color.White.copy(alpha = 0.85f), Offset(0f, y), Offset(size.width, y), strokeWidth = 1f)
}

private fun DrawScope.drawReveal(m: DotFieldMode.Reveal, base: Float, ink: Color, t: Float, q: Float, still: Boolean) {
    if (still || q >= 1f) { drawSolid(m.bitmap); return }
    when (m.style) {
        DotRevealStyle.Crossfade -> {
            m.from?.let { drawSolid(it) }
            drawSolid(m.bitmap, q)
        }
        DotRevealStyle.Cells -> {
            val w = size.width
            val h = size.height
            val cols = (w / base).toInt() + 1
            val rows = (h / base).toInt() + 1
            val s = sample(m.bitmap, cols, rows)
            for (gy in 0 until rows) for (gx in 0 until cols) {
                val x = gx * base + base / 2
                val y = gy * base + base / 2
                if (q > cellRandom(gx, gy)) {
                    drawRect(Color(s.argb[gy * s.cols + gx]), Offset(gx * base, gy * base), Size(base + 1f, base + 1f))
                } else {
                    val v = pattern(DotPattern.Band, t, x / w, y / h)
                    drawCircle(ink.copy(alpha = 0.18f + 0.6f * v), (base * 0.16f + base * 0.2f * v).coerceAtLeast(0.6f), Offset(x, y))
                }
            }
            if (q > 0.75f) drawSolid(m.bitmap, (q - 0.75f) * 4f)
        }
    }
}

/**
 * The band dot field over a box that is still loading (a WebView can't be snapshotted reliably, so there is no cells reveal).
 * Shown while [loading]; when the real ready event flips it to false the field fades out over 0.3 s, then leaves composition.
 * Reduced motion: still dots, and they vanish at once. Fills its parent; the caller's background sits behind it.
 */
@Composable
fun DotLoadingOverlay(loading: Boolean, modifier: Modifier = Modifier) {
    val reduce = rememberDotReducedMotion()
    val alpha by androidx.compose.animation.core.animateFloatAsState(
        targetValue = if (loading) 1f else 0f,
        animationSpec = tween(if (reduce) 0 else 300, easing = LinearEasing),
        label = "dotLoadingAlpha",
    )
    if (loading || alpha > 0f) {
        DotField(DotFieldMode.Field(DotPattern.Band), modifier.graphicsLayer { this.alpha = alpha })
    }
}
