package com.allternit.feature.automation

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.rememberReducedMotion

/**
 * The hero in its phone form (approved phone design): the pixel clock, "Automate a task" and one line to say it in.
 * [busy] shows while the words are being turned into steps.
 */
@Composable
internal fun AutomationHybridHero(busy: Boolean, onCreate: (String) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    var text by rememberSaveable { mutableStateOf("") }
    val shape = RoundedCornerShape(16.dp)
    val go = { if (!busy && text.isNotBlank()) onCreate(text.trim()) }
    Column(
        modifier.fillMaxWidth().clip(shape).border(1.dp, c.borderSubtle, shape).padding(12.dp).testTag("automationHero"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            HeroClock(reduced, 64.dp)
            Column(Modifier.weight(1f)) {
                Text("Automate a task", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(if (busy) "Setting it up…" else "Say what should happen.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            }
        }
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(c.fillNeutral).padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                if (text.isEmpty()) Text("Say what should happen", color = c.textTertiary, fontSize = 15.sp)
                BasicTextField(
                    value = text, onValueChange = { text = it }, enabled = !busy, maxLines = 4,
                    textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), cursorBrush = SolidColor(c.textPrimary),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go), keyboardActions = KeyboardActions(onGo = { go() }),
                    modifier = Modifier.fillMaxWidth().testTag("automationHeroInput").semantics { contentDescription = "What should happen?" },
                )
            }
            Box(
                Modifier.size(44.dp).clip(CircleShape).background(c.textPrimary.copy(alpha = if (busy || text.isBlank()) 0.4f else 1f)).testTag("automationHeroCreate")
                    .clickable(enabled = !busy && text.isNotBlank(), role = Role.Button, onClick = go).semantics { contentDescription = "Create" },
                contentAlignment = Alignment.Center,
            ) {
                if (busy) CircularProgressIndicator(Modifier.size(18.dp), color = c.bgPrimary, strokeWidth = 2.dp)
                else Icon(painterResource(DesignR.drawable.ph_arrow_up), null, tint = c.bgPrimary, modifier = Modifier.size(18.dp))
            }
        }
    }
}

/** B1's ClockMark: the A:// mark's cells spring into a clock ring, the hand steps once a second, a coral loop arc turns. */
@Composable
private fun HeroClock(reduced: Boolean, size: androidx.compose.ui.unit.Dp) {
    val c = AllternitTheme.colors
    val coral = PolishGlass.Coral
    val ink = c.textPrimary
    val ring = remember { listOf(6 to 0, 7 to 0, 8 to 0, 4 to 1, 5 to 1, 9 to 1, 10 to 1, 4 to 2, 10 to 2, 3 to 3, 11 to 3, 3 to 4, 11 to 4, 3 to 5, 11 to 5, 4 to 6, 10 to 6, 4 to 7, 5 to 7, 9 to 7, 10 to 7, 6 to 8, 7 to 8, 8 to 8) }
    val infinite = rememberInfiniteTransition(label = "clock")
    val handStep by infinite.animateFloat(0f, 12f, infiniteRepeatable(tween(12000, easing = LinearEasing)), label = "hand")
    val arc by infinite.animateFloat(0f, 360f, infiniteRepeatable(tween(4000, easing = LinearEasing)), label = "arc")
    val grow = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(reduced) { if (!reduced) grow.animateTo(1f, spring(0.7f, 120f)) }
    Canvas(Modifier.size(size)) {
        val cell = this.size.width / 15f
        val yOff = (this.size.height - cell * 9f) / 2f
        val cx = this.size.width / 2f; val cy = yOff + cell * 4.5f
        val g = grow.value
        ring.forEach { (x, y) ->
            val px = x * cell + cell * 0.12f; val py = yOff + y * cell + cell * 0.12f
            val s = cell * 0.76f * g
            drawRect(ink, Offset(px + (cell * 0.76f - s) / 2f, py + (cell * 0.76f - s) / 2f), Size(s, s))
        }
        drawRect(coral, Offset(7 * cell + cell * 0.12f, yOff + 4 * cell + cell * 0.12f), Size(cell * 0.76f * g, cell * 0.76f * g))
        if (g > 0.95f || reduced) {
            val step = if (reduced) 2f else kotlin.math.floor(handStep)
            rotate(step * 30f, Offset(cx, cy)) { drawLine(ink, Offset(cx, cy), Offset(cx, cy - cell * 2.6f), strokeWidth = cell * 0.3f, cap = StrokeCap.Round) }
            rotate(if (reduced) 0f else arc, Offset(cx, cy)) {
                val r = cell * 5.2f
                drawArc(coral, -90f, 70f, false, Offset(cx - r, cy - r), Size(r * 2, r * 2), style = Stroke(cell * 0.26f, cap = StrokeCap.Round))
            }
        }
    }
}
