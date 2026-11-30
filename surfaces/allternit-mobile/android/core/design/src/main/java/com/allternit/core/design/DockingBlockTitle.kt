package com.allternit.core.design

import android.os.Build
import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.sp
import androidx.compose.material3.Text
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged

/*
 * Docking block title (Android port of the approved DockTitle, A2 block of
 * reports/mobile-revamp-2026-11-20/draft.md). Numbers follow
 * handoffs/mobile-refresh-2026-11-23/CONTRACT.md exactly; do not tune them here.
 * All distances are dp, all scroll offsets are dp.
 */

/** Frozen numbers from CONTRACT.md. */
object DockSpec {
    const val DOCK = 170f
    const val BH = 22f
    const val SH = 11f
    const val LG = BH * 1.36f
    const val TITLE_MAX_WIDTH = 316f
    const val BAND_PAD = 22f
    const val LEFT = 14f
    const val TOP = 104f
    const val TOP_FREEWEIGHTS = 112f
    const val BAR_CENTER = 71f
    const val BAR_CENTER_FREEWEIGHTS = 75f
    const val FLASH_MS = 900
    const val FLASH_STAGGER_MS = 12f
    const val GLYPH_PITCH = 6
    const val GLYPH_SPACE = 3

    // CONTRACT.md Amendment A1: leading dock + bar subtitle.
    const val DOCK_LEAD_ROOT = 16f
    const val DOCK_LEAD_GAP = 12f
    const val DOCK_SUB_RAISE = 7f
    const val DOCK_SUB_TOP = 3f
    const val DOCK_SUB_SIZE = 10.5f
    const val DOCK_SUB_START = 0.82f
    const val DOCK_SUB_BLUR = 3f
    const val DOCK_SUB_RISE = 4f
    const val DOCK_SUB_MAX_CHARS = 24

    /** Letter spring (stiffness, damping) for letter [i]: 520 - (i % 9) * 25, damping 28. */
    fun letterStiffness(i: Int): Float = 520f - (i % 9) * 25f
    const val LETTER_DAMPING = 28f
}

/** One frame of the dock, derived from the scroll offset [y] (dp). */
data class DockFrame(
    val t: Float,
    val landed: Int,
    val docked: Boolean,
    val bandFactor: Float,
    val descOpacity: Float,
    val descBlur: Float,
    val descDrift: Float,
    /** Reduced motion only: the title has crossfaded into the bar (y >= DOCK / 2). */
    val reducedDone: Boolean,
)

fun dockEase(v: Float): Float {
    if (v < 0.5f) return 4f * v * v * v
    val u = -2f * v + 2f
    return 1f - u * u * u / 2f
}

/** Docked x of the title: `max(base, leadEnd + DOCK_LEAD_GAP)`; [leadEnd] is 0 when no leading control. */
fun dockX(leadEnd: Float, base: Float = DockSpec.DOCK_LEAD_ROOT): Float =
    max(base, leadEnd + DockSpec.DOCK_LEAD_GAP)

/** Docked row anchor x: [dockX] for LTR; mirrored (`viewW - dockX - cols * S`) for RTL. Add `smallX * S` per cell. */
fun dockSmallOriginX(viewW: Float, dockX: Float, cols: Int, rtl: Boolean): Float =
    if (rtl) viewW - dockX - cols * (DockSpec.SH / 5f) else dockX

/** Docked row top: `barCenter - SH / 2`, raised by DOCK_SUB_RAISE when a bar subtitle shows. */
fun dockSmallOriginY(barCenter: Float, raise: Float): Float = barCenter - DockSpec.SH / 2f - raise

/** Docked cell origin (x1, y1) for a small cell at ([smallX], [smallY]); [raise] is 0 or DOCK_SUB_RAISE (animated). */
fun dockSmallOrigin(
    viewW: Float,
    dockX: Float,
    cols: Int,
    smallX: Int,
    smallY: Int,
    barCenter: Float,
    raise: Float,
    rtl: Boolean,
): Pair<Float, Float> {
    val s = DockSpec.SH / 5f
    return Pair(
        dockSmallOriginX(viewW, dockX, cols, rtl) + smallX * s,
        dockSmallOriginY(barCenter, raise) + smallY * s,
    )
}

/** Bar subtitle motion: opacity 0..1, blur dp, rise dp. */
data class BarSubFrame(val opacity: Float, val blur: Float, val rise: Float)

fun barSubtitleFrame(t: Float, reduced: Boolean, done: Boolean): BarSubFrame {
    if (reduced) return BarSubFrame(if (done) 1f else 0f, 0f, 0f)
    val op = dockEase(((t - DockSpec.DOCK_SUB_START) / (1f - DockSpec.DOCK_SUB_START)).coerceIn(0f, 1f))
    return BarSubFrame(op, (1f - op) * DockSpec.DOCK_SUB_BLUR, (1f - op) * DockSpec.DOCK_SUB_RISE)
}

