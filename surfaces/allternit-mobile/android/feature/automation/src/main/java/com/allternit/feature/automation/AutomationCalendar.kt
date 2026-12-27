package com.allternit.feature.automation

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import androidx.compose.ui.zIndex
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.bots.RoutineRule
import kotlinx.coroutines.launch
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale
import kotlin.math.roundToInt
import com.allternit.core.design.R as DesignR

/*
 * The scheduler (iOS AutomationScheduler, restored 11-30 per FEEDBACK 49): Day, Week and Month over the runs of every
 * scheduled task, plus the Graph (iOS AutomationTasksGraph).
 * - Month: Monday-first cells with a coloured mark per task (dots, "+N"), today outlined, and Upcoming cards under it.
 *   Tap a cell: that day in Day mode. Press and hold a cell: it lifts (scale 1.03, shadow, ~180 ms spring) and lists up
 *   to 4 runs ("9:00 AM · Daily digest · Scheduled"); letting go opens the day.
 * - Week: day headers (tap = Day mode) over a 7-column hour grid.
 * - Day: an hour grid with status-coloured chips and a "‹ Month" chip back. Empty day: "Nothing on <date>" + New task.
 * Tap an empty hour to start a task at that time. Moving a run: press and hold a chip, then drag (15-minute steps,
 * as iOS SchedulerChip); the same move is on the chip's accessibility actions.
 */

/** One button goes round them: Month, Week, Day. */
private enum class CalMode(val label: String, val icon: Int) {
    Month("Month", DesignR.drawable.ph_calendar_blank), Week("Week", DesignR.drawable.ph_columns), Day("Day", DesignR.drawable.ph_list_dashes)
}

/** One run on the calendar: a coming run of a schedule ("scheduled") or a past run with its result. */
private data class Occurrence(val at: LocalDateTime, val task: AutoTask, val status: String) {
    val upcoming: Boolean get() = status == "scheduled"
}

/** One chip placed in a day column: its lane among runs in the same half hour, and how many runs it stands for. */
private data class Placed(val o: Occurrence, val lane: Int, val lanes: Int, val count: Int)

private const val HOUR_DP = 44
private val WEEKDAY_LETTERS = listOf("M", "T", "W", "T", "F", "S", "S")

private fun statusLabel(s: String): String = when (s) {
    "scheduled" -> "Scheduled"
    "running", "working" -> "Running"
    "needs_you", "waiting", "queued", "out_of_tries", "stopped", "result_unknown" -> runStateWords(s)
    "done", "completed", "success", "succeeded", "ok" -> "Succeeded"
    "failed", "error" -> "Failed"
    "cancelled" -> "Cancelled"
    "skipped" -> "Skipped"
    else -> s.replaceFirstChar { it.uppercase() }
}

/** The task's mark colour (the same tints as [TypeTag]). */
@Composable
internal fun markColor(type: TaskType): Color {
    val c = AllternitTheme.colors
    return when (type) {
        TaskType.Goal -> c.accentCowork
        TaskType.Routine -> c.accentCode
        TaskType.Loop -> c.accentBrowser
        TaskType.Heartbeat -> c.accentChat
        TaskType.Flow -> c.textPrimary
    }
}

/** A coming run wears its task's mark colour; a past run wears its result's colour. */
@Composable
private fun chipColor(o: Occurrence): Color = if (o.upcoming) markColor(o.task.type) else stateColor(o.status)

private fun startOfWeek(d: LocalDate): LocalDate = d.minusDays((d.dayOfWeek.value - 1).toLong())
private fun fmt(d: LocalDate, pattern: String): String = d.format(DateTimeFormatter.ofPattern(pattern, Locale.getDefault()))
private fun hourLabel(h: Int): String = RoutineRule.time(h * 60)

private fun dayWord(d: LocalDate, today: LocalDate): String = when (d) {
    today -> "Today"
    today.plusDays(1) -> "Tomorrow"
    else -> fmt(d, "EEE, MMM d")
}

