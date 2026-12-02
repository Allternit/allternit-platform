package com.allternit.feature.projects

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.rememberReducedMotion
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import com.allternit.core.design.R as DesignR

private val Ease = CubicBezierEasing(0.16f, 1f, 0.3f, 1f)
private val Ideas = listOf("Launch the new pricing page by Friday", "Research local models for the phone app", "Client work: rebuild the booking site", "Build a weekly report bot")
private class Part(val name: String, val icon: Int, val empty: String)
private val Parts = listOf(
    Part("Files", DesignR.drawable.ph_file, "No files yet"), Part("Chats", DesignR.drawable.ph_chats_circle, "No chats yet"),
    Part("Tasks", DesignR.drawable.ph_list_checks, "No tasks yet"), Part("Artifacts", DesignR.drawable.ph_stack, "No artifacts yet"),
)
/** Where each part chip flies in from (mockup A-H `from`). */
private val From = listOf(-160f to -40f, 160f to -40f, -160f to 50f, 160f to 50f)
/** The template's default mode (MODE_DEFAULT_TEMPLATES, reversed; Launch has none and stays Chat). */
internal fun modeForTemplate(id: String?): ProjectMode = when (id) {
    "build" -> ProjectMode.Code; "client" -> ProjectMode.Design; "launchpad" -> ProjectMode.Bot; else -> ProjectMode.Chat
}
private fun defaultOf(id: String): String? = when (id) { "research" -> "Chat"; "build" -> "Code"; "client" -> "Design"; "launchpad" -> "Bots"; else -> null }

/** Folder outline on the pixel grid (cols 2-12, rows 0-7). */
private val Folder: List<Pair<Int, Int>> = buildList {
    (2..5).forEach { add(it to 0) }
    (2..12).forEach { add(it to 1) }
    (2..6).forEach { y -> add(2 to y); add(12 to y) }
    (4..10).forEach { add(it to 3) }
    (2..12).forEach { add(it to 7) }
}.distinct()

