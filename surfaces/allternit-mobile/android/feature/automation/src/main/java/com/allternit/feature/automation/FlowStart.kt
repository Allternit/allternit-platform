package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TimeInput
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.RoutineRule
import com.allternit.feature.bots.RoutineScheduleEditor
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.time.Instant
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import com.allternit.core.design.R as DesignR

private val START_KINDS = listOf(
    Triple("time", "On a time", DesignR.drawable.ph_clock), Triple("event", "On an event", DesignR.drawable.ph_lightning), Triple("ask", "When you ask", DesignR.drawable.ph_hand_tap),
)
private val SOURCES = listOf("allternit" to "Allternit", "app" to "Another app", "iphone" to "Your iPhone", "github" to "GitHub", "webhook" to "Webhook")

/** What starts it: three tiles, then what the picked one needs. */
@Composable
internal fun StartEditor(start: JsonObject?, choices: FlowChoices, onChange: (JsonObject) -> Unit) {
    val c = AllternitTheme.colors
    val kind = start.str("kind")
    /** What each kind held, so looking at another one loses nothing. */
    val held = remember { HashMap<String, JsonObject>() }
    fun pick(k: String) {
        if (k == kind) return
        if (kind != null && start != null) held[kind] = start
        onChange(held[k] ?: when (k) {
            "time" -> FlowEdit.timeStart("cron", CronWords.DEFAULT_CRON, tz())
            "event" -> buildJsonObject { put("kind", "event"); put("source", "allternit"); put("event", "") }
            else -> buildJsonObject { put("kind", "ask") }
        })
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            START_KINDS.forEach { (k, label, icon) ->
                val on = k == kind
                val shape = RoundedCornerShape(14.dp)
                Column(
                    Modifier.weight(1f).heightIn(min = 76.dp).clip(shape).background(if (on) c.fillNeutral else c.bgPrimary).border(if (on) 2.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle, shape)
                        .testTag("automationStart_$k").selectable(selected = on, role = Role.RadioButton) { pick(k) }.padding(8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
                ) {
                    Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
                    Text(label, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center)
                }
            }
        }
        when (kind) {
            "time" -> TimeStart(start, onChange)
            "event" -> EventStart(start ?: JsonObject(emptyMap()), choices, onChange)
            "ask" -> {
                Text("Tap Run now, or say it to Gizzi.", color = c.textSecondary, fontSize = 13.sp)
                LibraryField("Words that start it", start.str("phrase").orEmpty(), "Optional", "automationStartPhrase") { v ->
                    onChange((start ?: JsonObject(emptyMap())).let { if (v.isBlank()) it.without("phrase") else it.with("phrase" to js(v.take(80))) })
                }
            }
            null -> Unit
            // A start this app was not told about stays as it is until another one is picked.
            else -> Text(UPDATE_TO_SEE, color = c.textSecondary, fontSize = 13.sp)
        }
    }
}

@Composable
private fun TimeStart(start: JsonObject?, onChange: (JsonObject) -> Unit) {
    val c = AllternitTheme.colors
    val s = start.child("schedule")
    val type = s.str("type") ?: "cron"
    val expression = s.str("expression").orEmpty()
    val zone = s.str("timezone") ?: tz()
    var repeats by remember { mutableStateOf(false) }
    var once by remember { mutableStateOf(false) }
    fun setTime(t: String, x: String, z: String = zone) = onChange((start ?: JsonObject(emptyMap())).with("schedule" to (s ?: JsonObject(emptyMap())).with("type" to js(t), "expression" to js(x), "timezone" to js(z))))
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(start = 14.dp, end = 4.dp, top = 6.dp, bottom = 6.dp)) {
        Text(scheduleWords(type, expression), color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 6.dp).testTag("automationSchedule"))
        if (zone != tz()) Text("In $zone time", color = c.textSecondary, fontSize = 13.sp)
        Row {
            ActionLink("Change when it repeats", "automationScheduleRepeat") { repeats = true }
            ActionLink("Just once", "automationScheduleOnce") { once = true }
        }
    }
    if (repeats) RoutineScheduleEditor(
        title = "When it runs", initial = RoutineRule.fromCron(expression.takeIf { type == "cron" }.orEmpty()) ?: RoutineRule(RoutineRule.Repeat.Daily, 9 * 60, days = RoutineRule.ALL_DAYS),
        saving = false, error = null, onCancel = { repeats = false }, onSave = { rule -> setTime("cron", rule.cron); repeats = false },
    )
    if (once) OnceSheet(onCancel = { once = false }) { at -> setTime("once", at, tz()); once = false }
}