@Composable
internal fun AutomationCalendar(store: AutomationStore, tasks: List<AutoTask>, onOpen: (AutoTask) -> Unit, onNewAt: (String) -> Unit) {
    val c = AllternitTheme.colors
    var mode by remember { mutableStateOf(CalMode.Month) }
    var anchor by remember { mutableStateOf(LocalDate.now()) }
    val today = LocalDate.now()
    val occ = remember(tasks) {
        val zone = ZoneId.systemDefault()
        val now = LocalDateTime.now()
        val coming = tasks.filter { it.isActive }.flatMap { t -> CronWords.upcoming(t, 62).map { Occurrence(it, t, "scheduled") } }
        val past = tasks.flatMap { t ->
            t.runs.filter { !it.isQuiet }.mapNotNull { r ->
                parseTime(r.startedAt).takeIf { it > 0 }?.let { ms -> Occurrence(LocalDateTime.ofInstant(Instant.ofEpochMilli(ms), zone), t, r.status) }
            }
        }.filter { !it.at.isAfter(now) }
        (past + coming).sortedBy { it.at }
    }
    val byDay = remember(occ) { occ.groupBy { it.at.toLocalDate() } }
    // A goal shows on its due date.
    val due = remember(tasks) {
        tasks.filter { it.type == TaskType.Goal && !it.targetDate.isNullOrBlank() }
            .mapNotNull { t -> runCatching { LocalDate.parse(t.targetDate.orEmpty().take(10)) }.getOrNull()?.let { it to t } }
            .groupBy({ it.first }, { it.second })
    }
    // What has no time to show: it starts on an event, or when asked.
    val untimed = remember(tasks) { tasks.filter { it.item != null && it.type != TaskType.Goal && it.scheduleType == "manual" } }
    val openDay: (LocalDate) -> Unit = { d -> anchor = d; mode = CalMode.Day }

    Column(Modifier.fillMaxSize().testTag("automationCalendar")) {
        if (tasks.isEmpty()) {
            EmptyState("Nothing scheduled", "Schedule a task and its runs show up here.", Modifier.padding(horizontal = 20.dp), "New task", onAction = { onNewAt(CronWords.DEFAULT_CRON) }, art = com.allternit.core.design.EmptyArtKind.Bell)
            return
        }
        val weekStart = startOfWeek(anchor)
        val title = when (mode) {
            CalMode.Day -> fmt(anchor, "EEE, MMM d")
            CalMode.Week -> fmt(weekStart, "MMM d") + " – " + fmt(weekStart.plusDays(6), "MMM d")
            CalMode.Month -> fmt(anchor, "MMMM yyyy")
        }
        val showsToday = when (mode) {
            CalMode.Day -> anchor == today
            CalMode.Week -> !today.isBefore(weekStart) && today.isBefore(weekStart.plusDays(7))
            CalMode.Month -> anchor.year == today.year && anchor.month == today.month
        }
        fun step(dir: Long) {
            anchor = when (mode) {
                CalMode.Day -> anchor.plusDays(dir)
                CalMode.Week -> anchor.plusWeeks(dir)
                CalMode.Month -> anchor.withDayOfMonth(1).plusMonths(dir)
            }
        }

        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (mode == CalMode.Day) SmallChip("‹ Month", "automationBackToMonth") { mode = CalMode.Month }
                Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 2.dp).testTag("automationCalTitle"))
                if (!showsToday) SmallChip("Today", "automationCalToday") { anchor = today }
                StepButton(DesignR.drawable.ph_caret_left, "Previous ${mode.label.lowercase()}", "automationCalPrev") { step(-1) }
                StepButton(DesignR.drawable.ph_caret_right, "Next ${mode.label.lowercase()}", "automationCalNext") { step(1) }
                val next = CalMode.entries[(mode.ordinal + 1) % CalMode.entries.size]
                StepButton(mode.icon, "Calendar: ${mode.label}. Show ${next.label.lowercase()}", "automationCalModeCycle") { mode = next }
            }
            if (mode != CalMode.Month) {
                val days = if (mode == CalMode.Day) listOf(anchor) else (0L until 7L).map { weekStart.plusDays(it) }
                days.flatMap { due[it].orEmpty() }.forEach { g -> DueRow(g) { onOpen(g) } }
            }
        }

        when (mode) {
            CalMode.Month -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
                MonthGrid(anchor, today, byDay, due, openDay)
                UpcomingCards(store, occ.filter { it.upcoming }.take(5), today, onOpen)
                if (untimed.isNotEmpty()) Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(top = 14.dp).testTag("automationUntimed"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("NOT ON THE CALENDAR", color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.6.sp)
                    untimed.forEach { t -> TaskRow(t, onOpen = { onOpen(t) }) }
                }
            }
            CalMode.Week -> Column(Modifier.weight(1f)) {
                val days = (0L until 7L).map { weekStart.plusDays(it) }
                Row(Modifier.fillMaxWidth().padding(start = 52.dp, end = 12.dp)) {
                    days.forEachIndexed { i, d ->
                        val isToday = d == today
                        Column(
                            Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp)).testTag("automationWeekDay_$d")
                                .clickable(role = Role.Button, onClickLabel = "Open ${fmt(d, "EEEE, MMMM d")}") { openDay(d) }.padding(vertical = 4.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text(WEEKDAY_LETTERS[i], color = c.textTertiary, fontSize = 11.sp)
                            Text("${d.dayOfMonth}", color = if (isToday) c.accentPrimary else c.textPrimary, fontSize = 14.sp, fontWeight = if (isToday) FontWeight.SemiBold else FontWeight.Normal)
                        }
                    }
                }
                HourGrid(store, days, byDay, onOpen, onNewAt, Modifier.weight(1f))
            }
            CalMode.Day -> Column(Modifier.weight(1f)) {
                if (byDay[anchor].isNullOrEmpty()) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp).testTag("automationDayEmpty"),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text("Nothing on ${fmt(anchor, "EEEE, MMM d")}", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                        ActionPill("+ New task", "automationDayNew") { onNewAt(CronWords.DEFAULT_CRON) }
                    }
                }
                HourGrid(store, listOf(anchor), byDay, onOpen, onNewAt, Modifier.weight(1f))
            }
        }
    }
}

