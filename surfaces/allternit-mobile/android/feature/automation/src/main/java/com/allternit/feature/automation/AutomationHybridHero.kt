package com.allternit.feature.automation

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.rememberReducedMotion
import kotlinx.coroutines.delay
import com.allternit.core.design.R as DesignR

/** One wizard routine the hero follows (mockup B.jsx ROUTINES, word for word). */
private class HeroRoutine(val example: String, val trigger: String, val days: List<Int>, val hours: List<Int>, val steps: List<String>, val result: String)

private val HeroRoutines = listOf(
    HeroRoutine("Daily code review", "Every day at 9am", listOf(0, 1, 2, 3, 4, 5, 6), listOf(9), listOf("Review the recent code changes and provide constructive feedback:", "Review Period: Last 24 hours"), "Output Format: Brief summary"),
    HeroRoutine("Weekly team update", "Weekly on Monday", listOf(0), listOf(9), listOf("Summarize the recent project activity for stakeholders:", "Time Period: This week", "Audience: Development team"), "Output Format: Slack message"),
    HeroRoutine("Error log monitoring", "Every hour", listOf(0, 1, 2, 3, 4, 5, 6), listOf(8, 9, 10, 11), listOf("Monitor the specified metrics and report any issues:", "Alert Condition: Any errors found"), "Notification Method: Log only (no alert)"),
)

/** The 10 TASK_TEMPLATES (CronJobWizard.tsx), name, description, category and examples word for word. */
internal class HeroTemplate(val name: String, val description: String, val icon: Int, val category: String, val examples: List<String>)

internal val HeroTemplates = listOf(
    HeroTemplate("Review Recent Code", "Review recent commits and provide feedback", DesignR.drawable.ph_code, "development", listOf("Daily code review", "Weekly team review", "Pre-release review")),
    HeroTemplate("Update Documentation", "Generate or update docs from code changes", DesignR.drawable.ph_file_text, "development", listOf("Auto-update API docs", "Keep README in sync", "Generate changelogs")),
    HeroTemplate("Check Dependencies", "Check for outdated or vulnerable dependencies", DesignR.drawable.ph_gear, "maintenance", listOf("Weekly security audit", "Dependency health check", "Pre-release verification")),
    HeroTemplate("Summarize Activity", "Summarize recent project activity for stakeholders", DesignR.drawable.ph_file_text, "communication", listOf("Daily standup summary", "Weekly team update", "Sprint retrospective prep")),
    HeroTemplate("Monitor & Alert", "Monitor metrics/logs and alert on conditions", DesignR.drawable.ph_terminal, "operations", listOf("Error log monitoring", "Performance tracking", "Failed test detection")),
    HeroTemplate("Organize Files", "Auto-organize files based on rules", DesignR.drawable.ph_file_text, "maintenance", listOf("Organize downloads folder", "Archive old project files", "Clean up temp directories")),
    HeroTemplate("Content Curation", "Find and summarize relevant content", DesignR.drawable.ph_globe, "research", listOf("Weekly tech news digest", "Research on new tools", "Stay updated on frameworks")),
    HeroTemplate("Prepare PR Summary", "Generate PR description from branch changes", DesignR.drawable.ph_code, "development", listOf("Auto-generate PR descriptions", "Standardize PR format", "Ensure nothing is missed")),
    HeroTemplate("Smart Project Backup", "Intelligent backup of important project files", DesignR.drawable.ph_floppy_disk, "maintenance", listOf("Daily incremental backup", "Pre-deployment snapshot", "Archive milestones")),
    HeroTemplate("Custom Task", "Create your own recurring AI task", DesignR.drawable.ph_sparkle, "custom", listOf("Any custom workflow you need", "Unique business process", "Creative recurring tasks")),
)
private val HeroCats = listOf("all", "development", "maintenance", "communication", "operations", "research", "custom")
private val Ease = CubicBezierEasing(0.22f, 1f, 0.36f, 1f)
private val Weekdays = listOf("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun")
private val WeekHours = listOf(8, 9, 10, 11)

