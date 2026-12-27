package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.str
import com.allternit.core.design.R as DesignR

/** Parts the Automation Tasks screens share. */

/** What starts it: a clock, a bolt, GitHub, the iPhone, or a hand. */
internal fun startIcon(t: AutoTask): Int = when (t.type) {
    TaskType.Goal -> DesignR.drawable.ph_target
    TaskType.Loop -> DesignR.drawable.ph_repeat
    TaskType.Heartbeat -> DesignR.drawable.ph_heartbeat
    else -> {
        val s = t.item?.start
        when (s.str("kind")) {
            "event" -> when (s.str("source")) {
                "iphone" -> DesignR.drawable.ph_device_mobile
                "github" -> DesignR.drawable.ph_git_branch
                "webhook" -> DesignR.drawable.ph_webhooks_logo
                "app" -> DesignR.drawable.ph_plugs_connected
                else -> DesignR.drawable.ph_lightning
            }
            "ask" -> DesignR.drawable.ph_hand_tap
            else -> DesignR.drawable.ph_clock
        }
    }
}

@Composable
internal fun IconTile(icon: Int, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Box(modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
    }
}

/** A small coloured word. With [onClick] it is a button that opens what it speaks of. */
@Composable
internal fun StateTag(text: String, color: Color, testTag: String, onClick: (() -> Unit)? = null) {
    Box(
        Modifier.heightIn(min = if (onClick != null) 44.dp else 24.dp).testTag(testTag).then(if (onClick != null) Modifier.clickable(role = Role.Button, onClickLabel = "Open the run", onClick = onClick) else Modifier),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = color, fontSize = 12.sp, fontWeight = FontWeight.Medium, modifier = Modifier.clip(CircleShape).background(color.copy(alpha = 0.14f)).padding(horizontal = 10.dp, vertical = 4.dp))
    }
}

/** One task in the list: what starts it, its name, and either what it is doing now or its switch. */
@Composable
internal fun TaskRow(t: AutoTask, onOpen: () -> Unit, onOpenRun: (() -> Unit)? = null, onToggle: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).clip(RoundedCornerShape(12.dp)).testTag("automationTask_${t.id}")
            .clickable(role = Role.Button, onClickLabel = "Open ${displayName(t.name)}", onClick = onOpen).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        IconTile(startIcon(t))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(displayName(t.name), color = if (t.isActive || t.type == TaskType.Goal) c.textPrimary else c.textSecondary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val line = if (t.type == TaskType.Goal) listOfNotNull("Goal", "${(t.progress ?: 0.0).toInt()}%", t.targetDate?.let { "due $it" }).joinToString(" · ") else t.startsWords
            if (line.isNotBlank()) Text(line, color = c.textSecondary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        when {
            t.type == TaskType.Goal -> Unit
            t.state in setOf("needs_you", "running", "waiting") -> StateTag(runStateWords(t.state), stateColor(t.state), "automationState_${t.id}", onOpenRun)
            onToggle != null -> AutoSwitch(t.isActive, "${t.name} on or off", "automationToggle_${t.id}") { onToggle() }
        }
    }
}

/** A labelled choice: the button shows what is picked and its menu opens from it. */
@Composable
internal fun MenuField(label: String, options: List<Pair<String, String>>, picked: String?, testTag: String, placeholder: String = "Pick one", onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(12.dp)
    val shown = options.firstOrNull { it.first == picked }?.second ?: picked?.takeIf { it.isNotBlank() }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label.isNotEmpty()) FieldLabel(label)
        Box {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).border(1.dp, c.borderSubtle, shape).testTag(testTag)
                    .clickable(role = Role.DropdownList, onClickLabel = "Change $label") { open = true }
                    .semantics(mergeDescendants = true) { contentDescription = label.ifEmpty { placeholder }; stateDescription = shown ?: placeholder }.padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(shown ?: placeholder, color = if (shown == null) c.textTertiary else c.textPrimary, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(vertical = 10.dp))
                Icon(painterResource(DesignR.drawable.ph_caret_down), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
            }
            DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
                if (options.isEmpty()) Text("Nothing to pick yet", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp))
                options.forEach { (id, name) ->
                    DropdownMenuItem(
                        text = { Text(name, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.widthIn(max = 280.dp)) },
                        onClick = { open = false; onPick(id) },
                        trailingIcon = if (id == picked) ({ Icon(painterResource(DesignR.drawable.ph_check), "Picked", tint = c.textPrimary, modifier = Modifier.size(16.dp)) }) else null,
                    )
                }
            }
        }
    }
}

@Composable
internal fun FieldLabel(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
}

/** What went wrong or what to know, read out when it appears. */
@Composable
internal fun NoticeLine(text: String, modifier: Modifier = Modifier, error: Boolean = true, action: String? = null, onAction: () -> Unit = {}) {
    val c = AllternitTheme.colors
    Row(
        modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(start = 14.dp, end = 8.dp, top = 8.dp, bottom = 8.dp).testTag("automationNotice"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(text, color = if (error) AllternitStatic.StatusError else c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite })
        if (action != null) Text(action, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clip(RoundedCornerShape(10.dp)).clickable(role = Role.Button, onClick = onAction).heightIn(min = 44.dp).padding(horizontal = 10.dp, vertical = 12.dp))
    }
}

/** The two buttons at the foot of a sheet: outlined and filled, ink on paper in both themes. */
@Composable
internal fun RowScope.FootButton(label: String, testTag: String, filled: Boolean, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).background(if (filled) c.textPrimary.copy(alpha = if (enabled) 1f else 0.3f) else c.fillNeutral)
            .testTag(testTag).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 12.dp, vertical = 12.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = if (filled) c.bgPrimary else if (enabled) c.textPrimary else c.textTertiary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center) }
}

/** The disclosure before a plan runs tasks by itself (contract section 7, word for word). */
@Composable
internal fun PlanDisclosure(plan: PlanBrain, busy: Boolean, error: String?, onAccept: () -> Unit, onCloud: () -> Unit, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    LibrarySheet(title = "Run this on your ${plan.plan}?", testTag = "automationPlanDisclosure", onDismiss = onDismiss) {
        Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            listOf(
                "Allternit sets up the task. Your ${plan.plan} runs it, on your computer.",
                "Every run counts toward your plan's limits.",
                "${plan.company} has its own rules for automatic use. It can limit or close your account. That risk is yours.",
            ).forEach { Text(it, color = c.textPrimary, fontSize = 15.sp) }
            error?.let { NoticeLine(it) }
            Row { FootButton(if (busy) "Saving…" else "I understand, use my plan", "automationPlanAccept", filled = true, enabled = !busy, onClick = onAccept) }
            Row { FootButton("Use Allternit Cloud", "automationPlanCloud", filled = false, enabled = !busy, onClick = onCloud) }
        }
    }
}

/** A plain question with a yes and a way back. */
@Composable
internal fun AskSheet(title: String, line: String, yes: String, testTag: String, onNo: () -> Unit, onYes: () -> Unit, extra: @Composable ColumnScope.() -> Unit = {}) {
    LibrarySheet(title = title, testTag = testTag, onDismiss = onNo) {
        Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            if (line.isNotBlank()) Text(line, color = AllternitTheme.colors.textSecondary, fontSize = 15.sp)
            extra()
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                FootButton("Cancel", testTag + "No", filled = false, onClick = onNo)
                FootButton(yes, testTag + "Yes", filled = true, onClick = onYes)
            }
        }
    }
}