/** A goal on the day it is due. */
@Composable
private fun DueRow(g: AutoTask, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_target), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
        Text(g.name, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Text("Due", color = c.textSecondary, fontSize = 12.sp)
    }
}

@Composable
private fun SmallChip(label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 32.dp).clip(CircleShape).background(c.fillNeutral).testTag(tag)
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp, vertical = 6.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
}

@Composable
private fun StepButton(icon: Int, label: String, tag: String, onClick: () -> Unit) {
    Box(
        Modifier.size(44.dp).clip(CircleShape).testTag(tag).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(18.dp)) }
}

@Composable
private fun MonthGrid(anchor: LocalDate, today: LocalDate, byDay: Map<LocalDate, List<Occurrence>>, due: Map<LocalDate, List<AutoTask>>, openDay: (LocalDate) -> Unit) {
    val c = AllternitTheme.colors
    val first = anchor.withDayOfMonth(1)
    val from = startOfWeek(first)
    val to = startOfWeek(first.withDayOfMonth(first.lengthOfMonth())).plusDays(7)
    val weeks = (ChronoUnit.DAYS.between(from, to) / 7).toInt()
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            WEEKDAY_LETTERS.forEach { Text(it, color = c.textTertiary, fontSize = 11.sp, modifier = Modifier.weight(1f).padding(start = 4.dp)) }
        }
        for (w in 0 until weeks) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for (i in 0 until 7) {
                    val d = from.plusDays((w * 7 + i).toLong())
                    MonthCell(d, d.month == first.month, d == today, byDay[d].orEmpty(), due[d].orEmpty(), openDay, Modifier.weight(1f))
                }
            }
        }
    }
}

/** Places the peek card above its cell (below when there is no room), kept inside the window. */
private class PeekPosition(private val gap: Int) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        val x = (anchorBounds.center.x - popupContentSize.width / 2).coerceIn(0, (windowSize.width - popupContentSize.width).coerceAtLeast(0))
        val above = anchorBounds.top - gap - popupContentSize.height
        return IntOffset(x, if (above >= 0) above else anchorBounds.bottom + gap)
    }
}