/** useTypeLoop from the mockup: types an idea (38 ms), holds 1.8 s, deletes (14 ms), next. Reduced motion: the first idea, still. */
@Composable
private fun rememberTypeLoop(list: List<String>, reduced: Boolean, paused: Boolean): String {
    var typed by remember { mutableStateOf(if (reduced) list[0] else "") }
    LaunchedEffect(reduced, paused) {
        if (reduced) { typed = list[0]; return@LaunchedEffect }
        if (paused) return@LaunchedEffect
        var idea = 0; var n = 0; var dir = 1
        delay(700)
        while (true) {
            val s = list[idea]; n += dir; typed = s.take(n)
            var wait = if (dir == 1) 38L else 14L
            if (dir == 1 && n >= s.length) { dir = -1; wait = 1800 } else if (dir == -1 && n <= 0) { dir = 1; idea = (idea + 1) % list.size; wait = 350 }
            delay(wait)
        }
    }
    return typed
}

/**
 * Automation view hero (mockup B-H, "Automate a task"): B1's ticking clock and Create row, B3's week grid lighting
 * each run on the real schedule, B2's pulse running Trigger, Steps, Result (the newest run cell flashes as it reaches
 * Result), then the 10 task templates. [onCreate] gets the typed text; [onTemplate] the picked template.
 */
@Composable
internal fun AutomationHybridHero(onCreate: (String) -> Unit, onTemplate: (HeroTemplate) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    val dark = PolishGlass.isDark()
    val card = if (dark) Color(0xFF3A3A3C) else Color.White
    var own by remember { mutableStateOf<String?>(null) }
    val typed = rememberTypeLoop(HeroRoutines.map { it.example }, reduced, own != null)
    val text = own ?: typed
    var idx by remember { mutableIntStateOf(0) }
    LaunchedEffect(text) {
        val i = HeroRoutines.indexOfFirst { text.length > 2 && it.example.startsWith(text, ignoreCase = true) }
        if (i >= 0) idx = i
    }
    val r = HeroRoutines[idx]

    Column(modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(14.dp).testTag("automationHero"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { HeroClock(reduced) }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                Text("Automate a task", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                Text("Say what to do and when. Gizzi runs it on schedule.", color = c.textSecondary, fontSize = 12.5.sp)
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp)).border(1.dp, c.borderStrong, RoundedCornerShape(8.dp)).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                    BasicTextField(
                        value = text, onValueChange = { own = it }, singleLine = true,
                        textStyle = TextStyle(color = c.textPrimary, fontSize = 13.sp), cursorBrush = SolidColor(c.textPrimary),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go), keyboardActions = KeyboardActions(onGo = { if (text.isNotBlank()) onCreate(text) }),
                        modifier = Modifier.fillMaxWidth().testTag("automationHeroInput").semantics { contentDescription = "Describe the task" },
                    )
                }
                Box(
                    Modifier.height(36.dp).clip(RoundedCornerShape(8.dp)).background(c.textPrimary).testTag("automationHeroCreate")
                        .clickable(role = Role.Button) { if (text.isNotBlank()) onCreate(text) }.padding(horizontal = 16.dp),
                    contentAlignment = Alignment.Center,
                ) { Text("Create", color = c.bgPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
            }
        }
        // key(idx) in the mockup: the card re-assembles when the routine changes.
        androidx.compose.runtime.key(idx) {
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral).padding(8.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                HeroWeek(r, card, reduced)
                HeroPulse(r, card, reduced)
            }
        }
        HeroTemplates(card, onTemplate)
    }
}

