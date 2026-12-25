package com.allternit.core.design

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Spell-in pace: about 35 ms per letter, ease-out (iOS ShellWordmark, #3345). */
private const val LETTER_MS = 35
private val SpellEase = CubicBezierEasing(0f, 0f, 0.58f, 1f)

/** False when the system has animations off (Settings > Remove animations), so the mark stays static. */
@Composable
private fun animationsOn(): Boolean {
    val resolver = LocalContext.current.contentResolver
    return remember {
        try {
            android.provider.Settings.Global.getFloat(resolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) > 0f
        } catch (_: Exception) {
            true
        }
    }
}

/**
 * 0 -> 1 across [letters] letters, restarted whenever [key] changes (a mode switch), so call sites
 * need no change. Starts at 1 and stays there when animations are off.
 */
@Composable
private fun spellProgress(key: Any, letters: Int): Float {
    val on = animationsOn()
    val progress = remember(key) { Animatable(if (on) 0f else 1f) }
    LaunchedEffect(key) {
        if (on) {
            progress.snapTo(0f)
            progress.animateTo(1f, tween(durationMillis = LETTER_MS * letters.coerceAtLeast(1), easing = SpellEase))
        }
    }
    return progress.value
}

/** The A core block's coral (#D97757), the same on every mark. */
val PixelCoral = Color(0xFFD97757)

/** MatrixLogo.svg's sand blocks (#D4B08C). */
val MatrixSand = Color(0xFFD4B08C)

/**
 * The pixel A://TERNIT wordmark with an optional pixel-letter suffix (iOS PixelWordmark,
 * web AProtocolWordmark): the A:// mark in cols 0–14, letters at pitch 6 from col 16,
 * 10-unit cells with 8.5 blocks and 1.5 corner radius, the A core block in coral.
 */
@Composable
fun PixelWordmark(
    height: Dp = 16.dp,
    suffix: String = "",
    /** null: the text colour, dressed by the Look's logo choice. A colour of the caller's own is drawn as given. */
    ink: Color? = null,
    modifier: Modifier = Modifier,
    /** Draw only [suffix]: no A:// mark, no TERNIT (Bots and ACI; Eoj 2026-11-24). */
    wordOnly: Boolean = false,
) {
    val bare = wordOnly && suffix.isNotEmpty()
    val (letters, cols) = if (bare) PixelGlyphs.layout(suffix, start = 0) else PixelGlyphs.layout("TERNIT $suffix".trim())
    val width = height * (cols.toFloat() / PixelGlyphs.ROWS)
    val label = if (bare) suffix else "Allternit $suffix".trim()
    // Letters in the spelled word: "A://TERNIT" is 10, a bare suffix is its own length.
    val spell = spellProgress(label, if (bare) suffix.length else 10 + suffix.length)
    val reveal = spell * cols
    val paint = markPaint(ink)
    Canvas(modifier.size(width, height).graphicsLayer { alpha = paint.alpha }.semantics { contentDescription = label }) {
        // Fit both ways: when the row is narrower than the wordmark (drawer header with two
        // buttons), scale down instead of drawing past the box into the buttons (Moto/emulator run).
        val scale = minOf(size.height / (PixelGlyphs.ROWS * PixelGlyphs.CELL), size.width / (cols * PixelGlyphs.CELL))
        if (!bare) PixelGlyphs.markCells.filter { it.first < reveal }.forEach { pixel(it, scale, paint.ink) }
        letters.filter { it.first < reveal }.forEach { pixel(it, scale, paint.ink) }
        if (!bare && PixelGlyphs.coreCell.first < reveal) pixel(PixelGlyphs.coreCell, scale, paint.core)
    }
}

private class MarkPaint(val ink: Color, val core: Color, val alpha: Float)

/**
 * The colours of the A:// mark (web useLookLogo). Off, the Look hands over Original at full strength,
 * so the mark is as always. A logo in one colour takes the coral core with it.
 */
@Composable
private fun markPaint(ink: Color?): MarkPaint {
    if (ink != null) return MarkPaint(ink, PixelCoral, 1f)
    val text = AllternitTheme.colors.textPrimary
    val logo = LocalLookChrome.current.logo
    val style = when (logo.style) {
        LookLogoStyle.Original -> null
        LookLogoStyle.Ink, LookLogoStyle.Ghost -> text
        LookLogoStyle.Golden -> Color(0xFFE8B84A)
        LookLogoStyle.Terminal -> Color(0xFF3DDC84)
        LookLogoStyle.Coral -> PixelCoral
    }
    val own = logo.color ?: style
    val alpha = (if (logo.style == LookLogoStyle.Ghost) 0.42f else 1f) * logo.opacity
    return MarkPaint(own ?: text, own ?: PixelCoral, alpha.coerceIn(0f, 1f))
}

/** The condensed A:// mark (iOS AProtocolMark): the wordmark's A:// with its coral core, 3:1. */
@Composable
fun AProtocolMark(height: Dp = 14.dp, ink: Color? = null, modifier: Modifier = Modifier) {
    val paint = markPaint(ink)
    Canvas(modifier.size(height * 3, height).graphicsLayer { alpha = paint.alpha }.semantics { contentDescription = "A://" }) {
        val scale = size.height / (PixelGlyphs.ROWS * PixelGlyphs.CELL)
        PixelGlyphs.markCells.forEach { pixel(it, scale, paint.ink) }
        pixel(PixelGlyphs.coreCell, scale, paint.core)
    }
}

/**
 * The Allternit matrix mark (iOS Assets MatrixLogo.svg): the pixel A on an 18-unit pitch,
 * 14-unit blocks, coral core. [ink] defaults to the sand of the model chip; the drawer's
 * Phones button draws it in the text colour (iOS AllternitMarkView).
 */
@Composable
fun MatrixLogo(size: Dp, ink: Color = MatrixSand, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size)) {
        val s = this.size.width / 100f
        val r = CornerRadius(2f * s, 2f * s)
        fun block(x: Int, y: Int, color: Color) =
            drawRoundRect(color, topLeft = Offset(x * s, y * s), size = Size(14f * s, 14f * s), cornerRadius = r)
        listOf(43 to 7, 25 to 25, 61 to 25, 7 to 43, 25 to 43, 61 to 43, 79 to 43, 7 to 61, 79 to 61, 7 to 79, 79 to 79)
            .forEach { (x, y) -> block(x, y, ink) }
        block(43, 43, PixelCoral)
    }
}