/** One line, non-blank, at most DOCK_SUB_MAX_CHARS characters. */
fun barSubtitleAllowed(s: String?): Boolean =
    s != null && s.isNotBlank() && '\n' !in s && s.length <= DockSpec.DOCK_SUB_MAX_CHARS

fun dockFrame(y: Float, n: Int, reduced: Boolean): DockFrame {
    val yy = max(0f, y)
    val t = (yy / DockSpec.DOCK).coerceIn(0f, 1f)
    if (reduced) {
        val done = yy >= DockSpec.DOCK / 2f
        return DockFrame(
            t = t,
            landed = if (done) n else 0,
            docked = done,
            bandFactor = if (done) 0f else 1f,
            descOpacity = if (done) 0f else 1f,
            descBlur = 0f,
            descDrift = 0f,
            reducedDone = done,
        )
    }
    val f = min(1f, yy / (DockSpec.DOCK * 0.6f))
    return DockFrame(
        t = t,
        landed = min(n, floor(t * (n + 0.6f) + 0.0001f).toInt()),
        docked = t >= 1f,
        bandFactor = 1f - dockEase(((t - 0.82f) / 0.18f).coerceIn(0f, 1f)),
        descOpacity = 1f - f,
        descBlur = f * 3f,
        descDrift = yy * 0.35f,
        reducedDone = false,
    )
}

/** Letter [letter]'s flight progress (0 = in the page, 1 = docked in the bar). */
fun dockLetterProgress(t: Float, n: Int, letter: Int): Float =
    dockEase((t * (n + 0.6f) - letter).coerceIn(0f, 1f))

/** Columns the character [ch] advances (glyph 6, punctuation width + 1, space 3, undrawn 0), as web `layoutBlockText`. */
private fun advanceOf(ch: Char): Int = when {
    ch == ' ' -> DockSpec.GLYPH_SPACE
    BlockGlyphs.glyphs.containsKey(ch) -> DockSpec.GLYPH_PITCH
    else -> BlockGlyphs.punct[ch]?.let { it.w + 1 } ?: 0
}

/** The cells of one drawn character at column [col], or null when it has no glyph or punctuation entry. */
private fun cellsOf(ch: Char): List<Pair<Int, Int>>? = BlockGlyphs.glyphs[ch] ?: BlockGlyphs.punct[ch]?.cells

/** Columns a string takes: 6 per glyph, punctuation width + 1, 3 per space, minus the trailing gap. */
fun blockCols(s: String): Int {
    var col = 0
    for (ch in s.uppercase()) col += advanceOf(ch)
    return max(0, col - 1)
}

fun wrapLines(text: String, bh: Float = DockSpec.BH, maxWidth: Float = DockSpec.TITLE_MAX_WIDTH): List<String> {
    val lines = mutableListOf<String>()
    var cur = ""
    for (w in text.split(" ")) {
        val t = if (cur.isNotEmpty()) "$cur $w" else w
        if (cur.isNotEmpty() && blockCols(t) * bh / 5f > maxWidth) {
            lines += cur
            cur = w
        } else cur = t
    }
    lines += cur
    return lines
}

/** A cell of the big (wrapped) title. [bx] is in columns inside its line, [li] the line, [letter] the letter index. */
class BigCell(val bx: Int, val by: Int, val li: Int, val letter: Int)

/** A cell of the docked (single row) title, columns and rows. */
class SmallCell(val x: Int, val y: Int)

class TitleCells(
    val big: List<BigCell>,
    val small: List<SmallCell>,
    /** Letters (glyphs, not spaces). */
    val n: Int,
    /** Columns of the single-line docked title. */
    val cols: Int,
    val lines: Int,
)

/**
 * big[i] pairs with small[i] (same glyph order). Glyph and punctuation tables are the generated [BlockGlyphs],
 * advanced the way web `layoutBlockText` does. Only drawn characters count as letters.
 */
fun titleCells(text: String): TitleCells {
    val lines = wrapLines(text)
    val big = ArrayList<BigCell>()
    val small = ArrayList<SmallCell>()
    var letter = 0
    lines.forEachIndexed { li, ln ->
        var col = 0
        for (ch in ln.uppercase()) {
            if (ch == ' ') {
                col += DockSpec.GLYPH_SPACE
                continue
            }
            val cs = cellsOf(ch) ?: continue
            cs.forEach { (x, y) -> big += BigCell(x + col, y, li, letter) }
            col += advanceOf(ch)
            letter++
        }
    }
    var col = 0
    for (ch in text.uppercase()) {
        if (ch == ' ') {
            col += DockSpec.GLYPH_SPACE
            continue
        }
        val cs = cellsOf(ch) ?: continue
        cs.forEach { (x, y) -> small += SmallCell(x + col, y) }
        col += advanceOf(ch)
    }
    return TitleCells(big, small, letter, max(0, col - 1), lines.size)
}

