package com.allternit.core.design

import android.content.Context
import android.provider.Settings
import androidx.annotation.DrawableRes
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * The 17 one-shot glyph motions of the approved Settings look (web `icons.part.jsx` MOTION map).
 * Each is a whole-glyph transform, plus a halo ring (Halo) or two sparks (Breathe).
 */
enum class GlyphMotion(val durationMs: Int) {
    Spin(620), Bob(440), Rise(480), Click(420), Swipe(440), Ring(620), Halo(900), Breathe(900), Pop(360),
    Spark(560), Spread(440), Glow(560), Step(500), Snap(460), Beat(560), Buzz(380), Drift(620),
}

private val ByDrawable: Map<String, GlyphMotion> = mapOf(
    "ph_user_circle" to GlyphMotion.Bob, "ph_gear" to GlyphMotion.Spin, "ph_user" to GlyphMotion.Bob,
    "ph_buildings" to GlyphMotion.Rise, "ph_lock" to GlyphMotion.Click, "ph_credit_card" to GlyphMotion.Swipe,
    "ph_bell" to GlyphMotion.Ring, "ph_microphone" to GlyphMotion.Halo, "ph_brain" to GlyphMotion.Breathe,
    "ph_chat_text" to GlyphMotion.Pop, "ph_chat_circle_text" to GlyphMotion.Pop, "ph_cpu" to GlyphMotion.Beat,
    "ph_graph" to GlyphMotion.Spark, "ph_code" to GlyphMotion.Spread, "ph_devices" to GlyphMotion.Bob,
    "ph_desktop" to GlyphMotion.Glow, "ph_paw_print" to GlyphMotion.Step, "ph_puzzle_piece" to GlyphMotion.Snap,
    "ph_pulse" to GlyphMotion.Beat, "ph_shield_check" to GlyphMotion.Pop, "ph_vibrate" to GlyphMotion.Buzz,
    "ph_wind" to GlyphMotion.Drift, "ph_palette" to GlyphMotion.Step, "ph_sliders_horizontal" to GlyphMotion.Swipe,
    "ph_sign_out" to GlyphMotion.Swipe,
)

/** Motion for a `ph_*` drawable; anything not in the approved set gets the quiet [GlyphMotion.Bob] (default D). */
fun glyphMotionFor(context: Context, @DrawableRes icon: Int): GlyphMotion {
    val name = runCatching { context.resources.getResourceEntryName(icon) }.getOrNull()
    return ByDrawable[name] ?: GlyphMotion.Bob
}

/** True when the system animator scale is 0 (Developer options / battery saver / accessibility "remove animations"). */
fun systemAnimationsOff(context: Context): Boolean =
    runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)

private val Overshoot = CubicBezierEasing(0.3f, 1.4f, 0.5f, 1f)
private val OvershootBig = CubicBezierEasing(0.3f, 1.5f, 0.5f, 1f)
private val OvershootHuge = CubicBezierEasing(0.3f, 1.6f, 0.5f, 1f)
private val Spin90 = CubicBezierEasing(0.3f, 1.3f, 0.5f, 1f)

/** Progress 0..1 of a segment that starts at [startMs] and lasts [dur], run through [e]. */
private fun seg(ms: Float, dur: Float, e: Easing = LinearEasing, startMs: Float = 0f): Float =
    e.transform(((ms - startMs) / dur).coerceIn(0f, 1f))

/** Linear interpolation through keyframes at fractions [ts] with values [vs]. */
private fun kf(p: Float, ts: FloatArray, vs: FloatArray): Float {
    if (p <= ts[0]) return vs[0]
    for (i in 1 until ts.size) {
        if (p <= ts[i]) {
            val f = (p - ts[i - 1]) / (ts[i] - ts[i - 1])
            return vs[i - 1] + (vs[i] - vs[i - 1]) * f
        }
    }
    return vs[vs.size - 1]
}

private fun fa(vararg v: Float) = v