/**
 * Projects view hero (mockup A-H, "Start a project"). Beat 1: the A:// cells spring into a folder and the four parts fly
 * in. At 2.4 s it settles into the live preview: the prompt types project ideas, the folder tab takes the typed name and
 * the parts are rows. [start] creates through the screen's existing create path. Reduced motion: the settled frame.
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun ProjectsHybridHero(start: suspend (name: String, template: PadTemplate?) -> Result<Unit>, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    val scope = rememberCoroutineScope()
    var live by remember { mutableStateOf(reduced) }
    LaunchedEffect(reduced) { if (!reduced) { delay(2400); live = true } else live = true }
    var own by remember { mutableStateOf<String?>(null) }
    var typed by remember { mutableStateOf(if (reduced) Ideas[0] else "") }
    val paused = !live || own != null
    LaunchedEffect(reduced, paused) {
        if (reduced) { typed = Ideas[0]; return@LaunchedEffect }
        if (paused) return@LaunchedEffect
        var idea = 0; var n = 0; var dir = 1
        delay(700)
        while (true) {
            val s = Ideas[idea]; n += dir; typed = s.take(n)
            var wait = if (dir == 1) 38L else 14L
            if (dir == 1 && n >= s.length) { dir = -1; wait = 1800 } else if (dir == -1 && n <= 0) { dir = 1; idea = (idea + 1) % Ideas.size; wait = 350 }
            delay(wait)
        }
    }
    val name = own ?: typed
    var chosen by remember { mutableStateOf<PadTemplate?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val card = if (PolishGlass.isDark()) Color(0xFF3A3A3C) else Color.White
    fun go() {
        val n = name.trim()
        if (busy || n.isEmpty()) return
        busy = true; error = null
        scope.launch {
            start(n, chosen).onFailure { error = it.message ?: "Couldn't create the project. Try again." }.onSuccess { own = null; chosen = null }
            busy = false
        }
    }
    val shape = RoundedCornerShape(16.dp)
    Column(modifier.fillMaxWidth().testTag("projectsHero"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(
            Modifier.fillMaxWidth().clip(shape).then(if (live) Modifier.border(1.dp, c.borderStrong, shape) else Modifier.background(c.fillNeutral)).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (!live) {
                Column(Modifier.fillMaxWidth().padding(vertical = 8.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    FolderMark(120.dp, reduced)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Parts.forEachIndexed { i, p ->
                            val a = remember { Animatable(0f) }
                            LaunchedEffect(Unit) { delay(1000L + i * 120L); a.animateTo(1f, spring(0.7f, 180f)) }
                            Box(Modifier.offset(x = ((1f - a.value) * From[i].first).dp, y = ((1f - a.value) * From[i].second).dp).alpha(a.value.coerceIn(0f, 1f))) { PartChip(p, card) }
                        }
                    }
                    Text("Start a project", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    FolderMark(64.dp, true)
                    Column {
                        Text("Start a project", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                        Text("One folder for its files, chats, tasks and artifacts.", color = c.textSecondary, fontSize = 12.5.sp)
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp)).border(1.dp, c.borderStrong, RoundedCornerShape(8.dp)).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                        BasicTextField(
                            value = name, onValueChange = { own = it }, singleLine = true,
                            textStyle = TextStyle(color = c.textPrimary, fontSize = 13.sp), cursorBrush = SolidColor(c.textPrimary),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go), keyboardActions = KeyboardActions(onGo = { go() }),
                            modifier = Modifier.fillMaxWidth().testTag("projectsHeroInput").semantics { contentDescription = "Project name" },
                        )
                    }
                    Box(
                        Modifier.height(36.dp).clip(RoundedCornerShape(8.dp)).background(c.textPrimary).testTag("projectsHeroStart")
                            .clickable(enabled = !busy, role = Role.Button, onClick = ::go).padding(horizontal = 16.dp),
                        contentAlignment = Alignment.Center,
                    ) { Text(if (busy) "Starting…" else "Start", color = c.bgPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
                }
                chosen?.let { Text("From the ${it.name} template", color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.testTag("projectsHeroChosen")) }
                error?.let { Text(it, color = com.allternit.core.design.AllternitStatic.StatusError, fontSize = 12.5.sp) }
                // The preview: a folder tab that takes the typed name, then the four parts as rows (slide in, 0.4 s + 0.12 s each).
                Column(Modifier.fillMaxWidth()) {
                    Row(
                        Modifier.fillMaxWidth(0.62f).clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(Modifier.size(9.dp).background(PolishGlass.Coral))
                        Text(name.ifEmpty { " " } + if (reduced) "" else "|", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(bottomStart = 12.dp, bottomEnd = 12.dp, topEnd = 12.dp)).background(c.fillNeutral).padding(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Parts.forEachIndexed { i, p ->
                            val a = remember { Animatable(if (reduced) 1f else 0f) }
                            LaunchedEffect(Unit) { if (!reduced) { delay(400L + i * 120L); a.animateTo(1f, tween(450, easing = Ease)) } }
                            Row(
                                Modifier.fillMaxWidth().alpha(a.value).offset(x = ((1f - a.value) * 24f).dp).clip(RoundedCornerShape(8.dp)).background(card)
                                    .border(1.dp, c.borderSubtle, RoundedCornerShape(8.dp)).padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(painterResource(p.icon), null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
                                Text(p.name, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text(p.empty, color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.End)
                            }
                        }
                    }
                }
            }
        }
        Text("Start from a template", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        // The real built-in templates, two across, each drawn from its tile layout.
        builtInPadTemplates.chunked(2).forEachIndexed { row, pair ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                pair.forEachIndexed { col, t ->
                    val on = chosen?.id == t.id
                    Column(
                        Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).border(if (on) 2.dp else 1.dp, if (on) PolishGlass.Coral else c.borderStrong, RoundedCornerShape(12.dp))
                            .testTag("projectsHeroTemplate_" + t.id).clickable(role = Role.Button, onClickLabel = "Use the ${t.name} template") { chosen = if (on) null else t }.padding(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        PadMini(t, card, reduced, 0.9f + (row * 2 + col) * 0.08f)
                        Column(Modifier.padding(horizontal = 4.dp)) {
                            Text(t.name, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                            Text(t.blurb, color = c.textSecondary, fontSize = 11.5.sp, modifier = Modifier.padding(top = 2.dp))
                            Text("${t.tiles.size} tiles" + (defaultOf(t.id)?.let { " · $it default" } ?: ""), color = c.textTertiary, fontSize = 11.sp, modifier = Modifier.padding(top = 4.dp))
                        }
                    }
                }
                if (pair.size == 1) Box(Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun PartChip(p: Part, card: Color) {
    val c = AllternitTheme.colors
    Row(
        Modifier.clip(RoundedCornerShape(50)).background(card).border(1.dp, c.borderStrong, RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(painterResource(p.icon), null, tint = c.textPrimary, modifier = Modifier.size(13.dp))
        Text(p.name, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
    }
}

/** A:// cells spring into the folder outline with the coral core in the middle. */
@Composable
private fun FolderMark(size: androidx.compose.ui.unit.Dp, reduced: Boolean) {
    val c = AllternitTheme.colors
    val coral = PolishGlass.Coral
    val ink = c.textPrimary
    val grow = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(reduced) { if (!reduced) grow.animateTo(1f, spring(0.7f, 180f)) }
    Canvas(Modifier.size(size).semantics { contentDescription = "Folder" }) {
        val cell = this.size.width / 15f
        val yOff = (this.size.height - cell * 8f) / 2f
        val g = grow.value
        val s = cell * 0.76f * g
        fun cellAt(x: Int, y: Int, col: Color) = drawRect(col, Offset(x * cell + (cell - s) / 2f, yOff + y * cell + (cell - s) / 2f), Size(s, s))
        Folder.forEach { (x, y) -> cellAt(x, y, ink) }
        cellAt(7, 4, coral)
    }
}