@Composable
private fun MonthCell(day: LocalDate, inMonth: Boolean, isToday: Boolean, items: List<Occurrence>, goals: List<AutoTask>, openDay: (LocalDate) -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val density = LocalDensity.current
    var held by remember(day) { mutableStateOf(false) }
    val lift = spring<Float>(dampingRatio = 0.82f, stiffness = 700f)
    val scale by animateFloatAsState(if (held) 1.03f else 1f, lift, label = "cellLift")
    val shadow by animateDpAsState(if (held) 12.dp else 0.dp, spring(dampingRatio = 0.82f, stiffness = 700f), label = "cellShadow")
    val shape = RoundedCornerShape(8.dp)
    val marks = items.distinctBy { it.task.key }
    val label = fmt(day, "EEEE, MMMM d") + if (items.isEmpty()) ", nothing scheduled" else ", ${items.size} run${if (items.size == 1) "" else "s"}" +
        goals.joinToString("") { ", ${it.name} is due" }
    Box(modifier.zIndex(if (held) 1f else 0f)) {
        Column(
            Modifier.fillMaxWidth().heightIn(min = 52.dp)
                .graphicsLayer { scaleX = scale; scaleY = scale }
                .shadow(shadow, shape, clip = false)
                .clip(shape)
                .background(if (held) c.bgPrimary else Color.Transparent)
                .border(1.dp, if (isToday) c.accentPrimary else c.borderSubtle, shape)
                .alpha(if (inMonth) 1f else 0.5f)
                .testTag("automationDay_$day")
                .pointerInput(day) {
                    detectTapGestures(
                        onTap = { openDay(day) },
                        onLongPress = { held = true; Haptics.perform(view, Haptics.Kind.Tap) },
                        onPress = { tryAwaitRelease(); if (held) { held = false; openDay(day) } },
                    )
                }
                .semantics(mergeDescendants = true) {
                    role = Role.Button
                    contentDescription = label
                    onClick(label = "Open the day") { openDay(day); true }
                }
                .padding(4.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                "${day.dayOfMonth}", color = if (isToday) c.accentPrimary else c.textSecondary, fontSize = 12.sp,
                fontWeight = if (isToday) FontWeight.SemiBold else FontWeight.Normal, modifier = Modifier.padding(start = 2.dp),
            )
            if (goals.isNotEmpty()) Icon(painterResource(DesignR.drawable.ph_target), null, tint = c.textPrimary, modifier = Modifier.padding(start = 2.dp).size(12.dp))
            if (marks.isNotEmpty()) {
                Row(horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(start = 2.dp)) {
                    marks.take(3).forEach { o -> Box(Modifier.size(7.dp).clip(CircleShape).background(chipColor(o))) }
                    if (marks.size > 3) Text("+${marks.size - 3}", color = c.textTertiary, fontSize = 9.sp, maxLines = 1)
                }
            }
        }
        if (held) {
            val gap = with(density) { 8.dp.roundToPx() }
            Popup(popupPositionProvider = remember(gap) { PeekPosition(gap) }, properties = PopupProperties(focusable = false, clippingEnabled = false)) {
                DayPeek(day, items)
            }
        }
    }
}