/** Applies the motion at [ms] elapsed; at `ms == durationMs` every motion is the identity. */
private fun GraphicsLayerScope.applyMotion(m: GlyphMotion, ms: Float) {
    val w = size.width
    val p = seg(ms, m.durationMs.toFloat())
    when (m) {
        GlyphMotion.Spin -> rotationZ = 90f * seg(ms, 620f, Spin90)
        GlyphMotion.Bob -> translationY = w * kf(p, fa(0f, .4f, 1f), fa(0f, -.14f, 0f))
        GlyphMotion.Rise -> { transformOrigin = TransformOrigin(0.5f, 1f); scaleY = 0.6f + 0.4f * seg(ms, 480f, OvershootBig) }
        GlyphMotion.Click -> {
            translationY = w * kf(p, fa(0f, .35f, .7f, 1f), fa(0f, .10f, -.04f, 0f))
            val s = kf(p, fa(0f, .35f, 1f), fa(1f, .92f, 1f)); scaleX = s; scaleY = s
        }
        GlyphMotion.Swipe -> {
            val e = seg(ms, 440f, Overshoot)
            translationX = -.22f * w * (1f - e); alpha = (.25f + .75f * e).coerceIn(0f, 1f)
        }
        GlyphMotion.Ring -> {
            transformOrigin = TransformOrigin(0.5f, 0.06f)
            rotationZ = kf(p, fa(0f, .15f, .35f, .55f, .75f, 1f), fa(0f, 16f, -13f, 8f, -4f, 0f))
        }
        GlyphMotion.Halo -> { val s = kf(seg(ms, 320f), fa(0f, .6f, 1f), fa(.78f, 1.14f, 1f)); scaleX = s; scaleY = s }
        GlyphMotion.Breathe -> { val s = kf(p, fa(0f, .5f, 1f), fa(1f, 1.12f, 1f)); scaleX = s; scaleY = s }
        GlyphMotion.Pop -> { val s = kf(seg(ms, 360f), fa(0f, .6f, 1f), fa(.78f, 1.14f, 1f)); scaleX = s; scaleY = s }
        GlyphMotion.Spark -> {
            val e = seg(ms, 560f, Overshoot)
            rotationZ = -28f * (1f - e); val s = .85f + .15f * e; scaleX = s; scaleY = s
        }
        GlyphMotion.Spread -> scaleX = 0.7f + 0.3f * seg(ms, 440f, OvershootHuge)
        GlyphMotion.Glow -> { val e = seg(ms, 560f, LinearOutSlowInEasing); alpha = .3f + .7f * e; translationY = .08f * w * (1f - e) }
        GlyphMotion.Step -> { translationY = w * kf(p, fa(0f, .4f, 1f), fa(0f, -.10f, 0f)); rotationZ = kf(p, fa(0f, .4f, 1f), fa(0f, -18f, 0f)) }
        GlyphMotion.Snap -> {
            val e = seg(ms, 460f, OvershootHuge)
            translationX = -.16f * w * (1f - e); translationY = -.12f * w * (1f - e); rotationZ = -12f * (1f - e)
        }
        GlyphMotion.Beat -> { val s = kf(p, fa(0f, .25f, .5f, .7f, 1f), fa(1f, 1.16f, .94f, 1.07f, 1f)); scaleX = s; scaleY = s }
        GlyphMotion.Buzz -> translationX = w * kf(p, fa(0f, .2f, .4f, .6f, .8f, 1f), fa(0f, -.08f, .08f, -.05f, .04f, 0f))
        GlyphMotion.Drift -> { val e = seg(ms, 620f, LinearOutSlowInEasing); translationX = -.18f * w * (1f - e); alpha = .35f + .65f * e }
    }
}

/**
 * A `ph_*` drawable with a one-shot motion. Plays when [playKey] changes (row press) and, with
 * [playOnAppear], once when it enters composition (a page opening). [reduced] (SettingsPrefs.reduceMotion
 * or [systemAnimationsOff]) turns all motion off.
 */
