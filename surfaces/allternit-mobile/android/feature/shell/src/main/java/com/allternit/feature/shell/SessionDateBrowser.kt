package com.allternit.feature.shell

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.Icon
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import com.allternit.core.design.R as DesignR
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.design.AllternitTheme
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.YearMonth
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.temporal.TemporalAdjusters
import java.util.Locale

internal enum class SessionDateView { List, Week, Month, Year }

internal class SessionDateBrowserState {
    var view by mutableStateOf(SessionDateView.List)
    var anchor by mutableStateOf(LocalDate.now())
    var day by mutableStateOf<LocalDate?>(null)
}

@Composable
internal fun rememberSessionDateBrowserState() = remember { SessionDateBrowserState() }

@Composable
internal fun SessionDateViewControl(state: SessionDateBrowserState) {
    val options = SessionDateView.entries
    val next = options[(options.indexOf(state.view) + 1) % options.size]
    val haptic = androidx.compose.ui.platform.LocalHapticFeedback.current
    val icon = when (next) {
        SessionDateView.List -> DesignR.drawable.ph_list
        SessionDateView.Week -> DesignR.drawable.ph_list_dashes
        SessionDateView.Month -> DesignR.drawable.ph_calendar_blank
        SessionDateView.Year -> DesignR.drawable.ph_squares_four
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.End) {
        Box(
            Modifier.size(44.dp)
                .clickable(role = Role.Button) {
                    haptic.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.TextHandleMove)
                    state.view = next
                    state.day = null
                }
                .semantics { contentDescription = "Layout: ${state.view.name}. Show as ${next.name.lowercase()}" },
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(icon), contentDescription = null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp))
        }
    }
}

@Composable
private fun DateButton(text: String, label: String, chosen: Boolean = false, modifier: Modifier = Modifier, activityCount: Int = 0, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(8.dp))
            .background(when { chosen -> c.accentPrimary.copy(alpha = 0.35f); activityCount > 0 -> c.accentPrimary.copy(alpha = (0.12f + activityCount.coerceAtMost(5) * 0.06f)); else -> c.bgPanel })
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label; selected = chosen }
            .padding(4.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = if (chosen) c.accentPrimary else c.textPrimary, fontSize = 14.sp, textAlign = TextAlign.Center)
    }
}

/** Only a real last-activity instant is dated; never substitute creation time or the current clock. */
private fun activityInstant(session: AgentSession) = session.updatedAt?.let {
    runCatching { OffsetDateTime.parse(it).toInstant() }.getOrNull()
}

@Composable
internal fun SessionDateBrowser(
    sessions: List<AgentSession>,
    state: SessionDateBrowserState,
    onOpen: (AgentSession) -> Unit,
    loading: Boolean,
    error: String?,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val zone = ZoneId.systemDefault()
    val dated = remember(sessions, zone) { sessions.map { it to activityInstant(it) } }
    val byDay = remember(dated, zone) {
        dated.filter { it.second != null }.sortedByDescending { it.second }
            .groupBy { it.second!!.atZone(zone).toLocalDate() }.mapValues { (_, rows) -> rows.map { it.first } }
    }
    val unavailable = dated.filter { it.second == null }.map { it.first }
    val month = YearMonth.from(state.anchor)
    val monday = state.anchor.with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))
    val periodDays = when (state.view) {
        SessionDateView.Week -> (0L..6L).map { monday.plusDays(it) }
        SessionDateView.Month -> (1..month.lengthOfMonth()).map { month.atDay(it) }
        else -> emptyList()
    }
    val visibleDays = periodDays.filter { state.day == null || state.day == it }
    val label = when (state.view) {
        SessionDateView.Week -> "${monday.format(DateTimeFormatter.ofPattern("MMM d, yyyy"))} – ${monday.plusDays(6).format(DateTimeFormatter.ofPattern("MMM d, yyyy"))}"
        SessionDateView.Year -> state.anchor.year.toString()
        else -> month.format(DateTimeFormatter.ofPattern("MMMM yyyy"))
    }
    LazyColumn(modifier.fillMaxSize(), contentPadding = PaddingValues(start = 6.dp, end = 6.dp, bottom = 120.dp)) {
        item {
            Text("Loaded sessions by last activity", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(8.dp))
            if (loading) {
                Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(20.dp), color = c.textSecondary, strokeWidth = 2.dp)
                    Text("Loading sessions…", color = c.textSecondary)
                }
            }
            error?.let { Text(it, color = c.textSecondary, modifier = Modifier.padding(8.dp)) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                DateButton("‹", "Previous ${state.view.name.lowercase()}", modifier = Modifier.width(48.dp)) {
                    state.anchor = when (state.view) {
                        SessionDateView.Week -> state.anchor.minusWeeks(1)
                        SessionDateView.Year -> state.anchor.minusYears(1)
                        else -> state.anchor.minusMonths(1)
                    }
                    state.day = null
                }
                Text(label, color = c.textPrimary, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f).padding(8.dp).semantics { heading() })
                DateButton("›", "Next ${state.view.name.lowercase()}", modifier = Modifier.width(48.dp)) {
                    state.anchor = when (state.view) {
                        SessionDateView.Week -> state.anchor.plusWeeks(1)
                        SessionDateView.Year -> state.anchor.plusYears(1)
                        else -> state.anchor.plusMonths(1)
                    }
                    state.day = null
                }
                DateButton("Today", "Go to today", modifier = Modifier.widthIn(min = 56.dp)) {
                    state.anchor = LocalDate.now(zone)
                    state.day = null
                }
            }
            when (state.view) {
                SessionDateView.Week -> Row(Modifier.fillMaxWidth()) {
                    periodDays.forEach { date ->
                        val count = byDay[date].orEmpty().size
                        DateButton("${date.dayOfWeek.getDisplayName(TextStyle.NARROW, Locale.getDefault())}\n${date.dayOfMonth}\n$count", "$date, $count sessions", state.day == date, Modifier.weight(1f), activityCount = count) {
                            state.anchor = date
                            state.day = if (state.day == date) null else date
                        }
                    }
                }
                SessionDateView.Month -> MonthDays(month, byDay.mapValues { it.value.size }, state.day) { date ->
                    state.anchor = date
                    state.day = if (state.day == date) null else date
                }
                SessionDateView.Year -> YearMonths(state.anchor.year, byDay.mapValues { it.value.size }) {
                    state.anchor = it.atDay(1)
                    state.day = null
                    state.view = SessionDateView.Month
                }
                SessionDateView.List -> Unit
            }
            if (state.day != null) DateButton("Show whole ${state.view.name.lowercase()}", "Clear selected date") { state.day = null }
            if (!loading && state.view != SessionDateView.Year && visibleDays.none { byDay[it].orEmpty().isNotEmpty() }) {
                Text("No loaded sessions in this date range.", color = c.textSecondary, modifier = Modifier.padding(12.dp))
            }
        }
        visibleDays.forEach { date ->
            val rows = byDay[date].orEmpty()
            if (rows.isNotEmpty()) {
                item(key = "date-$date") { DateHeading(date.format(DateTimeFormatter.ofPattern("EEEE, MMM d, yyyy"))) }
                items(rows, key = { "dated-${it.id}" }) { DateSessionRow(it, onOpen) }
            }
        }
        if (unavailable.isNotEmpty()) {
            item(key = "unknown") { DateHeading("Date unavailable (${unavailable.size})") }
            items(unavailable, key = { "unknown-${it.id}" }) { DateSessionRow(it, onOpen) }
        }
    }
}

