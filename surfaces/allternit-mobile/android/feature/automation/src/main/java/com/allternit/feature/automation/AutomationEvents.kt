package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitColors
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.EventTask
import com.allternit.feature.artifacts.EventTaskKind
import com.allternit.feature.artifacts.EventsOverview
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.parseEventWebhooks
import com.allternit.feature.artifacts.parseEventsOverview

/**
 * Automation Tasks > Events (MCP Events C10 + C14, step 4.12; web ai #1647). Event rules, watches and webhooks as task rows, each with
 * a trigger chip (bolt icon + "App event", "Allternit event" or "Webhook"; routines keep their clock). Graph starts each at a trigger
 * node, Calendar lists them under "When something happens" (no clock time). Editing stays in Settings, MCP servers, Events.
 */
internal suspend fun loadEventsOverview(): EventsOverview? {
    val r = LibraryNet.get("mcp/events/overview") as? ApiResult.Ok ?: return null
    var o = parseEventsOverview(r.value)
    // Until the overview serves webhooks (step 4.14), read the same rows from their own route.
    if (o.webhooks.isEmpty()) (LibraryNet.get("mcp/events/webhooks") as? ApiResult.Ok)?.let { o = o.copy(webhooks = parseEventWebhooks(it.value)) }
    return o
}

@Composable
internal fun TriggerChip(task: EventTask) {
    val c = AllternitTheme.colors
    Row(
        Modifier.clip(RoundedCornerShape(50)).background(c.bgPrimary).padding(horizontal = 8.dp, vertical = 3.dp).testTag("automationTriggerChip"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_lightning_fill), null, tint = c.textSecondary, modifier = Modifier.size(11.dp))
        Text(task.trigger.label, color = c.textSecondary, fontSize = 11.sp)
    }
}

@Composable
internal fun AutomationEventRows(items: List<EventTask>, view: RoutinesView, botName: (String?) -> String?, onOpen: (EventTask) -> Unit = {}) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 5.dp).testTag("automationEvents"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (view == RoutinesView.Calendar) {
            Text("When something happens", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Text("These have no clock time, so they sit here beside the days.", color = c.textTertiary, fontSize = 12.sp)
        }
        items.forEach { x ->
            if (view == RoutinesView.Graph) {
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClickLabel = openLabel(x)) { onOpen(x) }.padding(10.dp).testTag("automationTriggerNode"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(painterResource(DesignR.drawable.ph_lightning_fill), null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
                    Text(x.title, color = c.textPrimary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    Text("→ ${botName(x.botId) ?: "Bot"}", color = c.textSecondary, fontSize = 13.sp, maxLines = 1)
                    TriggerChip(x)
                }
            } else {
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClickLabel = openLabel(x)) { onOpen(x) }.padding(14.dp).testTag("automationEvent_${x.key}"), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    TriggerChip(x)
                    Text(x.title, color = if (x.paused) c.textTertiary else c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(x.sub + if (x.paused) " · Paused" else "", color = if (x.paused) warnColor(c) else c.textSecondary, fontSize = 12.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

/** What a tap on the row does, as the screen reader says it (web AutomationEvents openItem). */
private fun openLabel(x: EventTask) = when {
    x.kind == EventTaskKind.Watch && !x.sessionId.isNullOrEmpty() -> "Open chat for ${x.title}"
    x.kind == EventTaskKind.Webhook -> "Open webhooks for ${x.title}"
    else -> "Open events for ${x.title}"
}

/** Web openItem: a watch with a chat opens it; a webhook opens the Webhooks page; every other row (and a watch with no chat) opens the Events list. */
internal fun openEventRow(host: AutomationHost, x: EventTask) {
    val sid = x.sessionId
    when {
        x.kind == EventTaskKind.Watch && !sid.isNullOrEmpty() -> host.openChat(sid)
        x.kind == EventTaskKind.Webhook -> host.openWebhooks()
        else -> host.openEvents()
    }
}

/** Warnings: #B45309 on light, #FBBF24 on dark. */
private fun warnColor(c: com.allternit.core.design.AllternitColorScheme) = if (c == com.allternit.core.design.AllternitColors.Dark) androidx.compose.ui.graphics.Color(0xFFFBBF24) else androidx.compose.ui.graphics.Color(0xFFB45309)
