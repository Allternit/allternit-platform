package com.allternit.feature.artifacts

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val FEW_FIELDS = 3

/** Readable red text on both themes; the plain status red is too light on white. */
@Composable
private fun reachRed(): Color = lerp(AllternitStatic.StatusError, AllternitTheme.colors.textPrimary, 0.35f)

/**
 * "Who can reach this" (web `WhoCanReach.tsx`): the people, the rules and the data of one app, in one column. Red only
 * where anyone can reach something with no sign-in. Owner only. Every rule shown is the server's last answer.
 */
@Composable
internal fun WhoCanReachSheet(artifactId: String, name: String, onDismiss: () -> Unit) {
    LibrarySheet(
        "Who can reach this", "whoCanReach", onDismiss = onDismiss,
        leading = LibrarySheetAction("Close", testTag = "whoCanReachClose", onClick = onDismiss),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(top = 8.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) { WhoCanReach(artifactId, name) }
    }
}

@Composable
private fun WhoCanReach(artifactId: String, name: String) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var access by remember(artifactId) { mutableStateOf<DataAccess?>(null) }
    var checkedAt by remember(artifactId) { mutableStateOf<Date?>(null) }
    var error by remember(artifactId) { mutableStateOf<String?>(null) }
    var saving by remember(artifactId) { mutableStateOf(false) }
    var attempt by remember(artifactId) { mutableIntStateOf(0) }

    LaunchedEffect(artifactId, attempt) {
        access = null
        error = null
        when (val r = ArtifactsV2Client.dataAccess(artifactId)) {
            is ApiResult.Ok -> { access = r.value; checkedAt = Date() }
            else -> error = describeAccessError(r)
        }
    }

    fun change(actions: List<String>, audience: String) {
        if (saving) return
        saving = true
        error = null
        scope.launch {
            // Closing the sheet must not stop "Only me" between its two calls.
            val r = withContext(NonCancellable) {
                changeAccess(actions, audience, { action, who -> ArtifactsV2Client.setDataAccess(artifactId, action, who) }) { ArtifactsV2Client.dataAccess(artifactId) }
            }
            access = r.access
            if (r.access != null) checkedAt = Date()
            error = r.error
            saving = false
        }
    }

    val now = access
    if (now == null) {
        val failed = error
        if (failed == null) LibrarySpinner("Checking who can reach this") else {
            ReachError(failed)
            SheetPill("Try again", false, Modifier.fillMaxWidth(), "whoCanReachRetry") { attempt++ }
        }
        return
    }
    val rules = reachRules(now)
    val data = shownResources(now)
    val open = rules.count { it.open }

    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Column(Modifier.weight(1f)) {
            Text(name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            checkedAt?.let { ReachNote("Checked today, ${android.text.format.DateFormat.getTimeFormat(context).format(it)}") }
        }
        val tint = if (open > 0) reachRed() else c.textPrimary
        Row(
            Modifier.clip(CircleShape).background(if (open > 0) AllternitStatic.StatusError.copy(alpha = 0.14f) else c.fillNeutral)
                .padding(horizontal = 10.dp, vertical = 5.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }.testTag("whoCanReachStatus"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(painterResource(if (open > 0) DesignR.drawable.ph_warning else DesignR.drawable.ph_check), null, tint = tint, modifier = Modifier.size(14.dp))
            Text(if (open > 0) "$open open to anyone" else "Nothing open", color = tint, fontSize = 12.sp)
        }
    }
    error?.let { ReachError(it) }
    if (data.any { it.id == "shared_data" && (it.read != "owner" || it.write != "owner") }) {
        ReachNote("Keep the shared data to yourself. This can’t take back a copy that someone already read.")
        SheetPill(if (saving) "Saving…" else "Only me", false, Modifier.fillMaxWidth(), "whoCanReachOnlyMe", enabled = !saving) { change(listOf("read", "write"), "owner") }
    }
    if (data.isEmpty()) {
        ReachNote("This app doesn’t keep any data, and it has no form or website.")
        return
    }

    ReachHeading("People")
    ReachBox { ReachTitle(DesignR.drawable.ph_user, "You"); ReachNote("Owner") }
    if (data.any { it.id == "shared_data" || it.id == "personal_data" }) ReachBox {
        ReachTitle(DesignR.drawable.ph_users_three, invitedLabel(now.visibility))
        ReachNote(when {
            now.visibility == "private" -> "Nobody yet"
            rules.any { it.audience == "invited" || it.audience == "self" } -> "They sign in first"
            else -> "Blocked"
        })
    }
    if (open > 0) ReachBox(open = true) { ReachTitle(DesignR.drawable.ph_globe, "Anyone"); ReachNote("No sign-in needed") }

    ReachHeading("Rules")
    ReachBox {
        rules.forEach { rule ->
            key(rule.key) {
                RuleRow(rule, now.visibility, saving, onSave = { change(listOf(rule.action), it) }) { openExternal(context, ArtifactWeb.shareLink(artifactId)) }
            }
        }
        if (rules.any { it.resource == "form_answers" || it.resource == "site" }) {
            ReachNote("Form and website settings open on ai.allternit.com. Select Share, then Make it an app.")
        }
    }

    ReachHeading("Data")
    data.forEach { DataBox(it) }
}