@Composable
fun AnimatedGlyph(
    @DrawableRes icon: Int,
    tint: Color,
    size: Dp,
    modifier: Modifier = Modifier,
    playKey: Int = 0,
    playOnAppear: Boolean = false,
    reduced: Boolean = false,
    motion: GlyphMotion? = null,
) {
    val context = LocalContext.current
    val m = motion ?: remember(icon) { glyphMotionFor(context, icon) }
    val end = m.durationMs.toFloat()
    val clock = remember(m) { Animatable(end) }
    LaunchedEffect(playKey, reduced, m) {
        if (reduced) { clock.snapTo(end); return@LaunchedEffect }
        if (playKey == 0 && !playOnAppear) return@LaunchedEffect
        clock.snapTo(0f)
        clock.animateTo(end, tween(m.durationMs, easing = LinearEasing))
    }
    Box(
        modifier.size(size).drawBehind {
            val ms = clock.value
            if (reduced || ms >= end) return@drawBehind
            val c = tint
            val center = Offset(this.size.width / 2f, this.size.height / 2f)
            if (m == GlyphMotion.Halo) {
                val p = seg(ms, 900f, LinearOutSlowInEasing)
                val r = (this.size.width / 2f + 3.dp.toPx()) * (0.7f + 1.1f * p)
                drawCircle(c.copy(alpha = 0.5f * (1f - p)), radius = r, center = center, style = Stroke(1.5.dp.toPx()))
            }
            if (m == GlyphMotion.Breathe) {
                // s1 top-right (120ms delay), s2 left (260ms delay); 700ms each.
                val sparks = listOf(
                    Offset(this.size.width + 2.5.dp.toPx(), -1.5.dp.toPx()) to 120f,
                    Offset(-2.5.dp.toPx(), 2.5.dp.toPx()) to 260f,
                )
                for ((pos, delay) in sparks) {
                    val p = seg(ms, 700f, LinearEasing, delay)
                    if (p <= 0f || p >= 1f) continue
                    val a = kf(p, fa(0f, .4f, 1f), fa(0f, .9f, 0f))
                    val s = kf(p, fa(0f, .4f, 1f), fa(.4f, 1f, .6f))
                    drawCircle(c.copy(alpha = a), radius = 1.5.dp.toPx() * s, center = pos.copy(y = pos.y - 4.dp.toPx() * p))
                }
            }
        },
    ) {
        Icon(
            painterResource(icon), contentDescription = null, tint = tint,
            modifier = Modifier.size(size).graphicsLayer { applyMotion(m, clock.value) },
        )
    }
}

// ---------------------------------------------------------------------------------------------
// The four mode glyphs (Home, Bots, Code, ACI). Geometry and motion come from the shared spec
// handoffs/desktop-ui-feedback-2026-11-29/glyphs-mode.json (web: ai ModeGlyph.tsx, iOS: I2).
// Drawn with Canvas paths. Line glyphs take the ink [tint]; the one accent is coral. Each plays
// its motion once when [playKey] changes, and stays still when [reduced] or system animations are off.
// BlockGlyphs.kt is generated from the brand master, so the bot cells live here, not there.
// ---------------------------------------------------------------------------------------------

/** The four mode glyphs and the length of the longest motion that plays when one is picked. */
enum class ModeGlyphKind(val durationMs: Int) { Home(420), Bots(520), Code(900), Aci(600) }

/** The accent shared by all four glyphs. */
val ModeGlyphCoral = Color(0xFFD97757)

/** Block bot cells (column, row) on the 5-wide A:// grid. Matches BOT_CELLS in ai ModeGlyph.tsx. */
val BotGlyphCells: List<Pair<Int, Int>> = listOf(
    1 to 0, 2 to 0, 3 to 0, 0 to 1, 4 to 1, 0 to 2, 4 to 2, 0 to 3, 1 to 3, 2 to 3, 3 to 3, 4 to 3,
)

private val RoofEasing = CubicBezierEasing(0.22f, 1f, 0.36f, 1f)
private val EaseOut = CubicBezierEasing(0f, 0f, 0.58f, 1f)
private val EaseInOut = CubicBezierEasing(0.42f, 0f, 0.58f, 1f)
private const val HomeRoofPath = "M3.5 11 12 4l8.5 7"
private const val HomeBodyPath = "M5.5 9.8V20h13V9.8"
private const val CodePromptPath = "m7 10 3 2.5L7 15"

private val homeRoof by lazy { PathParser().parsePathString(HomeRoofPath).toPath() }
private val homeBody by lazy { PathParser().parsePathString(HomeBodyPath).toPath() }
private val codePrompt by lazy { PathParser().parsePathString(CodePromptPath).toPath() }

/** Raises each time [value] changes after the first composition: feed it to [ModeGlyph]'s `playKey`. */
@Composable
fun rememberPlayOnChange(value: Any?): Int {
    var n by remember { mutableIntStateOf(0) }
    var first by remember { mutableStateOf(true) }
    LaunchedEffect(value) { if (first) first = false else n++ }
    return n
}

/**
 * A mode glyph. [bold] draws the selected weight (2.4 stroke vs 1.8). One-shot motion plays when
 * [playKey] changes to a non-zero value; [reduced] or system animations off keeps it still.
 */