/** Mini pad: the template's real tiles on the 4-column grid (S 1x1, M 2x1, L 2x2, W 4x1), popping in. */
@Composable
private fun PadMini(t: PadTemplate, card: Color, reduced: Boolean, delayS: Float) {
    val c = AllternitTheme.colors
    val placed = remember(t) {
        val taken = HashSet<Int>()
        var cursor = 0
        t.tiles.map { tile ->
            val (w, h) = when (tile.size) { PadSize.S -> 1 to 1; PadSize.M -> 2 to 1; PadSize.L -> 2 to 2; PadSize.W -> 4 to 1 }
            var p = cursor
            while (true) {
                val x = p % 4; val y = p / 4
                if (x + w <= 4 && (0 until h).all { dy -> (0 until w).all { dx -> (y + dy) * 4 + x + dx !in taken } }) {
                    (0 until h).forEach { dy -> (0 until w).forEach { dx -> taken += (y + dy) * 4 + x + dx } }
                    cursor = p; break
                }
                p++
            }
            Triple(p % 4, p / 4, w to h)
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.fillNeutral).padding(8.dp).semantics { contentDescription = "${t.name} layout" }) {
        val gap = 4.dp
        val cellW = (maxWidth - gap * 3) / 4
        val cellH = 12.dp
        val rows = placed.maxOf { (_, y, s) -> y + s.second }
        Box(Modifier.fillMaxWidth().height(cellH * rows + gap * (rows - 1))) {
            placed.forEachIndexed { i, (x, y, s) ->
                val a = remember(t) { Animatable(if (reduced) 1f else 0f) }
                LaunchedEffect(t) { if (!reduced) { delay((delayS * 1000).toLong() + i * 60L); a.animateTo(1f, tween(300, easing = Ease)) } }
                Box(
                    Modifier.offset(x = (cellW + gap) * x, y = (cellH + gap) * y).width(cellW * s.first + gap * (s.first - 1)).height(cellH * s.second + gap * (s.second - 1))
                        .scale(0.85f + 0.15f * a.value).alpha(a.value).clip(RoundedCornerShape(4.dp)).background(card).border(1.dp, c.borderSubtle, RoundedCornerShape(4.dp)),
                )
            }
        }
    }
}