/** True when the system animator duration scale is 0 (Android's reduce-motion switch). */
@Composable
fun rememberSystemReduceMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}

/**
 * The dock offset (dp) for a page scrolled [scroll] dp that can scroll [maxScroll] dp in all. A page that
 * overflows by less than [DockSpec.DOCK] cannot scroll far enough to finish the dock, so its scroll is stretched
 * to the dock distance: the bottom of the page is the docked title. No overflow ([maxScroll] up to 1 dp of
 * rounding, as iOS `DockMath.bottomRoom`) is 0, so a short page never docks. Pass [Float.POSITIVE_INFINITY]
 * when the range is not known yet (unscaled).
 */
fun dockOffsetFor(scroll: Float, maxScroll: Float): Float = when {
    maxScroll <= 1f -> 0f
    // Divide first: at the bottom scroll / maxScroll is exactly 1, so the offset is exactly DOCK and docks.
    maxScroll < DockSpec.DOCK -> scroll.coerceIn(0f, maxScroll) / maxScroll * DockSpec.DOCK
    else -> scroll
}

/**
 * A scroll offset provider in dp for [DockingBlockTitle] and [dockDescription]. When the content does not
 * overflow (nothing to scroll in either direction) the offset stays 0, so a short page's title does not dock.
 * A page that overflows by less than the dock distance still docks at its bottom ([dockOffsetFor]).
 */
@Composable
fun rememberDockOffset(state: ScrollState): () -> Float {
    val d = LocalDensity.current.density
    return remember(state, d) {
        {
            if (!state.canScrollForward && !state.canScrollBackward) {
                0f
            } else {
                // maxValue is Int.MAX_VALUE until the first layout.
                val max = if (state.maxValue == Int.MAX_VALUE) Float.POSITIVE_INFINITY else state.maxValue / d
                dockOffsetFor(state.value / d, max)
            }
        }
    }
}

@Composable
fun rememberDockOffset(state: LazyListState): () -> Float {
    val d = LocalDensity.current.density
    return remember(state, d) {
        {
            when {
                !state.canScrollForward && !state.canScrollBackward -> 0f
                state.firstVisibleItemIndex > 0 -> DockSpec.DOCK * 2f
                else -> dockOffsetFor(state.firstVisibleItemScrollOffset / d, state.dockMaxScrollPx() / d)
            }
        }
    }
}

/** The dock offset for a vertical lazy grid, by the same rules as the [LazyListState] overload. */
@Composable
fun rememberDockOffset(state: LazyGridState): () -> Float {
    val d = LocalDensity.current.density
    return remember(state, d) {
        {
            when {
                !state.canScrollForward && !state.canScrollBackward -> 0f
                state.firstVisibleItemIndex > 0 -> DockSpec.DOCK * 2f
                else -> dockOffsetFor(state.firstVisibleItemScrollOffset / d, state.dockMaxScrollPx() / d)
            }
        }
    }
}

/**
 * How far a lazy list or grid scrolls in all (px), known only while its first and last items are both laid out
 * (a short page): the first visible item is item 0 at [firstScrollOffset], the last laid-out item is the last
 * item, and the laid-out content ends at [contentEnd] (item offsets start at the content start). At max scroll
 * the content ends where the after-padding begins. Otherwise [Float.POSITIVE_INFINITY], and the offset stays
 * unstretched until the end comes into view (the letter springs smooth the change).
 */
fun lazyDockMaxScroll(
    firstIndex: Int,
    firstScrollOffset: Int,
    lastIndex: Int,
    totalItems: Int,
    contentEnd: Int,
    afterContentPadding: Int,
    viewportEndOffset: Int,
): Float {
    if (totalItems <= 0 || firstIndex != 0 || lastIndex != totalItems - 1) return Float.POSITIVE_INFINITY
    return (firstScrollOffset + contentEnd + afterContentPadding - viewportEndOffset).toFloat()
}

private fun LazyListState.dockMaxScrollPx(): Float {
    val info = layoutInfo
    val last = info.visibleItemsInfo.lastOrNull() ?: return Float.POSITIVE_INFINITY
    return lazyDockMaxScroll(
        firstVisibleItemIndex, firstVisibleItemScrollOffset, last.index, info.totalItemsCount,
        last.offset + last.size, info.afterContentPadding, info.viewportEndOffset,
    )
}