/** One date and one time, written with this phone's offset. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OnceSheet(onCancel: () -> Unit, onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    val date = rememberDatePickerState()
    val time = rememberTimePickerState(initialHour = 9, initialMinute = 0, is24Hour = false)
    // The picker gives the day as midnight UTC.
    val at = date.selectedDateMillis?.let { Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate().atTime(LocalTime.of(time.hour, time.minute)).atZone(ZoneId.systemDefault()) }
    val ok = at != null && at.toInstant().isAfter(Instant.now())
    LibrarySheet(
        title = "Just once", testTag = "automationOnce", onDismiss = onCancel,
        leading = LibrarySheetAction("Cancel", testTag = "automationOnceCancel", onClick = onCancel),
        trailing = LibrarySheetAction("Save", enabled = ok, bold = true, testTag = "automationOnceSave") { if (at != null) onPick(at.toOffsetDateTime().withSecond(0).withNano(0).format(java.time.format.DateTimeFormatter.ISO_OFFSET_DATE_TIME)) },
    ) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            DatePicker(
                date, title = null, headline = null, showModeToggle = false,
                colors = DatePickerDefaults.colors(containerColor = c.bgPrimary, selectedDayContainerColor = c.textPrimary, selectedDayContentColor = c.bgPrimary, todayContentColor = c.textPrimary, todayDateBorderColor = c.textPrimary),
            )
            TimeInput(time)
            if (at != null && !ok) Text("That time has passed.", color = c.textSecondary, fontSize = 13.sp)
        }
    }
}

@Composable
private fun EventStart(start: JsonObject, choices: FlowChoices, onChange: (JsonObject) -> Unit) {
    val c = AllternitTheme.colors
    val source = start.str("source").orEmpty()
    val event = start.str("event").orEmpty()
    fun set(key: String, v: String) = onChange(if (v.isBlank() && key != "event" && key != "repo" && key != "connectorId") start.without(key) else start.with(key to js(v)))
    PillRow(SOURCES, SOURCES.firstOrNull { it.first == source } ?: ("" to ""), { it.second }, { "automationSource_" + it.first }) { (s, _) ->
        if (s != source) onChange(buildJsonObject { put("kind", "event"); put("source", s); if (s != "webhook") put("event", "") })
    }
    when (source) {
        "allternit" -> {
            MenuField("What happens", ALLTERNIT_EVENTS.filter { it.first !in SILENT_EVENTS || it.first == event }, event.ifBlank { null }, "automationEvent") { set("event", it) }
            if (event in SILENT_EVENTS) Text("Your computer doesn't report this yet, so it won't start by itself. Pick another start, or tap Run now.", color = c.textSecondary, fontSize = 13.sp)
        }
        "iphone" -> {
            MenuField("What happens", IPHONE_EVENTS, event.ifBlank { null }, "automationEvent") { set("event", it) }
            LibraryField("Which one", start.str("detail").orEmpty(), "Like Home, or 7 AM (optional)", "automationEventDetail") { set("detail", it.take(80)) }
            Text("Set this up once on your iPhone: in Shortcuts, make an automation for it and add the action \"Run a Task or Workflow\". Then pick this one. It starts only while this is on.", color = c.textSecondary, fontSize = 13.sp)
        }
        "github" -> {
            LibraryField("Repository", start.str("repo").orEmpty(), "owner/name", "automationEventRepo") { set("repo", it.trim()) }
            MenuField("What happens", GITHUB_EVENTS, event.ifBlank { null }, "automationEvent") { set("event", it) }
            LibraryField("Only with this label", start.str("label").orEmpty(), "Any (optional)", "automationEventLabel") { set("label", it) }
        }
        "app" -> {
            MenuField("App", choices.apps.map { it.id to it.name }, start.str("connectorId")?.ifBlank { null }, "automationEventApp", if (choices.apps.isEmpty()) "Connect an app first" else "Pick an app") { set("connectorId", it) }
            LibraryField("What happens", event, "The event's name in that app", "automationEvent") { set("event", it.trim()) }
            Text("Events from this app must be on, under Settings, MCP servers, Events.", color = c.textSecondary, fontSize = 13.sp)
        }
        "webhook" -> Text("Another service calls an address to start it.", color = c.textSecondary, fontSize = 13.sp)
        "" -> Unit
        else -> Text(UPDATE_TO_SEE, color = c.textSecondary, fontSize = 13.sp)
    }
}