/**
 * The pixel GIZZI CODE lockup the Code drawer shows (iOS GizziCodeWordmark, without the
 * Gizzi head mark): 10-unit cells, 8.5 blocks.
 */
@Composable
fun GizziCodeWordmark(height: Dp = 15.dp, ink: Color = AllternitTheme.colors.textPrimary) {
    val rows = PixelGlyphs.gizziCodeRows
    val reveal = spellProgress("gizzi code", 10) * rows[0].length
    val width = height * (rows[0].length / 5f)
    Canvas(Modifier.size(width, height).semantics { contentDescription = "gizzi code" }) {
        val scale = size.height / 50f
        rows.forEachIndexed { y, row ->
            row.forEachIndexed { x, cell -> if (cell == '#' && x < reveal) pixel(x to y, scale, ink) }
        }
    }
}

private fun DrawScope.pixel(cell: Pair<Int, Int>, scale: Float, color: Color) {
    val off = (PixelGlyphs.CELL - PixelGlyphs.BLOCK) / 2f
    drawRoundRect(
        color = color,
        topLeft = Offset((cell.first * PixelGlyphs.CELL + off) * scale, (cell.second * PixelGlyphs.CELL + off) * scale),
        size = Size(PixelGlyphs.BLOCK * scale, PixelGlyphs.BLOCK * scale),
        cornerRadius = CornerRadius(1.5f * scale, 1.5f * scale),
    )
}