private fun LazyGridState.dockMaxScrollPx(): Float {
    val info = layoutInfo
    val items = info.visibleItemsInfo
    if (items.isEmpty() || info.orientation != Orientation.Vertical) return Float.POSITIVE_INFINITY
    // A grid row holds several items: the content ends at the lowest cell.
    return lazyDockMaxScroll(
        firstVisibleItemIndex, firstVisibleItemScrollOffset, items.maxOf { it.index }, info.totalItemsCount,
        items.maxOf { it.offset.y + it.size.height }, info.afterContentPadding, info.viewportEndOffset,
    )
}

/**
 * Where a frame whose bar sits above its scrolling content (Bots `BotDockFrame`) learns the content's real
 * scroll. The bar is not inside the content, so [LocalDockOffset] cannot reach it; instead the content's
 * scroller registers its dock offset here ([rememberDockSourceScrollState], [rememberDockSourceLazyListState]).
 */
@Stable
class DockScrollSlot {
    // Newest last: a tab or sheet that registers over the page wins while it is shown, and the page's own
    // scroller is used again when it goes away.
    private val sources = mutableStateListOf<() -> Float>()

    /** The newest registered scroller's dock offset in dp, or null when no scroller is registered. */
    val source: (() -> Float)? get() = sources.lastOrNull()

    internal fun register(offset: () -> Float) { sources += offset }
    internal fun unregister(offset: () -> Float) { sources.remove(offset) }
}

/** The [DockScrollSlot] of the nearest docking frame, or null outside one. */
val LocalDockScrollSlot = staticCompositionLocalOf<DockScrollSlot?> { null }

@Composable
private fun RegisterDockSource(offset: () -> Float) {
    val slot = LocalDockScrollSlot.current ?: return
    DisposableEffect(slot, offset) {
        slot.register(offset)
        onDispose { slot.unregister(offset) }
    }
}

/** [rememberScrollState] that also gives the nearest [DockScrollSlot] its dock offset (no-op outside a frame). */
@Composable
fun rememberDockSourceScrollState(): ScrollState {
    val state = rememberScrollState()
    RegisterDockSource(rememberDockOffset(state))
    return state
}

/** [rememberLazyListState] that also gives the nearest [DockScrollSlot] its dock offset (no-op outside a frame). */
@Composable
fun rememberDockSourceLazyListState(): LazyListState {
    val state = rememberLazyListState()
    RegisterDockSource(rememberDockOffset(state))
    return state
}

/**
 * The page scroll in dp that the nearest [ProvideDockScroll] gave, or null when no screen
 * provides one. Shared headers (LibraryHeader, SPage, ACI headers) dock only when this is
 * non-null, so a screen that never opts in keeps today's header. A provided offset of 0
 * (page at rest) means "docking page, title big", which is not the same as "no provider".
 */
val LocalDockOffset = compositionLocalOf<(() -> Float)?> { null }

/**
 * Where the bar's leading control ends, in window pixels (both edges, so RTL works). Reported by
 * [dockLeadAnchor]; the docking title converts it into its own coordinate space with [leadEndDp].
 */
@Stable
class DockLeadState {
    var anchorLeftPx by mutableFloatStateOf(Float.NaN)
        private set
    var anchorRightPx by mutableFloatStateOf(Float.NaN)
        private set

    /** The bar's trailing capsule (both edges, window pixels), reported by [dockTrailAnchor]. */
    var trailLeftPx by mutableFloatStateOf(Float.NaN)
        private set
    var trailRightPx by mutableFloatStateOf(Float.NaN)
        private set

    fun report(leftPx: Float, rightPx: Float) { anchorLeftPx = leftPx; anchorRightPx = rightPx }
    fun clear() { anchorLeftPx = Float.NaN; anchorRightPx = Float.NaN }
    fun reportTrail(leftPx: Float, rightPx: Float) { trailLeftPx = leftPx; trailRightPx = rightPx }
    fun clearTrail() { trailLeftPx = Float.NaN; trailRightPx = Float.NaN }

    /**
     * Where the trailing capsule starts, in dp from the overlay's leading edge, or NaN with no capsule (or an empty one).
     * The docked title gets only the width before it (SPEC batch 2 section 2: it never runs under the capsule).
     */
    fun trailStartDp(overlayLeftPx: Float, overlayRightPx: Float, density: Float, rtl: Boolean): Float {
        if (trailLeftPx.isNaN() || trailRightPx - trailLeftPx < 1f) return Float.NaN
        val px = if (rtl) overlayRightPx - trailRightPx else trailLeftPx - overlayLeftPx
        return max(0f, px / density)
    }