/** One rule. An editable one opens its choices below it; the form's and the website's open their own settings. */
@Composable
private fun RuleRow(rule: ReachRule, visibility: String, saving: Boolean, onSave: (String) -> Unit, onOpenSettings: () -> Unit) {
    val c = AllternitTheme.colors
    val settings = rule.resource == "form_answers" || rule.resource == "site"
    // Both start again from the saved rule whenever the server's answer changes it.
    var expanded by remember(rule.audience) { mutableStateOf(false) }
    var choice by remember(rule.audience, expanded) { mutableStateOf(rule.audience) }
    val shape = RoundedCornerShape(10.dp)
    val press = when {
        rule.editable -> Modifier.clickable(enabled = !saving, role = Role.Button, onClickLabel = if (expanded) "Close" else "Change who can") { expanded = !expanded }
        settings -> Modifier.clickable(role = Role.Button, onClickLabel = if (rule.resource == "site") "Open the website’s settings" else "Open the form’s settings", onClick = onOpenSettings)
        else -> Modifier
    }
    Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, if (rule.open) AllternitStatic.StatusError else c.borderSubtle, shape)) {
        Row(
            Modifier.fillMaxWidth().then(press).heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 6.dp).testTag("whoCanReachRule-${rule.key}"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(rule.label, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
            Text(rule.who, color = if (rule.open) reachRed() else c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.End,
                fontWeight = if (rule.open) FontWeight.Medium else FontWeight.Normal, modifier = Modifier.weight(1f))
            val caret = when {
                rule.editable -> if (expanded) DesignR.drawable.ph_caret_up else DesignR.drawable.ph_caret_down
                settings -> DesignR.drawable.ph_caret_right
                else -> null
            }
            if (caret != null) Icon(painterResource(caret), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
        }
        if (rule.editable && expanded) Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            ReachNote(if (rule.action == "read") "Who can read shared data?" else "Who can change or delete shared data?")
            Column(Modifier.selectableGroup()) {
                listOf(
                    "invited" to if (visibility == "private") "Nobody yet. This starts when you share the app." else "They sign in first.",
                    "owner" to if (rule.action == "read") "Nobody else. This can’t take back a copy that someone already read." else "Nobody else.",
                ).forEach { (value, hint) ->
                    Row(
                        Modifier.fillMaxWidth().clip(shape).selectable(choice == value, enabled = !saving, role = Role.RadioButton) { choice = value }
                            .heightIn(min = 48.dp).padding(vertical = 6.dp).testTag("whoCanReachChoice-${rule.action}-$value"),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        RadioButton(choice == value, onClick = null, colors = RadioButtonDefaults.colors(selectedColor = c.textPrimary, unselectedColor = c.textTertiary))
                        Column(Modifier.weight(1f)) {
                            Text(audienceLabel(value, visibility), color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                            ReachNote(hint)
                        }
                    }
                }
            }
            SheetPill(if (saving) "Saving…" else "Save rule", true, Modifier.fillMaxWidth(), "whoCanReachSave-${rule.action}", enabled = !saving && choice != rule.audience) { onSave(choice) }
        }
    }
}

@Composable
private fun DataBox(r: DataResource) {
    val c = AllternitTheme.colors
    var all by remember(r.id) { mutableStateOf(false) }
    val (title, icon) = when (r.id) {
        "shared_data" -> "Shared data" to DesignR.drawable.ph_hard_drives
        "personal_data" -> "Personal data" to DesignR.drawable.ph_user
        "form_answers" -> "Form answers" to DesignR.drawable.ph_file_text
        else -> "Website" to DesignR.drawable.ph_globe
    }
    val facts = listOfNotNull(
        r.entries?.let { if (r.id == "form_answers") counted(it, "answer", "answers") else counted(it, "entry", "entries") },
        r.people?.takeIf { it > 0 }?.let { "from ${counted(it, "person", "people")}" },
    ).joinToString(" ")
    val state = if (!r.enabled) "Off" else if (r.id == "site") "On" else ""
    ReachBox {
        ReachTitle(icon, title)
        val line = listOf(facts, state).filter { it.isNotEmpty() }.joinToString(" · ")
        if (line.isNotEmpty()) ReachNote(line)
        val names = if (all) r.fields else r.fields.take(FEW_FIELDS)
        names.forEach {
            Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (all && r.fieldsTruncated) ReachNote("and more")
        if (!all && r.fields.size > FEW_FIELDS) {
            Row(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button) { all = true }.testTag("whoCanReachMore-${r.id}"), verticalAlignment = Alignment.CenterVertically) {
                Text(if (r.fieldsTruncated) "Show more" else "Show ${r.fields.size - FEW_FIELDS} more", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}

private fun counted(n: Long, one: String, many: String) = String.format(Locale.getDefault(), "%,d %s", n, if (n == 1L) one else many)

@Composable
private fun ReachHeading(text: String) = Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)

@Composable
private fun ReachNote(text: String) = Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)

@Composable
private fun ReachError(text: String) =
    Text(text, color = reachRed(), fontSize = 13.sp, modifier = Modifier.testTag("whoCanReachError").semantics { liveRegion = LiveRegionMode.Polite })

@Composable
private fun ReachTitle(@DrawableRes icon: Int, text: String) {
    val c = AllternitTheme.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
        Text(text, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun ReachBox(open: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(c.bgPanel).border(1.dp, if (open) AllternitStatic.StatusError else c.borderSubtle, shape).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp), content = content,
    )
}