/** The held day's runs: up to four, then "+N more". */
@Composable
private fun DayPeek(day: LocalDate, items: List<Occurrence>) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.width(248.dp).shadow(16.dp, shape).clip(shape).background(c.bgPrimary).border(1.dp, c.borderSubtle, shape)
            .padding(12.dp).testTag("automationDayPeek"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(fmt(day, "EEEE, MMM d"), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
        if (items.isEmpty()) Text("Nothing on ${fmt(day, "MMM d")}", color = c.textSecondary, fontSize = 13.sp)
        items.take(4).forEach { o ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.size(7.dp).clip(CircleShape).background(chipColor(o)))
                Text(
                    "${CronWords.time(o.at)} · ${displayName(o.task.name)} · ${statusLabel(o.status)}",
                    color = c.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (items.size > 4) Text("+${items.size - 4} more", color = c.textTertiary, fontSize = 12.sp)
    }
}

/** Upcoming cards under the month: the next runs, each movable like a chip. */
@Composable
private fun UpcomingCards(store: AutomationStore, items: List<Occurrence>, today: LocalDate, onOpen: (AutoTask) -> Unit) {
    val c = AllternitTheme.colors
    if (items.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(top = 14.dp).testTag("automationUpcoming"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("UPCOMING", color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.6.sp)
        items.forEach { o -> OccurrenceRow(store, o, today, onOpen) }
    }
}

/** Drag state for moving one run (iOS SchedulerChip). */
private class MoveState {
    var dy by mutableFloatStateOf(0f)
    var dragging by mutableStateOf(false)
}

/**
 * Press and hold, then drag, moves a coming run in 15-minute steps of [stepDp]; the same moves are accessibility
 * actions. Past runs, non-cron tasks and tasks this account can't run stay put.
 */
@Composable
private fun moveModifier(store: AutomationStore, o: Occurrence, stepDp: Float, state: MoveState): Modifier {
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val view = LocalView.current
    val rule = remember(o.task.scheduleExpression, o.upcoming) { if (o.upcoming && o.task.isCron && o.task.canRun) RoutineRule.fromCron(o.task.scheduleExpression) else null }
        ?: return Modifier
    val stepPx = with(density) { stepDp.dp.toPx() }
    val moveBy: (Int) -> Unit = { minutes ->
        val at = (rule.at + minutes).coerceIn(0, 24 * 60 - 15)
        if (at != rule.at) scope.launch { store.setCron(o.task, rule.copy(at = at).cron) }
    }
    return Modifier
        .offset { IntOffset(0, state.dy.roundToInt()) }
        .zIndex(if (state.dragging) 1f else 0f)
        .graphicsLayer {
            val s = if (state.dragging) 1.03f else 1f
            scaleX = s; scaleY = s; shadowElevation = if (state.dragging) 24f else 0f
        }
        .pointerInput(o.task.id, o.at) {
            detectDragGesturesAfterLongPress(
                onDragStart = { state.dragging = true; Haptics.perform(view, Haptics.Kind.Tap) },
                onDrag = { change, amount -> change.consume(); state.dy += amount.y },
                onDragEnd = { val steps = (state.dy / stepPx).roundToInt(); state.dragging = false; state.dy = 0f; moveBy(steps * 15) },
                onDragCancel = { state.dragging = false; state.dy = 0f },
            )
        }
        .semantics {
            customActions = listOf(
                CustomAccessibilityAction("Move 15 minutes earlier") { moveBy(-15); true },
                CustomAccessibilityAction("Move 15 minutes later") { moveBy(15); true },
            )
        }
}

/** One upcoming run as a card: the task's mark, name, when, and its type. A tap opens the task. */
@Composable
private fun OccurrenceRow(store: AutomationStore, o: Occurrence, today: LocalDate, onOpen: (AutoTask) -> Unit) {
    val c = AllternitTheme.colors
    val move = remember(o.task.id, o.at) { MoveState() }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp)
            .then(moveModifier(store, o, 24f, move))
            .clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).testTag("automationOcc_${o.task.id}")
            .clickable(role = Role.Button) { onOpen(o.task) }.padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(10.dp).clip(CircleShape).background(chipColor(o)))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(displayName(o.task.name), color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(dayWord(o.at.toLocalDate(), today) + " · " + CronWords.time(o.at), color = c.textSecondary, fontSize = 12.sp)
        }
        TypeTag(o.task.type)
    }
}

/** Collapses a task that runs many times a day into one chip, then gives runs in the same half hour side-by-side lanes. */
private fun place(items: List<Occurrence>): List<Placed> {
    val kept = items.groupBy { it.task.key to it.upcoming }.flatMap { (_, runs) ->
        if (runs.size > 8) listOf(runs.first() to runs.size) else runs.map { it to 1 }
    }.sortedBy { it.first.at }
    return kept.groupBy { (o, _) -> (o.at.hour * 60 + o.at.minute) / 30 }.values.flatMap { slot ->
        slot.mapIndexed { i, (o, n) -> Placed(o, i, slot.size, n) }
    }
}

/** The hour grid for one day (Day) or seven (Week): hour rows you can tap to add, and the runs as chips. */
@Composable
private fun HourGrid(store: AutomationStore, days: List<LocalDate>, byDay: Map<LocalDate, List<Occurrence>>, onOpen: (AutoTask) -> Unit, onNewAt: (String) -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    val density = LocalDensity.current
    val scroll = rememberScrollState(with(density) { (7 * HOUR_DP).dp.roundToPx() })
    val compact = days.size > 1
    val line = c.borderSubtle
    Row(modifier.fillMaxWidth().verticalScroll(scroll).padding(start = 8.dp, end = 12.dp, top = 8.dp, bottom = 24.dp).testTag("automationHourGrid")) {
        Column(Modifier.width(44.dp)) {
            for (h in 0 until 24) {
                Box(Modifier.fillMaxWidth().height(HOUR_DP.dp)) {
                    Text(hourLabel(h), color = c.textTertiary, fontSize = 10.sp, maxLines = 1, modifier = Modifier.offset(y = (-6).dp))
                }
            }
        }
        days.forEach { d ->
            BoxWithConstraints(Modifier.weight(1f).height((24 * HOUR_DP).dp).drawBehind {
                if (compact) drawLine(line, Offset(0f, 0f), Offset(0f, size.height), 1.dp.toPx())
            }) {
                val colW = maxWidth
                Column(Modifier.fillMaxSize()) {
                    for (h in 0 until 24) {
                        Box(
                            Modifier.fillMaxWidth().height(HOUR_DP.dp)
                                .drawBehind { drawLine(line, Offset(0f, 0f), Offset(size.width, 0f), 1.dp.toPx()) }
                                .testTag("automationSlot_${d}_$h")
                                .clickable(onClickLabel = "New task at ${hourLabel(h)}") { onNewAt("0 $h * * *") },
                        )
                    }
                }
                place(byDay[d].orEmpty()).forEach { p ->
                    val top = (p.o.at.hour * 60 + p.o.at.minute) * HOUR_DP / 60f
                    val w = colW / p.lanes
                    GridChip(
                        store, p.o, p.count, compact, onOpen,
                        Modifier.offset(x = w * p.lane, y = top.dp).width(w).height((HOUR_DP * 0.6f).dp).padding(1.dp),
                    )
                }
            }
        }
    }
}