/** B1's ClockMark: the A:// mark's cells spring into a clock ring, the hand steps once a second, a coral loop arc turns. */
@Composable
private fun HeroClock(reduced: Boolean) {
    val c = AllternitTheme.colors
    val coral = PolishGlass.Coral
    val ink = c.textPrimary
    val ring = remember { listOf(6 to 0, 7 to 0, 8 to 0, 4 to 1, 5 to 1, 9 to 1, 10 to 1, 4 to 2, 10 to 2, 3 to 3, 11 to 3, 3 to 4, 11 to 4, 3 to 5, 11 to 5, 4 to 6, 10 to 6, 4 to 7, 5 to 7, 9 to 7, 10 to 7, 6 to 8, 7 to 8, 8 to 8) }
    val infinite = rememberInfiniteTransition(label = "clock")
    val handStep by infinite.animateFloat(0f, 12f, infiniteRepeatable(tween(12000, easing = LinearEasing)), label = "hand")
    val arc by infinite.animateFloat(0f, 360f, infiniteRepeatable(tween(4000, easing = LinearEasing)), label = "arc")
    val grow = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(reduced) { if (!reduced) grow.animateTo(1f, spring(0.7f, 120f)) }
    Canvas(Modifier.size(96.dp).semantics { contentDescription = "Ticking clock" }) {
        val cell = size.width / 15f
        val yOff = (size.height - cell * 9f) / 2f
        val cx = size.width / 2f; val cy = yOff + cell * 4.5f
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

@Composable
private fun HeroWeek(r: HeroRoutine, card: Color, reduced: Boolean) {
    val c = AllternitTheme.colors
    val coral = PolishGlass.Coral
    val runs = remember(r) { buildList { WeekHours.forEach { h -> Weekdays.indices.forEach { d -> if (d in r.days && h in r.hours) add(h to d) } } } }
    var beat by remember { mutableIntStateOf(0) }
    LaunchedEffect(reduced) { if (reduced) return@LaunchedEffect; while (true) { delay(2400); beat++ } }
    val hot = if (runs.isEmpty()) null else runs[beat % runs.size]
    val flash by rememberInfiniteTransition(label = "flash").animateFloat(0f, 1f, infiniteRepeatable(tween(2400, easing = LinearEasing)), label = "flashA")
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(card).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(DesignR.drawable.ph_clock), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
            Text("RUNS THIS WEEK", color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(start = 6.dp).weight(1f))
            Text("${runs.size} ${if (runs.size == 1) "run" else "runs"}", color = c.textPrimary, fontSize = 11.sp)
        }
        Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Box(Modifier.width(34.dp))
                Weekdays.forEach { Text(it, color = c.textTertiary, fontSize = 10.5.sp, modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.Center, maxLines = 1) }
            }
            WeekHours.forEach { h ->
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("$h:00", color = c.textTertiary, fontSize = 10.5.sp, modifier = Modifier.width(34.dp))
                    Weekdays.indices.forEach { d ->
                        val k = runs.indexOf(h to d)
                        Box(Modifier.weight(1f).height(28.dp).clip(RoundedCornerShape(6.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                            if (k >= 0) {
                                val pop = remember(r) { Animatable(if (reduced) 1f else 0f) }
                                LaunchedEffect(r) { if (!reduced) { delay(900L + k * 90L); pop.animateTo(1f, spring(0.6f, 400f)) } }
                                Box(Modifier.size(16.dp).scale(pop.value).alpha(pop.value.coerceIn(0f, 1f)).clip(CircleShape).background(c.textPrimary), contentAlignment = Alignment.Center) {
                                    Icon(painterResource(DesignR.drawable.ph_check_bold), null, tint = c.bgPrimary, modifier = Modifier.size(10.dp))
                                }
                            }
                            if (!reduced && hot == h to d) {
                                // pk-flash: hidden to 70%, in at 85%, out at 100%.
                                val a = when { flash < 0.7f -> 0f; flash < 0.85f -> (flash - 0.7f) / 0.15f; else -> (1f - flash) / 0.15f }
                                Box(Modifier.matchParentSize().alpha(a).border(2.dp, coral, RoundedCornerShape(6.dp)))
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun HeroPulse(r: HeroRoutine, card: Color, reduced: Boolean) {
    val c = AllternitTheme.colors
    val coral = PolishGlass.Coral
    val nodes = listOf(Triple("Trigger", DesignR.drawable.ph_clock, listOf(r.trigger)), Triple("Steps", DesignR.drawable.ph_list_checks, r.steps), Triple("Result", DesignR.drawable.ph_check_circle, listOf(r.result)))
    val t by rememberInfiniteTransition(label = "pulse").animateFloat(0f, 1f, infiniteRepeatable(tween(2400, easing = FastOutSlowInEasing)), label = "pulseT")
    val density = LocalDensity.current
    var h by remember { mutableIntStateOf(0) }
    Box(Modifier.fillMaxWidth().onSizeChanged { h = it.height }) {
        Box(Modifier.padding(start = 17.dp, top = 18.dp, bottom = 18.dp).width(2.dp).height(with(density) { (h - 2 * 18.dp.toPx()).coerceAtLeast(0f).toDp() }).background(c.borderStrong)) {
            if (!reduced) {
                val trackPx = with(density) { (h - 2 * 18.dp.toPx()).coerceAtLeast(0f) }
                val alpha = when { t < 0.1f -> t / 0.1f; t > 0.9f -> (1f - t) / 0.1f; else -> 1f }
                Box(Modifier.offset(x = (-4).dp, y = with(density) { (trackPx * t).toDp() }).size(10.dp).alpha(alpha).clip(CircleShape).background(coral))
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            nodes.forEachIndexed { i, (label, icon, lines) ->
                val enter = remember(r) { Animatable(if (reduced) 1f else 0f) }
                LaunchedEffect(r) { if (!reduced) { delay(300L + i * 150L); enter.animateTo(1f, tween(400, easing = Ease)) } }
                Row(Modifier.alpha(enter.value).offset(x = ((1f - enter.value) * 14f).dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
                    Box(Modifier.size(36.dp).clip(CircleShape).background(card).border(1.dp, c.borderStrong, CircleShape), contentAlignment = Alignment.Center) {
                        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(15.dp))
                    }
                    Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(card).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 8.dp)) {
                        Text(label.uppercase(), color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                        lines.forEachIndexed { j, s -> Text(s, color = if (j == 0) c.textPrimary else c.textSecondary, fontSize = 12.5.sp) }
                    }
                }
            }
        }
    }
}

@Composable
private fun HeroTemplates(card: Color, onPick: (HeroTemplate) -> Unit) {
    val c = AllternitTheme.colors
    var cat by remember { mutableStateOf("all") }
    var more by remember { mutableStateOf(false) }
    val all = HeroTemplates.filter { cat == "all" || it.category == cat }
    val shown = if (more) all else all.take(4)
    Column(Modifier.padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Start from a template", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            HeroCats.forEach { k ->
                val on = cat == k
                Box(
                    Modifier.clip(CircleShape).background(if (on) c.fillNeutral else Color.Transparent).testTag("automationHeroCat_$k")
                        .clickable(role = Role.Tab) { cat = k; more = false }.padding(horizontal = 10.dp, vertical = 5.dp),
                ) { Text(k.replaceFirstChar { it.uppercase() }, color = if (on) c.textPrimary else c.textSecondary, fontSize = 12.sp, fontWeight = if (on) FontWeight.Medium else FontWeight.Normal) }
            }
        }
        shown.forEach { t ->
            val shape = RoundedCornerShape(12.dp)
            Row(
                Modifier.fillMaxWidth().clip(shape).border(1.dp, c.borderStrong, shape).testTag("automationHeroTemplate_" + t.name)
                    .clickable(role = Role.Button, onClickLabel = "Use template " + t.name) { onPick(t) }.padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                    Icon(painterResource(t.icon), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
                }
                Column(Modifier.weight(1f)) {
                    Text(t.name, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Text(t.description, color = c.textSecondary, fontSize = 12.sp)
                    Text(t.examples.joinToString(" · "), color = c.textTertiary, fontSize = 11.sp, modifier = Modifier.padding(top = 4.dp))
                }
            }
        }
        if (!more && all.size > 4) {
            Box(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).testTag("automationHeroAllTemplates")
                    .clickable(role = Role.Button) { more = true }.padding(vertical = 10.dp),
                contentAlignment = Alignment.Center,
            ) { Text("All ${all.size} templates", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
        }
    }
}