    /**
     * leadEnd in dp measured from the overlay's leading edge, or 0 with no anchor. The overlay spans
     * [overlayLeftPx]..[overlayRightPx] in window pixels.
     */
    fun leadEndDp(overlayLeftPx: Float, overlayRightPx: Float, density: Float, rtl: Boolean): Float {
        val px = if (rtl) overlayRightPx - anchorLeftPx else anchorRightPx - overlayLeftPx
        return if (px.isNaN()) 0f else max(0f, px / density)
    }
}

val LocalDockLeadState = staticCompositionLocalOf<DockLeadState?> { null }

/** Marks the bar's leading control: its trailing edge is where the docked title starts (+12 dp). */
@Composable
fun Modifier.dockLeadAnchor(): Modifier {
    val state = LocalDockLeadState.current ?: return this
    DisposableEffect(state) { onDispose { state.clear() } }
    return this.onGloballyPositioned { c ->
        val b = c.boundsInWindow()
        state.report(b.left, b.right)
    }
}

/** Marks the bar's trailing capsule: the docked title stops 8 dp before it and shrinks or truncates to fit. */
@Composable
fun Modifier.dockTrailAnchor(): Modifier {
    val state = LocalDockLeadState.current ?: return this
    DisposableEffect(state) { onDispose { state.clearTrail() } }
    return this.onGloballyPositioned { c ->
        val b = c.boundsInWindow()
        state.reportTrail(b.left, b.right)
    }
}

/**
 * The docked title's fit (SPEC batch 2): the scale of the small cells (never under [DOCK_MIN_SCALE]) and the width the
 * title may use, in dp. [natural] is the docked title's full width at scale 1.
 */
fun dockFit(natural: Float, available: Float): Pair<Float, Float> {
    if (natural <= 0f || available <= 0f || natural <= available) return 1f to available
    return max(DOCK_MIN_SCALE, available / natural) to available
}

const val DOCK_MIN_SCALE = 0.6f

/** Gives headers inside [content] (LibraryHeader, SPage, ACI headers) the page scroll [offset] in dp. */
@Composable
fun ProvideDockScroll(offset: () -> Float, content: @Composable () -> Unit) {
    val lead = remember { DockLeadState() }
    CompositionLocalProvider(LocalDockOffset provides offset, LocalDockLeadState provides lead, content = content)
}

@Composable
fun ProvideDockScroll(state: ScrollState, content: @Composable () -> Unit) =
    ProvideDockScroll(rememberDockOffset(state), content)

@Composable
fun ProvideDockScroll(state: LazyListState, content: @Composable () -> Unit) =
    ProvideDockScroll(rememberDockOffset(state), content)

@Composable
fun DockingBlockTitle(
    text: String,
    scrollState: ScrollState,
    modifier: Modifier = Modifier,
    barCenter: Dp = DockSpec.BAR_CENTER.dp,
    top: Dp = DockSpec.TOP.dp,
    reduceMotion: Boolean = rememberSystemReduceMotion(),
    markLabel: String? = null,
    dockStart: Dp? = null,
    barSubtitle: String? = null,
) = DockingBlockTitle(text, rememberDockOffset(scrollState), barCenter, modifier, top, reduceMotion, markLabel, dockStart, barSubtitle)

@Composable
fun DockingBlockTitle(
    text: String,
    listState: LazyListState,
    modifier: Modifier = Modifier,
    barCenter: Dp = DockSpec.BAR_CENTER.dp,
    top: Dp = DockSpec.TOP.dp,
    reduceMotion: Boolean = rememberSystemReduceMotion(),
    markLabel: String? = null,
    dockStart: Dp? = null,
    barSubtitle: String? = null,
) = DockingBlockTitle(text, rememberDockOffset(listState), barCenter, modifier, top, reduceMotion, markLabel, dockStart, barSubtitle)

/**
 * The page title that moves into the top bar one letter per scroll step. Draw it as an overlay over
 * the scrolling page ([modifier] fills the page); it never takes touches. One Canvas draws the white
 * band, the hairline and every cell; per-letter springs and the scroll offset are read in the draw
 * phase only, so scrolling does not recompose.
 *
 * [scrollOffset] is the page scroll in dp. [barCenter] is the docked title's vertical centre (71 dp,
 * Freeweights 75 dp); the hairline sits at the bottom of the bar, 2 x [barCenter].
 * [markLabel] is the accessibility label (default [text]). Short pages (no overflow) never dock: use
 * [rememberDockOffset] (or [ProvideDockScroll]) so the offset stays 0.
 * [dockStart] overrides where the docked title starts (default: 12 dp after the [dockLeadAnchor] control, else 16 dp;
 * mirrored under RTL). [barSubtitle] is the explicit one-line subtitle under the docked title (<= 24 chars).
 * Haptics: [Haptics.Kind.Tap] each time a letter lands, [Haptics.Kind.Success] when the title docks
 * (the closest shared kinds to selection and soft).
 */
