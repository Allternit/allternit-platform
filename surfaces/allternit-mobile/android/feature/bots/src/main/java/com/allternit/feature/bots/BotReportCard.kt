package com.allternit.feature.bots

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.long
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** One row of `items` in GET bots/:id/report-card. [state] is open, merged or closed. */
data class ReportCardItem(val repo: String, val number: Long, val url: String, val state: String)

/** GET bots/:id/report-card?days=30. Never carries "time spent reviewing" (decision D2): only time to decision and review rounds. */
data class ReportCardData(
    val windowDays: Int, val opened: Int, val merged: Int, val closedUnmerged: Int, val open: Int,
    val medianHoursToDecision: Double?, val reviewRounds: Double?, val runsCompleted: Int, val runsFailed: Int,
    val items: List<ReportCardItem>,
) {
    companion object {
        fun parse(j: JsonElement): ReportCardData {
            val o = j as? JsonObject ?: JsonObject(emptyMap())
            val prs = o.child("prs"); val runs = o.child("runs")
            fun n(x: JsonObject?, k: String) = x.num(k)?.toInt() ?: 0
            return ReportCardData(
                windowDays = o.num("windowDays")?.toInt() ?: 30,
                opened = n(prs, "opened"), merged = n(prs, "merged"), closedUnmerged = n(prs, "closedUnmerged"), open = n(prs, "open"),
                medianHoursToDecision = o.num("medianHoursToDecision"), reviewRounds = o.num("reviewRounds"),
                runsCompleted = n(runs, "completed"), runsFailed = n(runs, "failed"),
                items = o.list("items").mapNotNull { i ->
                    val url = i.str("url") ?: return@mapNotNull null
                    ReportCardItem(i.str("repo").orEmpty(), i.long("number") ?: 0, url, i.str("state") ?: "open")
                },
            )
        }
    }
}

internal object ReportCard {
    /** Same wording as the web card. */
    fun decisionTime(hours: Double?): String = when {
        hours == null || hours.isNaN() || hours.isInfinite() -> "No decisions yet"
        hours < 1 -> "under an hour"
        hours < 48 -> "about ${Math.round(hours)} h"
        else -> "about ${Math.round(hours / 24)} days"
    }

    fun reviewRounds(v: Double?): String =
        if (v == null) "None yet" else "${(Math.round(v * 10) / 10.0).toString().removeSuffix(".0")} on average"

    fun stateLabel(state: String): String = when (state) { "merged" -> "Merged"; "closed" -> "Closed"; else -> "Open" }

    /** A bot "can open PRs" when a connector id, allowed tool or tool names GitHub. */
    fun canOpenPrs(bot: BotRecord): Boolean {
        val keys = listOf("mcp_connector_ids", "mcpConnectorIds", "allowed_tools", "allowedTools", "tools")
        return listOf(bot.raw, bot.config).any { src ->
            keys.any { k -> ((src[k] as? JsonArray).orEmpty()).any { e -> ((e as? JsonPrimitive)?.contentOrNull ?: e.toString()).contains("github", ignoreCase = true) } }
        }
    }

    /** Show only if the bot can open PRs or already opened one. Null data (loading, error) follows [canOpen]. */
    fun visible(canOpen: Boolean, data: ReportCardData?): Boolean = canOpen || (data?.opened ?: 0) > 0
}

private sealed interface ReportLoad {
    data object Loading : ReportLoad
    data object Hidden : ReportLoad
    data class Error(val message: String) : ReportLoad
    data class Ready(val data: ReportCardData) : ReportLoad
}

/** "Report card · last 30 days" section on the bot page. Hidden on 404 or when the bot never opens PRs. */
@Composable
internal fun BotReportCardSection(bot: BotRecord, days: Int = 30) {
    val c = AllternitTheme.colors
    val uri = LocalUriHandler.current
    var state by remember { mutableStateOf<ReportLoad>(ReportLoad.Loading) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(bot.id, attempt) {
        state = ReportLoad.Loading
        state = when (val r = BotsApi.reportCard(bot.id, days)) {
            is BotsResult.Ok -> ReportLoad.Ready(r.value)
            is BotsResult.Failed -> if (r.status == 404) ReportLoad.Hidden else ReportLoad.Error(r.message)
        }
    }
    val s = state
    if (s is ReportLoad.Hidden) return
    if (s is ReportLoad.Ready && !ReportCard.visible(ReportCard.canOpenPrs(bot), s.data)) return
    if (s !is ReportLoad.Ready && !ReportCard.canOpenPrs(bot)) return
    Column(Modifier.padding(horizontal = 16.dp).testTag("botReportCard"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader("Report card · last $days days")
        when (s) {
            is ReportLoad.Loading -> Text("Loading…", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.testTag("botReportCardLoading"))
            is ReportLoad.Error -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.testTag("botReportCardError")) {
                Text("Could not load the report card.", color = c.textSecondary, fontSize = 13.sp)
                Text("Retry", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.clickable { attempt++ }.testTag("botReportCardRetry"))
            }
            is ReportLoad.Ready -> if (s.data.opened == 0) {
                Text("No pull requests yet. Bots that open PRs show their numbers here.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("botReportCardEmpty"))
            } else {
                val d = s.data
                listOf(
                    listOf("PRs opened" to "${d.opened}", "Merged" to "${d.merged}"),
                    listOf("Closed without merge" to "${d.closedUnmerged}", "Still open" to "${d.open}"),
                    listOf("Time to decision" to ReportCard.decisionTime(d.medianHoursToDecision), "Review rounds" to ReportCard.reviewRounds(d.reviewRounds)),
                    listOf("Routine runs" to "${d.runsCompleted} completed, ${d.runsFailed} failed"),
                ).forEach { rowStats ->
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        rowStats.forEach { (label, value) ->
                            Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(10.dp)) {
                                Text(label, color = c.textTertiary, fontSize = 11.sp)
                                Text(value, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                            }
                        }
                    }
                }
                d.items.take(5).forEach { pr ->
                    Row(
                        Modifier.fillMaxWidth().height(40.dp).clickable { runCatching { uri.openUri(pr.url) } }.testTag("botReportCardPr${pr.number}"),
                        horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                    ) {
                        Text("${pr.repo} #${pr.number}", color = c.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text(ReportCard.stateLabel(pr.state), color = c.textSecondary, fontSize = 11.5.sp, fontWeight = FontWeight.Medium,
                            modifier = Modifier.padding(start = 8.dp).clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 2.dp))
                    }
                }
            }
            is ReportLoad.Hidden -> Unit
        }
    }
}