@Composable
private fun DateHeading(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp).semantics { heading() })
}

@Composable
private fun DateSessionRow(session: AgentSession, onOpen: (AgentSession) -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClickLabel = "Open ${session.title}") { onOpen(session) }
        .heightIn(min = 56.dp).padding(12.dp)) {
        Text(session.title, color = c.textPrimary, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(sessionSurfaceLabel(session), color = c.textSecondary, fontSize = 12.sp)
    }
}

@Composable
private fun MonthDays(month: YearMonth, counts: Map<LocalDate, Int>, selected: LocalDate?, onPick: (LocalDate) -> Unit) {
    val offset = month.atDay(1).dayOfWeek.value - 1
    Column {
        Row {
            DayOfWeek.values().forEach { day ->
                Box(Modifier.weight(1f).padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                    Text(day.getDisplayName(TextStyle.SHORT, Locale.getDefault()), color = AllternitTheme.colors.textSecondary, fontSize = 11.sp)
                }
            }
        }
        repeat((offset + month.lengthOfMonth() + 6) / 7) { week ->
            Row(Modifier.fillMaxWidth()) {
                repeat(7) { column ->
                    val number = week * 7 + column - offset + 1
                    if (number in 1..month.lengthOfMonth()) {
                        val date = month.atDay(number)
                        val count = counts[date] ?: 0
                        DateButton("$number\n$count", "$date, $count sessions", selected == date, Modifier.weight(1f), activityCount = count) { onPick(date) }
                    } else Spacer(Modifier.weight(1f))
                }
            }
        }
    }
}

/** Miniatures are one accessible month button each; day-sized touch targets live in Month. */
@Composable
private fun YearMonths(year: Int, counts: Map<LocalDate, Int>, onPick: (YearMonth) -> Unit) {
    val c = AllternitTheme.colors
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val columns = if (maxWidth >= 600.dp) 3 else 2
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            (1..12).chunked(columns).forEach { months ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    months.forEach { number ->
                        val month = YearMonth.of(year, number)
                        val total = (1..month.lengthOfMonth()).sumOf { counts[month.atDay(it)] ?: 0 }
                        val name = month.format(DateTimeFormatter.ofPattern("MMMM"))
                        Column(Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).background(c.bgPanel)
                            .clickable(role = Role.Button) { onPick(month) }
                            .semantics(mergeDescendants = true) { contentDescription = "$name $year, $total sessions. Open month" }
                            .padding(8.dp)) {
                            Text("$name · $total", color = c.textPrimary, fontSize = 13.sp)
                            Text("M  T  W  T  F  S  S", color = c.textTertiary, fontSize = 10.sp)
                            Canvas(Modifier.fillMaxWidth().height(72.dp)) {
                                val cellWidth = size.width / 7f
                                val cellHeight = size.height / 6f
                                val offset = month.atDay(1).dayOfWeek.value - 1
                                for (day in 1..month.lengthOfMonth()) {
                                    val count = counts[month.atDay(day)] ?: 0
                                    val index = offset + day - 1
                                    drawRect(
                                        color = if (count == 0) c.textTertiary.copy(alpha = 0.12f) else c.accentPrimary.copy(alpha = (0.25f + count.coerceAtMost(5) * 0.15f).coerceAtMost(1f)),
                                        topLeft = Offset(index % 7 * cellWidth + 1f, index / 7 * cellHeight + 1f),
                                        size = Size((cellWidth - 2f).coerceAtLeast(1f), (cellHeight - 2f).coerceAtLeast(1f)),
                                    )
                                }
                            }
                        }
                    }
                }
            }
            Text("Monday first. Darker cells mean more loaded sessions. Tap a month to browse days.", color = c.textSecondary, fontSize = 12.sp)
        }
    }
}