@Composable
fun DockingBlockTitle(
    text: String,
    scrollOffset: () -> Float,
    barCenter: Dp = DockSpec.BAR_CENTER.dp,
    modifier: Modifier = Modifier,
    top: Dp = DockSpec.TOP.dp,
    reduceMotion: Boolean = rememberSystemReduceMotion(),
    markLabel: String? = null,
    dockStart: Dp? = null,
    barSubtitle: String? = null,
) {
    val cells = remember(text) { titleCells(text) }
    val n = cells.n
    val colors = AllternitTheme.colors
    val ink = colors.textPrimary
    val bg = colors.bgPrimary
    val hairline = colors.textPrimary.copy(alpha = 0.09f)
    val view = LocalView.current

    // One spring per letter (not per cell), driven by the scroll target.
    val letterAnims = remember(text) { List(max(n, 0)) { Animatable(0f) } }
    letterAnims.forEachIndexed { l, anim ->
        LaunchedEffect(text, l, reduceMotion) {
            if (reduceMotion) {
                anim.snapTo(0f)
                return@LaunchedEffect
            }
            val k = DockSpec.letterStiffness(l)
            val spec = spring<Float>(
                dampingRatio = DockSpec.LETTER_DAMPING / (2f * sqrt(k)),
                stiffness = k,
            )
            snapshotFlowOf { dockLetterProgress(dockFrame(scrollOffset(), n, false).t, n, l) }
                .distinctUntilChanged()
                .collectLatest { anim.animateTo(it, spec) }
        }
    }

    // Haptics when the landed count changes.
    LaunchedEffect(text, reduceMotion) {
        var prev = dockFrame(scrollOffset(), n, reduceMotion).landed
        snapshotFlowOf { dockFrame(scrollOffset(), n, reduceMotion).landed }
            .distinctUntilChanged()
            .collectLatest { landed ->
                if (landed != prev) {
                    if (landed == n) Haptics.perform(view, Haptics.Kind.Success)
                    else if (landed > prev) Haptics.perform(view, Haptics.Kind.Tap)
                    prev = landed
                }
            }
    }

    // Coral flash after dock: one clock, per-letter-column delay.
    val maxDelayMs = cells.cols * DockSpec.FLASH_STAGGER_MS
    val flashTotalMs = DockSpec.FLASH_MS + maxDelayMs
    val flash = remember(text) { Animatable(0f) }
    LaunchedEffect(text, reduceMotion) {
        snapshotFlowOf { !reduceMotion && dockFrame(scrollOffset(), n, false).docked }
            .distinctUntilChanged()
            .collectLatest { docked ->
                flash.snapTo(0f)
                if (docked) flash.animateTo(1f, tween(flashTotalMs.toInt(), easing = LinearEasing))
            }
    }

    // Reduced motion: crossfade the page title and the docked title at y >= DOCK / 2.
    val doneState = remember(scrollOffset) { derivedStateOf { reduceMotion && scrollOffset() >= DockSpec.DOCK / 2f } }
    val fade = animateFloatAsState(if (doneState.value) 1f else 0f, tween(150), label = "dock-crossfade")

    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val density = LocalDensity.current.density
    val lead = LocalDockLeadState.current
    var overlayL by remember { mutableFloatStateOf(0f) }
    var overlayR by remember { mutableFloatStateOf(0f) }
    val leadEnd = lead?.leadEndDp(overlayL, overlayR, density, rtl) ?: 0f
    val dockXv = dockStart?.value ?: dockX(leadEnd)
    // The width left of the trailing capsule (8 dp gap), else the bar's width less the 16 dp edge.
    val overlayWdp = max(0f, (overlayR - overlayL) / density)
    val trailStart = lead?.trailStartDp(overlayL, overlayR, density, rtl) ?: Float.NaN
    val availW = if (trailStart.isNaN()) overlayWdp - DockSpec.DOCK_LEAD_ROOT - dockXv else trailStart - 8f - dockXv
    val (fitK, _) = dockFit(cells.cols * (DockSpec.SH / 5f), availW)
    val sub = barSubtitle?.takeIf { barSubtitleAllowed(it) }
    val hasSub = sub != null
    val raise by animateFloatAsState(
        if (hasSub) DockSpec.DOCK_SUB_RAISE else 0f,
        if (reduceMotion) tween(0) else tween(200),
        label = "dock-sub-raise",
    )
    val baseLabel = markLabel ?: text
    val label = if (sub != null) "$baseLabel, $sub" else baseLabel
    val subColor = colors.textSecondary

    Box(
        modifier.fillMaxSize().onGloballyPositioned { c ->
            val b = c.boundsInWindow()
            overlayL = b.left
            overlayR = b.right
        },
    ) {
    Canvas(
        Modifier
            .fillMaxSize()
            .semantics {
                heading()
                contentDescription = label
            },
    ) {
        val d = density
        val y = max(0f, scrollOffset())
        val frame = dockFrame(y, n, reduceMotion)
        val viewW = size.width / d
        val bh = DockSpec.BH
        val sh = DockSpec.SH
        val b = bh / 5f
        val s = sh / 5f
        val topDp = top.value
        val hc = barCenter.value
        // Shrunk to fit the room left of the capsule; whatever still does not fit is cut at the edge (truncated).
        val sk = s * fitK
        val sx0 = if (rtl) viewW - dockXv - cells.cols * sk else dockXv
        val sy0 = dockSmallOriginY(hc, raise) + DockSpec.SH * (1f - fitK) / 2f
        val limitL = viewW - dockXv - availW
        val limitR = dockXv + availW

        // Band that holds the waiting letters; collapses at t .82 -> 1.
        val titleH = cells.lines * bh + (cells.lines - 1) * (bh * 1.36f - bh)
        val bandH = (titleH + DockSpec.BAND_PAD) * frame.bandFactor
        if (bandH > 0.5f) {
            val bandTop = (topDp - 8f) * d
            val bandPx = bandH * d
            drawRect(
                brush = Brush.verticalGradient(
                    colorStops = arrayOf(0f to bg, 0.8f to bg, 1f to bg.copy(alpha = 0f)),
                    startY = bandTop,
                    endY = bandTop + bandPx,
                ),
                topLeft = Offset(0f, bandTop),
                size = Size(size.width, bandPx),
            )
        }

        // Hairline under the bar, appears as the title docks.
        val hairA = 1f - frame.bandFactor
        if (hairA > 0f) {
            drawRect(
                color = hairline.copy(alpha = hairline.alpha * hairA),
                topLeft = Offset(0f, hc * 2f * d),
                size = Size(size.width, d),
            )
        }

        val shiftY = max(0f, y - DockSpec.DOCK)
        val flashClockMs = flash.value * flashTotalMs

        for (i in cells.big.indices) {
            val c = cells.big[i]
            val sm = cells.small[i]
            val x0 = DockSpec.LEFT + c.bx * b
            val y0 = topDp - shiftY + c.li * (bh * 1.36f) + c.by * b
            val x1 = sx0 + sm.x * sk
            val y1 = sy0 + sm.y * sk
            // A docked cell past the room left of the capsule is cut: it fades out as it lands.
            val cut = availW > 0f && (if (rtl) x1 < limitL else x1 + sk > limitR)

            if (reduceMotion) {
                val a = fade.value
                if (a < 1f) cellRect(x0, y0, b, 0f, ink.copy(alpha = ink.alpha * (1f - a)), d)
                if (a > 0f && !cut) cellRect(x1, y1, sk, 0f, ink.copy(alpha = ink.alpha * a), d)
                continue
            }

            val pk = letterAnims[c.letter].value.coerceIn(0f, 1f)
            if (cut && pk >= 0.999f) continue
            val sz = b + (sk - b) * pk
            val arc = sin(PI.toFloat() * pk)
            val hop = -arc * (8f + (c.letter % 3) * 3f)
            val rot = arc * (if (c.letter % 2 == 1) 18f else -18f)
            val x = x0 + (x1 - x0) * pk
            val yy = y0 + (y1 - y0) * pk + hop
            val color = when {
                frame.docked -> {
                    val local = (flashClockMs - sm.x * DockSpec.FLASH_STAGGER_MS) / DockSpec.FLASH_MS
                    if (local > 0f && local < 1f) lerp(ink, CORAL, sin(PI.toFloat() * local)) else ink
                }
                pk > 0.001f && pk < 0.999f -> CORAL
                else -> ink
            }
            cellRect(x, yy, sz, rot, if (cut) color.copy(alpha = color.alpha * (1f - pk)) else color, d)
        }
    }
    if (sub != null) {
        Text(
            sub,
            modifier = Modifier
                .padding(start = dockXv.dp, top = (barCenter.value + DockSpec.DOCK_SUB_TOP).dp)
                .then(if (availW > 0f) Modifier.widthIn(max = availW.dp) else Modifier)
                .clearAndSetSemantics {}
                .graphicsLayer {
                    val f = barSubtitleFrame(
                        dockFrame(max(0f, scrollOffset()), n, reduceMotion).t,
                        reduceMotion,
                        false,
                    )
                    alpha = if (reduceMotion) fade.value else f.opacity
                    translationY = f.rise * density
                    renderEffect = if (f.blur > 0.01f && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                        BlurEffect(f.blur * density, f.blur * density, TileMode.Decal)
                    } else null
                },
            color = subColor,
            fontSize = DockSpec.DOCK_SUB_SIZE.sp,
            maxLines = 1,
            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
            textAlign = TextAlign.Start,
        )
    }
    }
}

