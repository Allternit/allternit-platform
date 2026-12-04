package com.allternit.core.design

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** Per-column delay of the sweep and the length of one block's dip (web LockupSweep: 18 ms, 700 ms). */
private const val SWEEP_STEP_MS = 18f
private const val SWEEP_DIP_MS = 700f

/**
 * The A://TERNIT lockup with a suffix (web `LockupSweep`, Catalog hero): the pixel mark, TERNIT and [suffix] in block
 * type. Every [everyMs] a light runs across the blocks column by column: each block dips to 25% and toward coral, then
 * comes back. The A core stays coral. Reduced motion (system animations off): static.
 */
@Composable
fun LockupSweep(
    suffix: String,
    height: Dp = 14.dp,
    ink: Color = AllternitTheme.colors.textPrimary,
    everyMs: Long = 7000,
    modifier: Modifier = Modifier,
    /** Pass the app's own Reduce motion switch too; defaults to the system setting. */
    reduced: Boolean = rememberReducedMotion(),
) {
    val (letters, textCols) = PixelGlyphs.layout("TERNIT $suffix".trim())
    val cols = maxOf(15, textCols)
    val total = cols * SWEEP_STEP_MS + SWEEP_DIP_MS
    // -1 = resting; otherwise ms since the current sweep started.
    val clock = remember(suffix) { Animatable(-1f) }
    LaunchedEffect(suffix, reduced) {
        if (reduced) { clock.snapTo(-1f); return@LaunchedEffect }
        while (true) {
            delay(everyMs)
            clock.snapTo(0f)
            clock.animateTo(total, tween(total.toInt(), easing = LinearEasing))
            clock.snapTo(-1f)
        }
    }
    val width = height * (cols.toFloat() / PixelGlyphs.ROWS)
    Canvas(modifier.size(width, height).semantics { contentDescription = "Allternit $suffix".trim() }) {
        val scale = minOf(size.height / (PixelGlyphs.ROWS * PixelGlyphs.CELL), size.width / (cols * PixelGlyphs.CELL))
        val ms = clock.value
        val off = (PixelGlyphs.CELL - PixelGlyphs.BLOCK) / 2f
        fun block(cell: Pair<Int, Int>, color: Color, sweep: Boolean) {
            var alpha = 1f
            var tint = color
            if (sweep && ms >= 0f) {
                val p = ((ms - cell.first * SWEEP_STEP_MS) / SWEEP_DIP_MS)
                if (p in 0f..1f) {
                    // 0 -> 0.35: fade to 0.25 and toward coral; 0.35 -> 1: back.
                    val k = if (p < 0.35f) p / 0.35f else 1f - (p - 0.35f) / 0.65f
                    alpha = 1f - 0.75f * k
                    tint = lerp(color, PixelCoral, k)
                }
            }
            drawRoundRect(
                color = tint.copy(alpha = tint.alpha * alpha),
                topLeft = Offset((cell.first * PixelGlyphs.CELL + off) * scale, (cell.second * PixelGlyphs.CELL + off) * scale),
                size = Size(PixelGlyphs.BLOCK * scale, PixelGlyphs.BLOCK * scale),
                cornerRadius = CornerRadius(1.5f * scale, 1.5f * scale),
            )
        }
        PixelGlyphs.markCells.forEach { block(it, ink, true) }
        letters.forEach { block(it, ink, true) }
        block(PixelGlyphs.coreCell, PixelCoral, false)
    }
}
