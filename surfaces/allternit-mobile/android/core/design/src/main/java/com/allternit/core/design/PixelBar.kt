package com.allternit.core.design

import android.provider.Settings
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

/**
 * H1 progress bar: 4 dp tall, the fill's leading edge is a 12 x 2 pixel dither of 2 dp cells ([pixelEdge]).
 * [fraction] is the real 0..1 progress. Reduced motion (animator scale 0) snaps instead of easing.
 * Used by the generation card and the download progress.
 */
@Composable
fun PixelBar(fraction: Double, modifier: Modifier = Modifier, rounded: Boolean = true) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val reduce = remember(context) {
        runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)
    }
    val f by animateFloatAsState(fraction.toFloat(), if (reduce) tween(0) else tween(300), label = "pixelBar")
    val ink = c.textPrimary
    Box(modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(if (rounded) 2.dp else 0.dp)).background(c.fillNeutral)) {
        Canvas(Modifier.fillMaxWidth().height(4.dp)) {
            val edge = size.width * f.coerceIn(0f, 1f)
            drawRect(ink, Offset.Zero, Size(edge, size.height))
            val cell = 2.dp.toPx()
            for (i in 0 until 12) for (j in 0 until 2) {
                if (pixelEdge(i, j)) drawRect(ink, Offset(edge + i * cell, j * cell), Size(cell, cell))
            }
        }
    }
}