private val CORAL = PixelCoral

/** One block: 85% of the cell, 7.5% inset, corner .18 of its size, rotated about its centre. */
private fun DrawScope.cellRect(x: Float, y: Float, sz: Float, deg: Float, color: Color, d: Float) {
    val side = sz * 0.85f * d
    val left = (x + sz * 0.075f) * d
    val top = (y + sz * 0.075f) * d
    val r = sz * 0.18f * d
    if (deg == 0f) {
        drawRoundRect(color, Offset(left, top), Size(side, side), CornerRadius(r, r))
    } else {
        rotate(deg, Offset(left + side / 2f, top + side / 2f)) {
            drawRoundRect(color, Offset(left, top), Size(side, side), CornerRadius(r, r))
        }
    }
}

private fun <T> snapshotFlowOf(block: () -> T) = androidx.compose.runtime.snapshotFlow(block)

/**
 * The page description under a docking title: fades, blurs (API 31+) and drifts down as the page
 * scrolls (`f = min(1, y / (DOCK * .6))`, opacity 1-f, blur f*3, drift y*.35). Under reduced motion it
 * only crossfades at y >= DOCK / 2.
 */
@Composable
fun Modifier.dockDescription(
    scrollOffset: () -> Float,
    reduceMotion: Boolean = rememberSystemReduceMotion(),
): Modifier {
    val done = remember(scrollOffset) { derivedStateOf { scrollOffset() >= DockSpec.DOCK / 2f } }
    val reducedAlpha = animateFloatAsState(if (reduceMotion && done.value) 0f else 1f, tween(150), label = "dock-desc")
    return this.graphicsLayer {
        if (reduceMotion) {
            alpha = reducedAlpha.value
        } else {
            val frame = dockFrame(scrollOffset(), 1, false)
            alpha = frame.descOpacity
            translationY = frame.descDrift * density
            renderEffect = if (frame.descBlur > 0.01f && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                BlurEffect(frame.descBlur * density, frame.descBlur * density, TileMode.Decal)
            } else null
        }
    }
}

