package com.allternit.core.design

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * H1 "Blocks then dots" reveal (handoffs/dither-reveal-2026-12-01/H1-SPEC.md).
 *
 * Pure level/maths functions plus [renderLevel], which paints one level of a preview picture on a
 * transparent background (D3: paper is never painted). The caller owns the cache, the 600 ms wipe,
 * the 900 ms pop-in and reduced motion (D5-D7). `feature:chat` depends on this module, so the
 * generation stage is mirrored as [DitherStage]; map `GenerationStage` onto it at the call site.
 */
enum class DitherStage { Other, Saving, Downloading }

private val BAYER_4 = intArrayOf(0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5)

/** Level 0..6 chosen from the REAL fraction only; gate B: downloading follows bytes/total. */
fun h1Level(fraction: Double?, stage: DitherStage = DitherStage.Other, bytes: Long? = null, totalBytes: Long? = null): Int {
    if (stage == DitherStage.Saving) return 6
    var f = fraction
    if (stage == DitherStage.Downloading) {
        if (bytes == null || totalBytes == null || totalBytes <= 0) return 6
        f = bytes.toDouble() / totalBytes
    }
    if (f == null || f.isNaN()) return 0
    return when {
        f >= 0.93 -> 6
        f >= 0.8 -> 5
        f >= 0.66 -> 4
        f >= 0.5 -> 3
        f >= 0.32 -> 2
        f >= 0.15 -> 1
        else -> 0
    }
}

/** Levels never go down within one job. */
fun nextLevel(current: Int, wanted: Int): Int = max(current, wanted)

/** Bayer 4x4 threshold in (0,1) for cell column [x], row [y]. */
fun bayer(x: Int, y: Int): Double = (BAYER_4[(y and 3) * 4 + (x and 3)] + 0.5) / 16

/** 1-bit decision: is the cell ink? D4: light ink flips the tone. */
fun bitOn(lum: Double, bayer: Double, inkIsLight: Boolean): Boolean {
    val tone = if (inkIsLight) 1 - lum else lum
    return tone < 0.5 + (bayer - 0.5) * 0.9
}

/** One of four absolute grays, 20..245 (same in both themes). */
fun grayValue(lum: Double, bayer: Double): Int {
    val step = min(3, floor(lum * 3 + bayer).toInt())
    return step * 75 + 20
}

fun dotRadius(tone: Double, pitch: Double): Double = max(0.5, (1 - tone * 0.75) * pitch * 0.62)

/** Scan-line row in px for the time-based wipe (600 ms from the top). */
fun wipeY(ms: Double, height: Int): Int = (min(1.0, ms / 600.0) * height).roundToInt()

/** Share of cells shown by the level-0 pop-in: 15% to all over 900 ms. */
fun popShare(ms: Double): Double = 0.15 + 0.85 * min(1.0, ms / 900.0)

/** Pixel [i] (0..11) of row [j] (0..1) after a bar's fill edge; on when bayer(i, j) > i/12. */
fun pixelEdge(i: Int, j: Int): Boolean = bayer(i, j) > i / 12.0

/** Stable per-cell value in [0,1) for the pop-in; a cell shows when it is <= [popShare]. */
fun popHash(col: Int, row: Int): Double {
    var h = col * 374761393 + row * 668265263
    h = (h xor (h ushr 13)) * 1274126177
    h = h xor (h ushr 16)
    return (h and 0xFFFFFF) / 16777216.0
}

private fun lumOf(argb: Int): Double {
    val r = (argb shr 16) and 0xFF
    val g = (argb shr 8) and 0xFF
    val b = argb and 0xFF
    return (0.299 * r + 0.587 * g + 0.114 * b) / 255
}

/**
 * Paints [level] (0..6) of [source] into a [w] x [h] px bitmap on a transparent background.
 * [density] is px per dp; blocks are painted at dp resolution via setPixels and scaled up with
 * smoothing off, dots at min(density, 2) and scaled to size. Level 6 is the sharp picture.
 * [pop] (level 0 only) is the share of cells shown, see [popShare].
 */
fun renderLevel(
    source: Bitmap,
    w: Int,
    h: Int,
    level: Int,
    inkArgb: Int,
    inkIsLight: Boolean,
    density: Float,
    pop: Double = 1.0,
): Bitmap {
    if (level >= 6) return Bitmap.createScaledBitmap(source, w, h, true)
    val d = max(1f, density)
    val dpW = max(1, (w / d).roundToInt())
    val dpH = max(1, (h / d).roundToInt())

    fun sample(cx: Double, cy: Double): Int {
        val sx = (cx / dpW * source.width).toInt().coerceIn(0, source.width - 1)
        val sy = (cy / dpH * source.height).toInt().coerceIn(0, source.height - 1)
        return source.getPixel(sx, sy)
    }

    if (level <= 2) {
        val cell = when (level) { 0 -> 12; 1 -> 8; else -> 6 }
        val inset = if (level == 2) 0 else 1
        val side = if (level == 2) cell - 1 else cell - 2
        val px = IntArray(dpW * dpH) // zero = transparent
        val cols = (dpW + cell - 1) / cell
        val rows = (dpH + cell - 1) / cell
        for (row in 0 until rows) for (col in 0 until cols) {
            if (level == 0 && popHash(col, row) > pop) continue
            val c = sample(col * cell + cell / 2.0, row * cell + cell / 2.0)
            val lum = lumOf(c)
            val b = bayer(col, row)
            val color = if (level == 2) {
                val g = grayValue(lum, b)
                (0xFF shl 24) or (g shl 16) or (g shl 8) or g
            } else {
                if (!bitOn(lum, b, inkIsLight)) continue
                inkArgb
            }
            val x0 = col * cell + inset
            val y0 = row * cell + inset
            for (y in y0 until min(dpH, y0 + side)) {
                for (x in x0 until min(dpW, x0 + side)) px[y * dpW + x] = color
            }
        }
        val small = Bitmap.createBitmap(dpW, dpH, Bitmap.Config.ARGB_8888)
        small.setPixels(px, 0, dpW, 0, 0, dpW, dpH)
        if (dpW == w && dpH == h) return small
        return Bitmap.createScaledBitmap(small, w, h, false)
    }

    val pitch = when (level) { 3 -> 10.0; 4 -> 6.0; else -> 3.5 }
    val scale = min(d, 2f)
    val sw = max(1, (dpW * scale).roundToInt())
    val sh = max(1, (dpH * scale).roundToInt())
    val out = Bitmap.createBitmap(sw, sh, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(out)
    val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    val cols = floor(dpW / pitch).toInt() + 1
    val rows = floor(dpH / pitch).toInt() + 1
    for (row in 0 until rows) for (col in 0 until cols) {
        val cx = (col + 0.5) * pitch
        val cy = (row + 0.5) * pitch
        if (cx > dpW + pitch / 2 || cy > dpH + pitch / 2) continue
        val c = sample(cx.coerceAtMost(dpW - 0.01), cy.coerceAtMost(dpH - 0.01))
        val lum = lumOf(c)
        val tone = if (inkIsLight) 1 - lum else lum
        paint.color = (0xFF shl 24) or (c and 0xFFFFFF)
        canvas.drawCircle((cx * scale).toFloat(), (cy * scale).toFloat(), (dotRadius(tone, pitch) * scale).toFloat(), paint)
    }
    return if (sw == w && sh == h) out else Bitmap.createScaledBitmap(out, w, h, true)
}