@Composable
fun ModeGlyph(
    kind: ModeGlyphKind,
    tint: Color,
    size: Dp,
    modifier: Modifier = Modifier,
    bold: Boolean = false,
    playKey: Int = 0,
    reduced: Boolean = false,
) {
    val context = LocalContext.current
    val still = reduced || remember { systemAnimationsOff(context) }
    val end = kind.durationMs.toFloat()
    val clock = remember(kind) { Animatable(end) }
    LaunchedEffect(playKey, still, kind) {
        if (still || playKey == 0) { clock.snapTo(end); return@LaunchedEffect }
        clock.snapTo(0f)
        clock.animateTo(end, tween(kind.durationMs, easing = LinearEasing))
    }
    Canvas(modifier.size(size)) {
        val ms = if (still) end else clock.value
        val done = ms >= end
        val sw = if (bold) 2.4f else 1.8f
        when (kind) {
            ModeGlyphKind.Home -> scale(this.size.width / 24f, pivot = Offset.Zero) {
                val roofP = if (done) 1f else seg(ms, 380f, RoofEasing)
                val dy = if (done) 0f else kf(roofP, fa(0f, .6f, 1f), fa(-3f, 1f, 0f))
                val line = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
                translate(0f, dy) { drawPath(homeRoof, tint, style = line) }
                drawPath(homeBody, tint, style = line)
                val door = if (done) 1f else kf(seg(ms, 420f, EaseOut), fa(0f, .4f, 1f), fa(0f, 0f, 1f))
                drawRoundRect(ModeGlyphCoral, Offset(10f, 14f), Size(4f, 6f), CornerRadius(1f), alpha = door)
            }
            ModeGlyphKind.Bots -> scale(this.size.width / 50f, pivot = Offset.Zero) {
                translate(0f, 6f) {
                    for ((x, y) in BotGlyphCells) cell(x, y, tint)
                    val bp = if (done) 1f else seg(ms, 360f, EaseInOut)
                    val sy = kf(bp, fa(0f, .45f, .55f, 1f), fa(1f, .1f, .1f, 1f))
                    scale(1f, sy, pivot = Offset(25f, 21f)) {
                        cell(1, 1, ModeGlyphCoral)
                        cell(3, 1, tint)
                    }
                }
                val ap = if (done) 1f else seg(ms, 520f, EaseOut)
                val deg = kf(ap, fa(0f, .3f, .65f, 1f), fa(0f, -14f, 10f, 0f))
                rotate(deg, pivot = Offset(25f, 7f)) {
                    drawRoundRect(tint, Offset(20.75f, -0.25f), Size(8.5f, 6f), CornerRadius(1.5f))
                }
            }
            ModeGlyphKind.Code -> scale(this.size.width / 24f, pivot = Offset.Zero) {
                val line = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
                drawRoundRect(tint, Offset(3f, 4.5f), Size(18f, 15f), CornerRadius(3f), style = line)
                val off = if (done) 0f else 8f * (1f - seg(ms, 300f, EaseOut))
                val dash = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round, pathEffect = PathEffect.dashPathEffect(floatArrayOf(8f, 8f), off))
                drawPath(codePrompt, tint, style = if (done) line else dash)
                val on = done || (ms % 300f) < 150f
                if (on) drawRoundRect(ModeGlyphCoral, Offset(12f, 14f), Size(5f, 1.8f), CornerRadius(0.9f))
            }
            ModeGlyphKind.Aci -> scale(this.size.width / 24f, pivot = Offset.Zero) {
                val line = Stroke(sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
                drawCircle(tint, 8.5f, Offset(12f, 12f), style = line)
                drawLine(tint, Offset(3.5f, 12f), Offset(20.5f, 12f), strokeWidth = sw, cap = StrokeCap.Round)
                val sx = if (done) 1f else kf(seg(ms, 600f, EaseInOut), fa(0f, .5f, 1f), fa(1f, -1f, 1f))
                scale(sx, 1f, pivot = Offset(12f, 12f)) {
                    drawOval(tint, Offset(12f - 3.6f, 12f - 8.5f), Size(7.2f, 17f), style = line)
                }
                drawCircle(ModeGlyphCoral, 1.3f, Offset(17.5f, 7f))
            }
        }
    }
}

private fun DrawScope.cell(x: Int, y: Int, color: Color) =
    drawRoundRect(color, Offset(x * 10f + 0.75f, y * 10f + 0.75f), Size(8.5f, 8.5f), CornerRadius(1.5f))