/** Cells and total columns of [text] on one row (the glyph table is [BlockGlyphs]). */
fun blockLayout(text: String): Pair<List<Pair<Int, Int>>, Int> {
    val cells = ArrayList<Pair<Int, Int>>()
    var col = 0
    for (ch in text.uppercase()) {
        if (ch == ' ') {
            col += DockSpec.GLYPH_SPACE
            continue
        }
        val g = cellsOf(ch) ?: continue
        cells += g.map { (x, y) -> (x + col) to y }
        col += advanceOf(ch)
    }
    return cells to max(0, col - 1)
}

/** A static block-letter title on one row, [height] tall. The label is the plain text. */
@Composable
fun BlockText(
    text: String,
    modifier: Modifier = Modifier,
    height: Dp = DockSpec.BH.dp,
    color: Color = AllternitTheme.colors.textPrimary,
) {
    val (cells, cols) = remember(text) { blockLayout(text) }
    val width = height * (cols.toFloat() / BlockGlyphs.ROWS)
    Canvas(modifier.size(width, height).semantics { contentDescription = text }) {
        val scale = size.height / (BlockGlyphs.ROWS * BlockGlyphs.CELL)
        val off = (BlockGlyphs.CELL - BlockGlyphs.BLOCK) / 2f
        val side = BlockGlyphs.BLOCK * scale
        val r = BlockGlyphs.RADIUS * scale
        cells.forEach { (cx, cy) ->
            drawRoundRect(
                color,
                Offset((cx * BlockGlyphs.CELL + off) * scale, (cy * BlockGlyphs.CELL + off) * scale),
                Size(side, side),
                CornerRadius(r, r),
            )
        }
    }
}

/** A static title that wraps at 316 dp the way the docking title does (line pitch BH x 1.36). */
@Composable
fun BlockTitle(
    text: String,
    modifier: Modifier = Modifier,
    height: Dp = DockSpec.BH.dp,
    color: Color = AllternitTheme.colors.textPrimary,
) {
    val lines = remember(text, height) { wrapLines(text, height.value, DockSpec.TITLE_MAX_WIDTH) }
    Column(
        modifier.semantics { contentDescription = text },
        verticalArrangement = Arrangement.spacedBy(height * 0.36f),
    ) {
        lines.forEach { BlockText(it, height = height, color = color) }
    }
}