/** The grid, copied from iOS PixelWordmark.swift. Letters come from the generated [BlockGlyphs]. */
object PixelGlyphs {
    const val CELL = 10f
    const val BLOCK = 8.5f
    const val ROWS = 5
    private const val TERNIT_START = 16
    private const val PITCH = BlockGlyphs.PITCH
    private const val SPACE_COLS = BlockGlyphs.SPACE

    val markCells: List<Pair<Int, Int>> = listOf(
        2 to 0, 1 to 1, 3 to 1, 0 to 2, 1 to 2, 3 to 2, 4 to 2, 0 to 3, 4 to 3, 0 to 4, 4 to 4,
        6 to 1, 6 to 3,
        8 to 3, 8 to 4, 9 to 2, 10 to 0, 10 to 1,
        12 to 3, 12 to 4, 13 to 2, 14 to 0, 14 to 1,
    )
    val coreCell: Pair<Int, Int> = 2 to 2

    val gizziCodeRows = listOf(
        ".###..###.#####.#####.###....####..###..####..#####",
        "#......#.....#.....#...#....#.....#...#.#...#.#....",
        "#.###..#....#.....#....#....#.....#...#.#...#.####.",
        "#...#..#...#.....#.....#....#.....#...#.#...#.#....",
        ".###..###.#####.#####.###....####..###..####..#####",
    )

    /** Every inked letter cell and the total column count (iOS PixelWordmark.layout). */
    fun layout(word: String, start: Int = TERNIT_START): Pair<List<Pair<Int, Int>>, Int> {
        val cells = mutableListOf<Pair<Int, Int>>()
        var col = start
        for (ch in word.uppercase()) {
            if (ch == ' ') {
                col += SPACE_COLS
                continue
            }
            BlockGlyphs.glyphs[ch]?.let { glyph -> cells += glyph.map { (x, y) -> (x + col) to y } }
            col += PITCH
        }
        return cells to (col - 1)
    }
}

/**
 * A bot name or sentence with every "A://" drawn as the pixel mark (iOS BotNameText, web
 * BotName / BotNameText). [fontSize] is the font size the text runs at; the mark is 0.78 of it.
 */
@androidx.compose.runtime.Composable
fun BotNameText(
    text: String,
    fontSize: androidx.compose.ui.unit.TextUnit = androidx.compose.ui.unit.TextUnit(15f, androidx.compose.ui.unit.TextUnitType.Sp),
    color: Color = AllternitTheme.colors.textPrimary,
    modifier: Modifier = Modifier,
    overflow: androidx.compose.ui.text.style.TextOverflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
    fontWeight: androidx.compose.ui.text.font.FontWeight? = null,
    maxLines: Int = Int.MAX_VALUE,
    /** Extra text style (font family, letter spacing); the explicit params above win. */
    style: androidx.compose.ui.text.TextStyle = androidx.compose.ui.text.TextStyle.Default,
    textAlign: androidx.compose.ui.text.style.TextAlign? = null,
) {
    val parts = text.split("A://")
    val markHeight = fontSize * 0.78f
    val annotated = androidx.compose.ui.text.buildAnnotatedString {
        append(parts[0])
        parts.drop(1).forEach { part ->
            appendInlineContent("aprotocol", "A://")
            append(part)
        }
    }
    val inline = mapOf(
        "aprotocol" to androidx.compose.foundation.text.InlineTextContent(
            androidx.compose.ui.text.Placeholder(
                width = markHeight * 3f,
                height = markHeight,
                placeholderVerticalAlign = androidx.compose.ui.text.PlaceholderVerticalAlign.TextCenter,
            ),
        ) { AProtocolMark(height = with(androidx.compose.ui.platform.LocalDensity.current) { markHeight.toDp() }, ink = color) },
    )
    androidx.compose.material3.Text(
        annotated,
        inlineContent = inline,
        color = color,
        fontSize = fontSize,
        fontWeight = fontWeight,
        maxLines = maxLines,
        overflow = overflow,
        style = style,
        textAlign = textAlign,
        modifier = modifier.semantics { contentDescription = text },
    )
}
