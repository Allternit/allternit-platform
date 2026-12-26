package com.allternit.feature.settings

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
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
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.rememberReducedMotion
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.str
import com.allternit.feature.billing.AccountPlan
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull
import java.util.Locale

private val Ease = CubicBezierEasing(0.22f, 1f, 0.36f, 1f)
private val Amber = Color(0xFFF59E0B)

/** One `GET /api/v1/me/usage/report` row: a model, runtime or day with its totals. */
internal class ReportRow(val group: String, val name: String, val requests: Long, val promptTokens: Long, val completionTokens: Long, val costUsd: Double)

/** The report calls the hybrid card adds to `/me/usage`. */
internal class UsageExtras(val models: List<ReportRow>, val runtimes: List<ReportRow>, val days: List<Double>)

private fun usd(n: Double) = String.format(Locale.US, "$%.2f", n)
private fun tok(n: Long) = if (n >= 1_000_000) String.format(Locale.US, "%.2fM", n / 1e6) else "${Math.round(n / 1e3)}k"
private fun tone(ratio: Double, base: Color) = when { ratio >= 0.95 -> AllternitStatic.StatusError; ratio >= 0.8 -> Amber; else -> base }
private fun sub(id: String) = when (id) { "5h" -> "5-hour"; "7d" -> "7-day"; "month" -> "plan credits"; else -> "" }
private fun ratio(w: UsageWindow): Double? = w.limitUsd?.takeIf { it > 0 }?.let { l -> w.usedRatio ?: (w.usedUsd / l) }

private fun parseRows(v: JsonElement, name: (String) -> String): List<ReportRow> =
    (v as? JsonObject)?.listUnder("rows").orEmpty().map { o ->
        fun n(k: String) = (o[k] as? JsonPrimitive)?.let { it.longOrNull ?: it.doubleOrNull?.toLong() } ?: 0L
        val g = o.str("group") ?: ""
        ReportRow(g, name(g), n("requests"), n("prompt_tokens"), n("completion_tokens"), (o["cost_usd"] as? JsonPrimitive)?.doubleOrNull ?: 0.0)
    }

private fun clientName(g: String) = when (g) {
    "gizzi-code" -> "Gizzi Code"; "desktop" -> "Desktop"; "" -> "Other"
    else -> g.split('-', '_').joinToString(" ") { it.replaceFirstChar { c -> c.uppercase() } }
}

/** The last 7 UTC days of `me/usage/report?group_by=day` for the ACI home Usage widget: [requests] oldest first, missing days 0. */
class UsageWeek(val requests: List<Long>, val costUsd: Double)

/** [fetchUsageWeek] outcome: the week, signed out (401), or unavailable. */
sealed interface UsageWeekResult {
    data class Ready(val week: UsageWeek) : UsageWeekResult
    data object SignedOut : UsageWeekResult
    data object Unavailable : UsageWeekResult
}

private fun utcDay(ms: Long): String =
    java.text.SimpleDateFormat("yyyy-MM-dd", Locale.US).apply { timeZone = java.util.TimeZone.getTimeZone("UTC") }.format(java.util.Date(ms))

/** The one report client (same `Net.get` path as [rememberUsageExtras]), asking only for the last 7 days; `to` is exclusive. */
suspend fun fetchUsageWeek(nowMs: Long = System.currentTimeMillis()): UsageWeekResult {
    val day = 86_400_000L
    val keys = (0 until 7).map { utcDay(nowMs - (6 - it) * day) }
    return when (val r = Net.get("me/usage/report?group_by=day&from=${keys.first()}&to=${utcDay(nowMs + day)}")) {
        is ApiResult.Ok -> {
            val byDay = parseRows(r.value) { it }.associateBy { it.group.take(10) }
            UsageWeekResult.Ready(UsageWeek(keys.map { byDay[it]?.requests ?: 0L }, keys.sumOf { byDay[it]?.costUsd ?: 0.0 }))
        }
        is ApiResult.HttpError -> if (r.status == 401) UsageWeekResult.SignedOut else UsageWeekResult.Unavailable
        else -> UsageWeekResult.Unavailable
    }
}