/** A run in the hour grid, tinted by its status (a coming run by its task's mark). */
@Composable
private fun GridChip(store: AutomationStore, o: Occurrence, count: Int, compact: Boolean, onOpen: (AutoTask) -> Unit, modifier: Modifier) {
    val c = AllternitTheme.colors
    val tint = chipColor(o)
    val move = remember(o.task.id, o.at) { MoveState() }
    val name = displayName(o.task.name) + if (count > 1) " ×$count" else ""
    Row(
        modifier
            .then(if (count == 1) moveModifier(store, o, HOUR_DP / 4f, move) else Modifier)
            .clip(RoundedCornerShape(6.dp)).background(tint.copy(alpha = 0.16f))
            .testTag("automationChip_${o.task.id}")
            .clickable(role = Role.Button, onClickLabel = "Open $name") { onOpen(o.task) },
    ) {
        Box(Modifier.width(3.dp).fillMaxHeight().background(tint))
        Column(Modifier.padding(horizontal = 4.dp, vertical = 2.dp)) {
            Text(name, color = c.textPrimary, fontSize = if (compact) 9.sp else 12.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (!compact) Text(CronWords.time(o.at) + " · " + statusLabel(o.status), color = c.textSecondary, fontSize = 10.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}


/** The graph (iOS AutomationTasksGraph): goals with the routines and loops that serve them, then everything else; each with its run strip and next run. */
@Composable
internal fun AutomationGraph(store: AutomationStore, tasks: List<AutoTask>, all: Boolean, onOpen: (AutoTask) -> Unit) {
    val c = AllternitTheme.colors
    if (tasks.isEmpty()) { EmptyState("Nothing to draw yet", "Scheduled routines and loops appear here with their recent runs.", Modifier.padding(horizontal = 20.dp), art = com.allternit.core.design.EmptyArtKind.Flow); return }
    val goals = if (all) store.of(TaskType.Goal) else emptyList()
    val linked = tasks.filter { t -> t.goalId != null && goals.any { it.id == t.goalId } }
    val free = tasks - linked.toSet()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp).testTag("automationGraph"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        goals.forEach { g ->
            val kids = linked.filter { it.goalId == g.id }
            if (kids.isNotEmpty()) {
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable(role = Role.Button) { onOpen(g) }.padding(12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(g.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    Text("${(g.progress ?: 0.0).toInt()}%", color = c.textSecondary, fontSize = 13.sp)
                }
                kids.forEach { GraphNode(store, it, indent = true, onOpen = onOpen) }
            }
        }
        free.forEach { GraphNode(store, it, indent = false, onOpen = onOpen) }
    }
}

@Composable
private fun GraphNode(store: AutomationStore, t: AutoTask, indent: Boolean, onOpen: (AutoTask) -> Unit) {
    val c = AllternitTheme.colors
    Column(
        Modifier.fillMaxWidth().padding(start = if (indent) 20.dp else 0.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
            .testTag("automationNode_${t.id}").clickable(role = Role.Button) { onOpen(t) }.padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            TypeTag(t.type)
            Text(displayName(t.name), color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        }
        Text(listOfNotNull(CronWords.of(t), CronWords.nextLabel(t.nextRunAt)?.let { "next $it" }, store.botName(t.agentId)).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
        if (t.runs.isNotEmpty()) RunStrip(t.runs)
    }
}
