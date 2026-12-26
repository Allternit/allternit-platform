package com.allternit.feature.artifacts

import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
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
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.delay
import kotlin.math.abs
import kotlin.math.sin

/** True when the system animation scale is off: the hero shows its final frame and previews hold still. */
@Composable
private fun rememberReduceMotion(): Boolean {
    val ctx = LocalContext.current
    return remember { runCatching { Settings.Global.getFloat(ctx.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false) }
}

private enum class TemplateTab(val label: String, val category: TemplateCategory?) {
    All("All", null), Everyday("Everyday", TemplateCategory.Everyday), Learning("Learning", TemplateCategory.Learning),
    Business("Business", TemplateCategory.Business), Fun("Fun", TemplateCategory.Fun),
}

/**
 * "Make an app" page (Desktop mockup panel G; web `MakeAnApp.tsx`): the A:// icon assembles into an app window, the prompt types
 * sample ideas in a loop, Build shimmers and then calls [onBuild] with the idea (the existing App-mode path), and
 * "Start from a template" shows the templates in All · Everyday · Learning · Business · Fun tabs, 2 columns.
 * A template card fills the prompt with its starter prompt.
 */
@Composable
fun MakeAnApp(onBuild: (String) -> Unit, onClose: () -> Unit, busy: Boolean = false) {
    val c = AllternitTheme.colors
    val reduce = rememberReduceMotion()
    var typed by remember { mutableStateOf("") }
    var sample by remember { mutableStateOf(if (reduce) AppSampleIdeas.firstOrNull().orEmpty() else "") }
    var building by remember { mutableStateOf(false) }
    var tab by remember { mutableStateOf(TemplateTab.All) }
    BackHandler(onBack = onClose)

    // The prompt types each sample idea, holds, deletes, then moves to the next. Stops once the person writes their own.
    LaunchedEffect(typed.isEmpty(), reduce) {
        if (reduce || typed.isNotEmpty() || AppSampleIdeas.isEmpty()) return@LaunchedEffect
        var i = 0
        while (true) {
            val idea = AppSampleIdeas[i % AppSampleIdeas.size]
            for (n in 1..idea.length) { sample = idea.take(n); delay(28) }
            delay(1400)
            for (n in idea.length - 1 downTo 0) { sample = idea.take(n); delay(10) }
            delay(250)
            i++
        }
    }
    LaunchedEffect(building) {
        if (!building) return@LaunchedEffect
        delay(if (reduce) 0 else 900)
        onBuild((typed.ifBlank { sample }).trim())
        building = false
    }
    val idea = typed.ifBlank { sample }
    val templates = AppTemplates.filter { tab.category == null || it.category == tab.category }

    LazyColumn(
        Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("makeAnApp"),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text("Close", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.testTag("makeAnAppClose").clickable(onClickLabel = "Close", onClick = onClose).padding(vertical = 8.dp))
            }
        }
        item { MakeAppHero(reduce) }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.fillMaxWidth()) {
                Text("Make an app", color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
                Text("Describe it, Gizzi builds it", color = c.textSecondary, fontSize = 14.sp)
                val shape = RoundedCornerShape(14.dp)
                BasicTextField(
                    value = typed, onValueChange = { typed = it },
                    textStyle = androidx.compose.ui.text.TextStyle(color = c.textPrimary, fontSize = 15.sp),
                    cursorBrush = SolidColor(c.textPrimary), minLines = 2, maxLines = 4,
                    modifier = Modifier.fillMaxWidth().clip(shape).border(BorderStroke(1.dp, c.borderSubtle), shape).padding(14.dp).testTag("makeAnAppPrompt"),
                    decorationBox = { inner ->
                        Box {
                            if (typed.isEmpty()) Text(sample.ifEmpty { " " } + if (!reduce) "|" else "", color = c.textTertiary, fontSize = 15.sp)
                            inner()
                        }
                    },
                )
                BuildButton(building = building || busy, enabled = idea.isNotBlank() && !busy && !building, reduce = reduce) { building = true }
            }
        }
        item {
            Text("Start from a template", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 8.dp).semantics { heading() })
        }
        item {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TemplateTab.entries.forEach { t ->
                    val on = t == tab
                    Text(
                        t.label, color = if (on) c.bgPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1,
                        modifier = Modifier.clip(RoundedCornerShape(50)).background(if (on) c.textPrimary else c.fillNeutral)
                            .testTag("makeAnAppTab${t.label}").clickable(onClickLabel = t.label) { tab = t }.padding(horizontal = 12.dp, vertical = 7.dp),
                    )
                }
            }
        }
        items(templates.chunked(2), key = { row -> row.first().name }) { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                row.forEach { t -> TemplateCard(t, reduce, Modifier.weight(1f)) { typed = t.prompt } }
                if (row.size == 1) Box(Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun BuildButton(building: Boolean, enabled: Boolean, reduce: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    val x = if (building && !reduce) rememberInfiniteTransition(label = "buildShimmer").animateFloat(-1f, 2f, infiniteRepeatable(tween(900, easing = LinearEasing)), label = "x").value else -1f
    Box(
        Modifier.fillMaxWidth().height(46.dp).clip(shape).background(c.textPrimary.copy(alpha = if (enabled || building) 1f else 0.35f))
            .testTag("makeAnAppBuild").clickable(enabled = enabled, onClickLabel = "Build the app", onClick = onClick)
            .drawWithContent {
                drawContent()
                if (building) {
                    val w = size.width
                    drawRect(Brush.horizontalGradient(listOf(Color.Transparent, Color.White.copy(alpha = 0.45f), Color.Transparent), startX = x * w, endX = x * w + w * 0.5f))
                }
            },
        contentAlignment = Alignment.Center,
    ) { Text(if (building) "Building…" else "Build", color = c.bgPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
}

/** The A:// icon assembling into an app window: one spring, about 1.2 s; with animations off the final frame. */
@Composable
private fun MakeAppHero(reduce: Boolean) {
    val c = AllternitTheme.colors
    val p = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(reduce) { if (!reduce) p.animateTo(1f, spring(dampingRatio = 0.55f, stiffness = 60f)) }
    val line = c.textTertiary
    val ink = c.textPrimary
    val fill = c.fillNeutral
    Box(Modifier.fillMaxWidth().height(150.dp).semantics { contentDescription = "The Allternit icon builds into an app window" }, contentAlignment = Alignment.Center) {
        Canvas(Modifier.size(width = 220.dp, height = 140.dp).testTag("makeAnAppHero")) {
            val v = p.value
            val s = 0.55f + 0.45f * v
            val w = size.width * s; val h = size.height * s
            val tl = Offset((size.width - w) / 2, (size.height - h) / 2)
            val a = v.coerceIn(0f, 1f)
            drawRoundRect(fill, tl, Size(w, h), CornerRadius(16.dp.toPx()))
            drawRoundRect(ink.copy(alpha = 0.18f * a), tl, Size(w, h), CornerRadius(16.dp.toPx()), style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()))
            // Title-bar dots slide in.
            for (k in 0..2) drawCircle(ink.copy(alpha = 0.35f * a), 4.dp.toPx(), Offset(tl.x + (16 + k * 13).dp.toPx(), tl.y + 16.dp.toPx() * (0.4f + 0.6f * a)))
            // Content rows grow to their width.
            val cw = w - 32.dp.toPx()
            for (k in 0..2) {
                val g = ((v - 0.25f - k * 0.1f) / 0.5f).coerceIn(0f, 1f)
                drawRoundRect(line.copy(alpha = 0.5f), Offset(tl.x + 16.dp.toPx(), tl.y + h * (0.36f + k * 0.17f)), Size(cw * g * (1f - k * 0.18f), 8.dp.toPx()), CornerRadius(4.dp.toPx()))
            }
            // The A:// mark: two slashes and a colon pair drawn in strokes, fading in last.
            val m = ((v - 0.55f) / 0.45f).coerceIn(0f, 1f)
            val cx = tl.x + w - 38.dp.toPx(); val cy = tl.y + h - 30.dp.toPx()
            drawLine(ink.copy(alpha = m), Offset(cx, cy + 10.dp.toPx()), Offset(cx + 8.dp.toPx(), cy - 10.dp.toPx()), 3.dp.toPx())
            drawLine(ink.copy(alpha = m), Offset(cx + 12.dp.toPx(), cy + 10.dp.toPx()), Offset(cx + 20.dp.toPx(), cy - 10.dp.toPx()), 3.dp.toPx())
        }
    }
}

@Composable
private fun TemplateCard(t: AppTemplate, reduce: Boolean, modifier: Modifier, onUse: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier.clip(shape).border(BorderStroke(1.dp, c.borderSubtle), shape).testTag("makeAnAppTemplate${t.name.filter { it.isLetterOrDigit() }}")
            .clickable(onClickLabel = "Use ${t.name}", onClick = onUse).padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        TemplatePreview(t.preview, reduce, Modifier.fillMaxWidth().height(64.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral))
        Text(t.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(t.prompt, color = c.textSecondary, fontSize = 12.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
        if (t.usesGizzi) Text(
            "Uses Gizzi", color = c.textPrimary, fontSize = 11.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

/** A small native Canvas drawing per template, looping on one 0..1 clock. Holds a mid frame when animations are off. */
@Composable
private fun TemplatePreview(kind: TemplatePreviewKind, reduce: Boolean, modifier: Modifier) {
    val c = AllternitTheme.colors
    val t = if (reduce) 0.6f else rememberInfiniteTransition(label = "tpl").animateFloat(0f, 1f, infiniteRepeatable(tween(3200, easing = LinearEasing), RepeatMode.Restart), label = "t").value
    val ink = c.textPrimary; val soft = c.textTertiary; val card = c.bgPrimary
    Canvas(modifier) { drawTemplate(kind, t, ink, soft, card) }
}

private fun DrawScope.drawTemplate(kind: TemplatePreviewKind, t: Float, ink: Color, soft: Color, card: Color) {
    val w = size.width; val h = size.height
    val r = CornerRadius(3.dp.toPx())
    val pulse = 0.5f + 0.5f * sin(t * 2f * Math.PI.toFloat())
    fun bar(x: Float, y: Float, bw: Float, bh: Float, col: Color) = drawRoundRect(col, Offset(x, y), Size(bw.coerceAtLeast(0f), bh), r)
    when (kind) {
        TemplatePreviewKind.Flip -> { // a card flipping on its vertical axis
            val sx = abs(sin(t * Math.PI.toFloat())).coerceIn(0.05f, 1f)
            val cw = w * 0.5f * sx
            drawRoundRect(card, Offset((w - cw) / 2, h * 0.14f), Size(cw, h * 0.72f), CornerRadius(6.dp.toPx()))
            if (sx > 0.5f) bar((w - cw) / 2 + cw * 0.2f, h * 0.45f, cw * 0.6f, 5.dp.toPx(), if (t < 0.5f) ink else soft)
        }
        TemplatePreviewKind.Bars -> for (i in 0..4) {
            val v = 0.25f + 0.65f * (0.5f + 0.5f * sin((t + i * 0.18f) * 2f * Math.PI.toFloat()))
            bar(w * (0.12f + i * 0.17f), h * (0.9f - 0.75f * v), w * 0.11f, h * 0.75f * v, if (i == 2) ink else soft)
        }
        TemplatePreviewKind.Heat -> for (i in 0..9) for (j in 0..2) {
            val on = ((i * 7 + j * 3) % 5) < 3 && (i + j * 10) / 30f <= t + 0.2f
            drawRoundRect(if (on) ink else soft.copy(alpha = 0.35f), Offset(w * (0.08f + i * 0.085f), h * (0.2f + j * 0.24f)), Size(w * 0.07f, h * 0.18f), CornerRadius(2.dp.toPx()))
        }
        TemplatePreviewKind.Meal -> for (i in 0..3) {
            val done = t > 0.2f + i * 0.2f
            drawRoundRect(if (done) ink else soft, Offset(w * 0.12f, h * (0.16f + i * 0.2f)), Size(h * 0.13f, h * 0.13f), CornerRadius(2.dp.toPx()), style = if (done) androidx.compose.ui.graphics.drawscope.Fill else androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()))
            bar(w * 0.28f, h * (0.185f + i * 0.2f), w * (0.6f - i * 0.08f), h * 0.08f, soft)
        }
        TemplatePreviewKind.Quiz -> {
            bar(w * 0.12f, h * 0.14f, w * 0.7f, h * 0.1f, ink)
            val pick = (t * 4).toInt().coerceAtMost(3)
            for (i in 0..3) { drawCircle(if (i == pick) ink else soft, h * 0.06f, Offset(w * 0.15f, h * (0.4f + i * 0.16f))); bar(w * 0.25f, h * (0.375f + i * 0.16f), w * (0.5f - i * 0.05f), h * 0.07f, soft) }
        }
        TemplatePreviewKind.Phrases -> {
            bar(w * 0.1f, h * 0.2f, w * 0.38f, h * 0.2f, ink); bar(w * 0.52f, h * 0.55f, w * 0.38f, h * 0.2f, soft)
            drawCircle(ink, 2.5.dp.toPx(), Offset(w * (0.2f + 0.6f * t), h * 0.48f))
        }
        TemplatePreviewKind.Tutor -> {
            bar(w * 0.1f, h * 0.16f, w * 0.8f * (t.coerceIn(0.1f, 1f)), h * 0.1f, ink)
            for (i in 0..2) { val d = t > 0.35f + i * 0.2f; drawCircle(if (d) ink else soft, h * 0.07f, Offset(w * (0.2f + i * 0.25f), h * 0.6f)) }
        }
        TemplatePreviewKind.Chart -> {
            val n = 7
            val path = androidx.compose.ui.graphics.Path()
            for (i in 0 until n) {
                val f = i / (n - 1f); val vy = 0.55f + 0.3f * sin((f * 3f + t) * Math.PI.toFloat()) * (0.4f + 0.6f * f)
                val x = w * (0.08f + 0.84f * f); val y = h * (1f - vy) * 0.9f + h * 0.05f
                if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
            }
            drawPath(path, ink, style = androidx.compose.ui.graphics.drawscope.Stroke(2.dp.toPx()))
        }
        TemplatePreviewKind.Faq -> {
            bar(w * 0.1f, h * 0.15f, w * 0.45f, h * 0.2f, soft)
            val g = ((t - 0.2f) / 0.6f).coerceIn(0f, 1f)
            bar(w * 0.9f - w * 0.55f * g, h * 0.5f, w * 0.55f * g, h * 0.2f, ink)
        }
        TemplatePreviewKind.Quote -> {
            for (i in 0..2) { bar(w * 0.1f, h * (0.16f + i * 0.17f), w * 0.5f, h * 0.08f, soft); bar(w * 0.72f, h * (0.16f + i * 0.17f), w * 0.18f, h * 0.08f, soft) }
            bar(w * 0.62f, h * 0.76f, w * 0.28f * (0.6f + 0.4f * pulse), h * 0.1f, ink)
        }
        TemplatePreviewKind.Story -> {
            drawCircle(ink, 3.dp.toPx(), Offset(w * 0.2f, h * 0.5f))
            for (i in 0..2) { val y = h * (0.22f + i * 0.28f); drawLine(soft, Offset(w * 0.2f, h * 0.5f), Offset(w * 0.8f, y), 1.5.dp.toPx()); drawCircle(if ((t * 3).toInt() == i) ink else soft, 3.dp.toPx(), Offset(w * 0.8f, y)) }
        }
        TemplatePreviewKind.Booking -> {
            val day = 8 + (t * 4).toInt().coerceAtMost(3)
            for (i in 0..13) bar(w * (0.1f + (i % 7) * 0.116f), h * (0.16f + (i / 7) * 0.22f), w * 0.095f, h * 0.17f, if (i == day) ink else soft)
            for (i in 0..2) bar(w * (0.1f + i * 0.28f), h * 0.7f, w * 0.24f, h * 0.14f, if (i == day % 3) ink else soft)
        }
        TemplatePreviewKind.Menu -> {
            for (i in 0..2) {
                val x = w * (0.1f + i * 0.28f)
                drawRoundRect(card, Offset(x, h * 0.12f), Size(w * 0.24f, h * 0.46f), CornerRadius(4.dp.toPx()))
                drawCircle(if ((t * 3).toInt() == i) ink else soft, h * 0.09f, Offset(x + w * 0.12f, h * 0.27f))
                bar(x + w * 0.05f, h * 0.45f, w * 0.14f, h * 0.06f, soft)
            }
            bar(w * 0.1f, h * 0.72f, w * 0.8f, h * 0.16f, ink)
        }
        TemplatePreviewKind.Board -> {
            val at = (t * 3).toInt().coerceAtMost(2) // the card that moves from To do to Done
            for (i in 0..2) {
                val x = w * (0.1f + i * 0.28f)
                bar(x, h * 0.14f, w * 0.14f, h * 0.07f, ink)
                bar(x, h * 0.3f, w * 0.24f, h * 0.2f, card)
                if (i == at) bar(x, h * 0.56f, w * 0.24f, h * 0.2f, ink)
            }
        }
        TemplatePreviewKind.Map -> {
            for (i in 0..2) bar(w * 0.08f, h * (0.24f + i * 0.2f), w * (0.24f - i * 0.03f), h * 0.08f, soft)
            val road = 1.5.dp.toPx()
            drawLine(soft, Offset(w * 0.42f, h * 0.7f), Offset(w * 0.94f, h * 0.3f), road)
            drawLine(soft, Offset(w * 0.58f, h * 0.1f), Offset(w * 0.64f, h * 0.9f), road)
            listOf(0.5f to 0.35f, 0.74f to 0.68f, 0.86f to 0.2f).forEachIndexed { i, (x, y) ->
                val on = (t * 3).toInt() == i
                drawCircle(if (on) ink else soft, (if (on) 4.5f else 3.5f).dp.toPx(), Offset(w * x, h * y))
            }
        }
        TemplatePreviewKind.Art -> for (i in 0..13) {
            val a = (i / 14f + t) * 2f * Math.PI.toFloat()
            drawCircle(if (i % 3 == 0) ink else soft, (2f + 2f * pulse).dp.toPx(), Offset(w * (0.5f + 0.32f * kotlin.math.cos(a)), h * (0.5f + 0.34f * sin(a * 2f))))
        }
    }
}