@Composable
internal fun rememberUsageExtras(): UsageExtras? {
    var extras by remember { mutableStateOf<UsageExtras?>(null) }
    LaunchedEffect(Unit) {
        suspend fun rows(group: String, name: (String) -> String) = (Net.get("me/usage/report?group_by=$group") as? ApiResult.Ok)?.let { parseRows(it.value, name) }.orEmpty()
        val models = rows("model") { it.substringAfter('/') }
        val clients = rows("client", ::clientName)
        val days = rows("day") { it }.sortedBy { it.group }.takeLast(7).map { it.costUsd }
        extras = UsageExtras(models, clients, days)
    }
    return extras
}

@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    Column(modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgPrimary).border(1.dp, c.borderStrong, RoundedCornerShape(16.dp)).padding(16.dp)) { content() }
}

@Composable
private fun Spark(days: List<Double>, height: androidx.compose.ui.unit.Dp, reduced: Boolean) {
    val c = AllternitTheme.colors
    val ink = c.textPrimary
    val reveal = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(reduced) { if (!reduced) reveal.animateTo(1f, tween(1000, 200, Ease)) }
    Canvas(Modifier.fillMaxWidth().height(height).semantics { contentDescription = "7-day spend" }) {
        if (days.size < 2) return@Canvas
        val max = days.max().coerceAtLeast(0.0001)
        val path = Path()
        days.forEachIndexed { i, v ->
            val x = size.width * i / (days.size - 1) * reveal.value
            val y = size.height - 4f - (v / max).toFloat() * (size.height - 8f)
            if (i == 0) path.moveTo(0f, y) else path.lineTo(x, y)
        }
        drawPath(path, ink, style = Stroke(1.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

/** A meter with ticks at 80% and 95%; the fill grows on enter. */
@Composable
private fun Meter(r: Double, reduced: Boolean) {
    val c = AllternitTheme.colors
    val grow = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(r, reduced) { if (!reduced) grow.animateTo(1f, tween(900, 150, Ease)) }
    Box(Modifier.fillMaxWidth().height(8.dp).clip(CircleShape).background(c.fillNeutral)) {
        Box(Modifier.fillMaxWidth((r.coerceIn(0.0, 1.0) * grow.value).toFloat()).height(8.dp).clip(CircleShape).background(tone(r, c.textPrimary)))
        androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth().height(8.dp)) {
            listOf(0.8f, 0.95f).forEach { p -> Box(Modifier.offset(x = maxWidth * p).width(1.dp).height(8.dp).background(c.borderStrong)) }
        }
    }
}

@Composable
private fun SegToggle(options: List<String>, value: String, onChange: (String) -> Unit) {
    val c = AllternitTheme.colors
    Row(Modifier.clip(CircleShape).background(c.fillNeutral).padding(2.dp)) {
        options.forEach { o ->
            val on = o == value
            Box(
                Modifier.clip(CircleShape).background(if (on) c.bgPrimary else Color.Transparent).testTag("usageSeg_$o")
                    .clickable(role = Role.Tab) { onChange(o) }.padding(horizontal = 12.dp, vertical = 5.dp),
            ) { Text(o, color = if (on) c.textPrimary else c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium) }
        }
    }
}

@Composable
private fun Breakdown(ex: UsageExtras?, reduced: Boolean, bar: Boolean = false) {
    val c = AllternitTheme.colors
    var tab by remember { mutableStateOf("Models") }
    val rows = (if (tab == "Models") ex?.models else ex?.runtimes).orEmpty()
    val total = rows.sumOf { it.costUsd }.coerceAtLeast(0.0001)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(if (bar) "Where it went · last 30 days" else "Last 30 days", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
            SegToggle(listOf("Models", "Runtimes"), tab) { tab = it }
        }
        if (ex != null && rows.isEmpty()) Text("Nothing in the last 30 days.", color = c.textSecondary, fontSize = 12.5.sp)
        if (bar && rows.isNotEmpty()) {
            val shades = listOf(c.textPrimary, c.textSecondary, c.textTertiary)
            Row(Modifier.fillMaxWidth().height(12.dp).clip(CircleShape), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                rows.take(3).forEachIndexed { i, r -> Box(Modifier.weight((r.costUsd / total).toFloat().coerceAtLeast(0.02f)).height(12.dp).background(shades[i])) }
            }
        }
        rows.take(if (bar) 3 else 6).forEachIndexed { i, r ->
            Column(Modifier.fillMaxWidth().padding(vertical = 2.dp)) {
                Row(verticalAlignment = Alignment.Bottom) {
                    Text(r.name.ifEmpty { "Other" }, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                    Text(usd(r.costUsd), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                }
                Text("${r.requests} requests · ${tok(r.promptTokens)} in · ${tok(r.completionTokens)} out", color = c.textTertiary, fontSize = 11.5.sp)
                if (!bar) Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(4.dp).clip(CircleShape).background(c.fillNeutral)) {
                    Box(Modifier.fillMaxWidth((r.costUsd / total).toFloat().coerceIn(0f, 1f)).height(4.dp).clip(CircleShape).background(c.textSecondary))
                }
            }
        }
        if (tab == "Runtimes") Text("Subscriptions (Claude Code, Codex) keep their own limits in Connections.", color = c.textSecondary, fontSize = 11.5.sp, modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(c.fillNeutral).padding(10.dp))
    }
}

/** Runs and Avg latency per window, only for what the backend sent (never faked). */
@Composable
private fun Telemetry(windows: List<UsageWindow>) {
    val c = AllternitTheme.colors
    val shown = windows.filter { it.runs != null || it.avgLatencyMs != null }
    if (shown.isEmpty()) return
    Column(Modifier.testTag("usageTelemetry"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Telemetry", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        shown.forEach { w ->
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(windowName(w), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                w.runs?.let { Column(Modifier.padding(start = 12.dp), horizontalAlignment = Alignment.End) { Text("Runs", color = c.textTertiary, fontSize = 11.sp); Text("$it", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) } }
                w.avgLatencyMs?.let { ms -> Column(Modifier.padding(start = 16.dp), horizontalAlignment = Alignment.End) { Text("Avg latency", color = c.textTertiary, fontSize = 11.sp); Text(if (ms >= 1000) String.format(Locale.US, "%.1f s", ms / 1000) else "${ms.toLong()} ms", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) } }
            }
        }
    }
}

@Composable
private fun HeadsUp(reply: UsageReply) {
    val c = AllternitTheme.colors
    val w = reply.windows.firstOrNull { it.id == "5h" } ?: return
    val r = ratio(w) ?: return
    if (r < 0.8) return
    val t = tone(r, c.textPrimary)
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(t.copy(alpha = 0.10f)).border(1.dp, t.copy(alpha = 0.3f), RoundedCornerShape(12.dp)).padding(12.dp).testTag("usage_pace"), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Column {
            Text("${(r * 100).toInt()}% of this session's limit used", color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
            paceLine(reply)?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp) }
        }
    }
}

/**
 * C-H usage card (meters first): credits and the 7-day sparkline, session / week / month meters with 80% and 95% ticks
 * and reset times, the model / runtime breakdown, and the telemetry the backend reports. Tapping it or Details opens the rings.
 */
@Composable
internal fun UsageHybridCard(reply: UsageReply, onAddCredits: (() -> Unit)?) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    val extras = rememberUsageExtras()
    var details by remember { mutableStateOf(false) }
    val credits = AccountPlan.credits
    val balance = credits?.balanceUsd ?: AccountPlan.usage?.credits
    val mtd = credits?.monthToDateUsageUsd
    Column(Modifier.fillMaxWidth().padding(horizontal = 6.dp).testTag("usageHybrid"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        RecordedYearButton()
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Your usage", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            AccountPlan.planName?.let { Text(it, color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(start = 8.dp)) }
            Box(Modifier.weight(1f))
            Row(
                Modifier.clip(CircleShape).background(c.fillNeutral).testTag("usageDetails").clickable(role = Role.Button) { details = true }.padding(horizontal = 12.dp, vertical = 5.dp),
            ) { Text("Details ›", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium) }
        }
        Column(Modifier.clickable(role = Role.Button, onClickLabel = "Open usage details") { details = true }, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            HeadsUp(reply)
            Card {
                Row(verticalAlignment = Alignment.Top) {
                    Column(Modifier.weight(1f)) {
                        Text("Credits left" + (AccountPlan.planName?.let { " · $it" } ?: ""), color = c.textTertiary, fontSize = 12.sp)
                        Text(balance?.let { usd(it) } ?: "—", color = c.textPrimary, fontSize = 28.sp, fontWeight = FontWeight.SemiBold)
                        mtd?.let { Text("${usd(it)} used this month", color = c.textSecondary, fontSize = 12.sp) }
                    }
                    onAddCredits?.let {
                        Box(Modifier.clip(RoundedCornerShape(8.dp)).background(c.textPrimary).testTag("usageAddCredits").clickable(role = Role.Button, onClick = it).padding(horizontal = 12.dp, vertical = 8.dp)) {
                            Text("Add credits", color = c.bgPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                }
                val days = extras?.days.orEmpty()
                if (days.size >= 2) Column(Modifier.padding(top = 12.dp)) {
                    Row { Text("Last 7 days", color = c.textTertiary, fontSize = 11.sp, modifier = Modifier.weight(1f)); Text(usd(days.sum()), color = c.textTertiary, fontSize = 11.sp) }
                    Spark(days, 36.dp, reduced)
                }
            }
            Card {
                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    reply.windows.forEach { w ->
                        val r = ratio(w)
                        Column(Modifier.testTag("usage_window_${w.id}")) {
                            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(windowName(w).let { if (w.id == "5h") "This session" else it }, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text(sub(w.id), color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.weight(1f))
                                Text(r?.let { "${(it * 100).toInt()}%" } ?: usd(w.usedUsd), color = tone(r ?: 0.0, c.textPrimary), fontSize = 13.sp)
                            }
                            if (r != null) Box(Modifier.padding(vertical = 6.dp)) { Meter(r, reduced) }
                            Row {
                                Text(if (w.limitUsd != null) "${usd(w.usedUsd)} of ${usd(w.limitUsd)}" else "${usd(w.usedUsd)} used", color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.weight(1f))
                                resetPhrase(w.resetsAt)?.let { Text("Resets $it", color = c.textTertiary, fontSize = 11.5.sp) }
                            }
                        }
                    }
                    Text("Heads-up at 80%. Tasks wrap up at 95%.", color = c.textTertiary, fontSize = 11.5.sp)
                }
            }
            Card { Breakdown(extras, reduced) }
            if (reply.windows.any { it.runs != null || it.avgLatencyMs != null }) Card { Telemetry(reply.windows) }
        }
    }
    if (details) UsageRingsSheet(reply, extras, onDismiss = { details = false })
}

/** C2's three rings (5h / week / month around the balance), where it went, the 7-day line and telemetry. */
@Composable
private fun UsageRingsSheet(reply: UsageReply, extras: UsageExtras?, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    val balance = AccountPlan.credits?.balanceUsd ?: AccountPlan.usage?.credits
    val grow = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(reduced) { if (!reduced) grow.animateTo(1f, tween(900, 150, Ease)) }
    val rings = reply.windows.take(3)
    LibrarySheet("Usage details", "usageDetailsSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("✕", testTag = "usageDetailsClose", onClick = onDismiss)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Limits, where it went, telemetry", color = c.textTertiary, fontSize = 12.sp)
            HeadsUp(reply)
            Card {
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    Box(Modifier.size(180.dp), contentAlignment = Alignment.Center) {
                        Canvas(Modifier.size(180.dp).semantics { contentDescription = "Usage rings" }) {
                            val unit = size.width / 128f
                            listOf(52f, 40f, 28f).forEachIndexed { i, rad ->
                                val w = rings.getOrNull(i) ?: return@forEachIndexed
                                val p = ((ratio(w) ?: 0.0).coerceIn(0.0, 1.0) * grow.value).toFloat()
                                val tl = Offset(size.width / 2 - rad * unit, size.height / 2 - rad * unit)
                                val sz = Size(rad * 2 * unit, rad * 2 * unit)
                                drawArc(c.fillNeutral, 0f, 360f, false, tl, sz, style = Stroke(9 * unit))
                                drawArc(tone(ratio(w) ?: 0.0, c.textPrimary), -90f, 360f * p, false, tl, sz, style = Stroke(9 * unit, cap = StrokeCap.Round))
                            }
                        }
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(balance?.let { usd(it) } ?: "—", color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                            Text("credits left", color = c.textTertiary, fontSize = 10.sp)
                        }
                    }
                    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        rings.forEach { w ->
                            val r = ratio(w)
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                Box(Modifier.size(10.dp).clip(CircleShape).background(tone(r ?: 0.0, c.textPrimary)))
                                Column(Modifier.weight(1f)) {
                                    Row { Text(if (w.id == "5h") "This session" else windowName(w), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f)); Text(r?.let { "${(it * 100).toInt()}%" } ?: "", color = c.textPrimary, fontSize = 13.sp) }
                                    Text((if (w.limitUsd != null) "${usd(w.usedUsd)} of ${usd(w.limitUsd)}" else usd(w.usedUsd)) + (resetPhrase(w.resetsAt)?.let { " · Resets $it" } ?: ""), color = c.textTertiary, fontSize = 11.5.sp)
                                }
                            }
                        }
                    }
                }
            }
            Card {
                Breakdown(extras, reduced, bar = true)
                val days = extras?.days.orEmpty()
                if (days.size >= 2) Row(Modifier.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text("7 days", color = c.textTertiary, fontSize = 11.5.sp)
                    Box(Modifier.weight(1f)) { Spark(days, 28.dp, reduced) }
                }
            }
            if (reply.windows.any { it.runs != null || it.avgLatencyMs != null }) Card { Telemetry(reply.windows) }
        }
    }
}

/** The usage card as a sheet, for Code mode's composer meter (replaces the old Code usage page entry). Loads `me/usage` itself. */
@Composable
fun UsageHybridSheet(onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    var reply by remember { mutableStateOf<UsageReply?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        AccountPlan.load()
        when (val r = Net.get("me/usage")) { is ApiResult.Ok -> reply = parseUsage(r.value); else -> failed = true }
    }
    LibrarySheet("Usage", "codeUsageSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("✕", testTag = "codeUsageClose", onClick = onDismiss)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp).testTag("codeUsageHybrid")) {
            val r = reply
            when {
                r != null && r.windows.isNotEmpty() -> UsageHybridCard(r, onAddCredits = null)
                failed -> Text("Couldn't load your usage.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(16.dp))
                r != null -> Text("Usage shows here once your account uses Allternit Cloud.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(16.dp))
                else -> Text("Loading usage…", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(16.dp))
            }
        }
    }
}

private data class RecordedDay(val day: String, val calls: Long, val tokens: Long)

@Composable
private fun RecordedYearButton() {
    var show by remember { mutableStateOf(false) }
    androidx.compose.material3.TextButton(onClick = { show = true }) { Text("Year in review") }
    if (show) androidx.compose.ui.window.Dialog(onDismissRequest = { show = false }) {
        val current = remember { java.util.Calendar.getInstance(java.util.TimeZone.getTimeZone("UTC")).get(java.util.Calendar.YEAR) }
        var year by remember { mutableStateOf(current) }
        var attempt by remember { mutableStateOf(0) }
        var days by remember(year, attempt) { mutableStateOf<List<RecordedDay>?>(null) }
        var error by remember(year, attempt) { mutableStateOf<String?>(null) }
        LaunchedEffect(year, attempt) {
            val me = ((Net.get("me") as? ApiResult.Ok)?.value as? JsonObject)?.get("user") as? JsonObject
            val org = me.str("organization_id")
            val user = me.str("id")
            if (org.isNullOrBlank() || user.isNullOrBlank()) {
                error = "Check your sign-in, workspace and connection."
                return@LaunchedEffect
            }
            val response = (Net.get("usage/year?year=$year") as? ApiResult.Ok)?.value as? JsonObject
            if (response == null || response.str("organization_id") != org ||
                response.str("user_id") != user || response.str("year") != year.toString() ||
                response["days"] !is kotlinx.serialization.json.JsonArray) {
                error = "Activity unavailable. Check your workspace and connection."
                return@LaunchedEffect
            }
            val rows = response.listUnder("days")
            val result = rows.mapNotNull { row ->
                RecordedDay(row.str("day") ?: return@mapNotNull null,
                    row.str("calls")?.toLongOrNull() ?: return@mapNotNull null,
                    row.str("tokens")?.toLongOrNull() ?: return@mapNotNull null)
            }
            if (result.size != rows.size) error = "Activity unavailable."
            else if (result.isEmpty()) error = "No recorded activity for this year."
            else days = result
        }
        val paper = Color(0xFFF0EEE6)
        Column(Modifier.fillMaxWidth().background(Color(0xFF141413), RoundedCornerShape(24.dp))
            .verticalScroll(rememberScrollState()).padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("A://TERNIT", color = paper, fontWeight = FontWeight.Bold)
            Text("Your year in this workspace · UTC", color = paper)
            Row {
                for (n in listOf(current, current - 1)) {
                    androidx.compose.material3.TextButton(onClick = { year = n }) {
                        Text(n.toString(), color = if (n == year) Color(0xFFD97757) else paper)
                    }
                }
            }
            val records = days
            if (records != null) {
                val slides = listOf(
                    Triple(R.drawable.recap_goldie, "Year in review", year.toString()),
                    Triple(R.drawable.recap_modem, "Active days", records.size.toString()),
                    Triple(R.drawable.recap_rimraf, "Input + output tokens", records.sumOf { it.tokens }.toString()),
                    Triple(R.drawable.recap_spicy, "Busiest day", records.maxBy { it.calls }.day),
                    Triple(R.drawable.recap_yessir, "Recorded calls", records.sumOf { it.calls }.toString())
                )
                var index by remember(year) { mutableStateOf(0) }
                val slide = slides[index]
                androidx.compose.foundation.Image(androidx.compose.ui.res.painterResource(slide.first), null, Modifier.size(168.dp))
                Text(slide.second, color = paper)
                Text(slide.third, color = paper, fontSize = 32.sp, fontWeight = FontWeight.Bold)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (index > 0) androidx.compose.material3.TextButton(onClick = { index-- }) { Text("Back", color = paper) }
                    Text("${index + 1} / 5", color = paper)
                    if (index < 4) androidx.compose.material3.TextButton(onClick = { index++ }) { Text("Next", color = paper) }
                }
            } else {
                Text(error ?: "Loading activity…", color = paper)
                if (error != null) androidx.compose.material3.TextButton(onClick = { attempt++ }) { Text("Retry", color = paper) }
            }
            androidx.compose.material3.TextButton(onClick = { show = false }) { Text("Done", color = paper) }
        }
    }
}
