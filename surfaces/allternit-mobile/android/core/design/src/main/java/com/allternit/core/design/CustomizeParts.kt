package com.allternit.core.design

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/*
 * The small controls the Customize sheet is built from. They live here because its tabs do not share a
 * module: Sidebar is in :feature:computer, a project's cover and dashboard in :feature:projects, the rest
 * in :feature:shell.
 */

/** The "on" green of the sheet's switches; dark enough for a white knob in both themes. */
private val SwitchOn = Color(0xFF2E9E5B)

/** The picked item of a segmented control: a darker share of the text colour, so it needs no new token. */
private const val PICKED_ALPHA = 0.13f

/** A section's heading, with an optional button at its end. */
@Composable
fun CustomizeLabel(text: String, modifier: Modifier = Modifier, action: (@Composable () -> Unit)? = null) {
    Row(modifier.fillMaxWidth().heightIn(min = if (action != null) 48.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f).semantics { heading() })
        action?.invoke()
    }
}

@Composable
fun CustomizeHint(text: String, modifier: Modifier = Modifier) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, modifier = modifier)
}

/** A text button, 48 dp tall, with an optional icon before it. */
@Composable
fun CustomizeTextAction(text: String, testTag: String, icon: Int? = null, enabled: Boolean = true, onClick: () -> Unit) {
    val tint = if (enabled) AllternitTheme.colors.textPrimary else AllternitTheme.colors.textTertiary
    Row(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(8.dp)).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 6.dp).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (icon != null) Icon(painterResource(icon), null, tint = tint, modifier = Modifier.size(14.dp))
        Text(text, color = tint, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    }
}

/** One choice of several in one capsule. A choice that does not fit its line goes to the next one, so no label is cut. */
@Composable
fun <T> CustomizeSeg(label: String, options: List<Pair<T, String>>, selected: T?, testTag: String, enabled: Boolean = true, onPick: (T) -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    FillRows(Modifier.fillMaxWidth().clip(shape).background(c.fillNeutral).padding(2.dp).selectableGroup().semantics { contentDescription = label }, 2.dp) {
        options.forEachIndexed { index, (value, text) ->
            val on = value == selected
            Box(
                Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
                    .background(if (on) c.textPrimary.copy(alpha = PICKED_ALPHA) else Color.Transparent)
                    .selectable(selected = on, enabled = enabled, role = Role.RadioButton) { onPick(value) }
                    .testTag("$testTag$index").padding(horizontal = 8.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text, color = if (!enabled) c.textTertiary else if (on) c.textPrimary else c.textSecondary, fontSize = 14.sp,
                    fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, textAlign = TextAlign.Center,
                )
            }
        }
    }
}

/** Rows of items at their natural width or more: each row is filled, and nothing is squeezed narrower than its text. */
@Composable
private fun FillRows(modifier: Modifier, gap: Dp, content: @Composable () -> Unit) {
    Layout(content, modifier) { items, constraints ->
        val space = gap.roundToPx()
        val width = constraints.maxWidth
        val rows = mutableListOf<MutableList<Pair<Measurable, Int>>>()
        var used = 0
        items.forEach { item ->
            val natural = item.maxIntrinsicWidth(Constraints.Infinity).coerceAtMost(width)
            if (rows.isEmpty() || used + space + natural > width) {
                rows.add(mutableListOf(item to natural))
                used = natural
            } else {
                rows.last().add(item to natural)
                used += space + natural
            }
        }
        val placed = rows.map { row ->
            val spare = (width - space * (row.size - 1) - row.sumOf { it.second }) / row.size
            row.map { (item, natural) -> item.measure(Constraints(minWidth = natural + spare, maxWidth = natural + spare)) }
        }
        val height = placed.sumOf { row -> row.maxOf { it.height } } + space * (placed.size - 1).coerceAtLeast(0)
        layout(width, height) {
            var y = 0
            placed.forEach { row ->
                var x = 0
                row.forEach { it.placeRelative(x, y); x += it.width + space }
                y += row.maxOf { it.height } + space
            }
        }
    }
}

/** Pills; more than one can be on. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun <T> CustomizeChips(options: List<Pair<T, String>>, isOn: (T) -> Boolean, testTag: String, single: Boolean = false, enabled: Boolean = true, onTap: (T) -> Unit) {
    val c = AllternitTheme.colors
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        options.forEachIndexed { index, (value, text) ->
            val on = isOn(value)
            val press = if (single) Modifier.selectable(selected = on, enabled = enabled, role = Role.RadioButton) { onTap(value) }
            else Modifier.toggleable(value = on, enabled = enabled, role = Role.Checkbox) { onTap(value) }
            Box(
                Modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (on) c.textPrimary else c.fillNeutral).then(press)
                    .testTag("$testTag$index").padding(horizontal = 16.dp, vertical = 8.dp),
                contentAlignment = Alignment.Center,
            ) { Text(text, color = if (on) c.bgPrimary else if (enabled) c.textPrimary else c.textTertiary, fontSize = 14.5.sp, fontWeight = FontWeight.Medium) }
        }
    }
}

/** A whole row that is one switch. */
@Composable
fun CustomizeSwitchRow(
    label: String, checked: Boolean, testTag: String, modifier: Modifier = Modifier,
    icon: Int? = null, enabled: Boolean = true, onChange: (Boolean) -> Unit,
) {
    val c = AllternitTheme.colors
    Row(
        modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onChange).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
        Text(label, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 16.sp, modifier = Modifier.weight(1f))
        CustomizeSwitch(checked, enabled)
    }
}

/** The switch as drawn; the row around it takes the tap and speaks for it. */
@Composable
fun CustomizeSwitch(checked: Boolean, enabled: Boolean = true) {
    val c = AllternitTheme.colors
    val off = c.textPrimary.copy(alpha = 0.2f)
    Switch(
        checked = checked, onCheckedChange = null, enabled = enabled,
        colors = SwitchDefaults.colors(
            checkedTrackColor = SwitchOn, checkedThumbColor = Color.White, checkedBorderColor = Color.Transparent,
            uncheckedTrackColor = off, uncheckedThumbColor = Color.White, uncheckedBorderColor = Color.Transparent,
            disabledCheckedTrackColor = SwitchOn.copy(alpha = 0.4f), disabledCheckedThumbColor = Color.White, disabledCheckedBorderColor = Color.Transparent,
            disabledUncheckedTrackColor = off.copy(alpha = 0.1f), disabledUncheckedThumbColor = Color.White, disabledUncheckedBorderColor = Color.Transparent,
        ),
    )
}

/** Colour dots, then one for any colour, typed as a hex value. A null colour is the setting's own default. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CustomizeSwatches(label: String, selected: String?, options: List<Pair<String?, String>>, testTag: String, enabled: Boolean = true, onPick: (String?) -> Unit) {
    val c = AllternitTheme.colors
    val custom = selected != null && options.none { it.first.equals(selected, ignoreCase = true) }
    var typing by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowRow(Modifier.fillMaxWidth().selectableGroup().semantics { contentDescription = label }) {
            options.forEachIndexed { index, (hex, name) ->
                Swatch(selected.equals(hex, ignoreCase = true), name, "$testTag$index", enabled, Modifier.background(customizeColor(hex) ?: c.bgPrimary).border(1.dp, c.borderSubtle, CircleShape)) { onPick(hex) }
            }
            Swatch(custom, "Any colour", "${testTag}Any", enabled, Modifier.background(Brush.sweepGradient(Rainbow))) { typing = !typing }
        }
        if (typing) CustomizeHexField("$label, hex value", selected, "${testTag}Hex", enabled) { onPick(it) }
    }
}

private val Rainbow = listOf(Color.Red, Color.Yellow, Color.Green, Color.Cyan, Color.Blue, Color.Magenta, Color.Red)

@Composable
private fun Swatch(on: Boolean, name: String, testTag: String, enabled: Boolean, fill: Modifier, onClick: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(CircleShape).selectable(selected = on, enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .testTag(testTag).semantics { contentDescription = name }
            .then(if (on) Modifier.padding(3.dp).border(2.dp, AllternitTheme.colors.textPrimary, CircleShape).padding(4.dp) else Modifier.padding(7.dp)),
    ) { Box(Modifier.size(34.dp).clip(CircleShape).then(fill)) }
}

/** "#rgb" or "#rrggbb", with or without the "#", as "#rrggbb"; null while it is not a colour yet. */
fun customizeHex(typed: String?): String? {
    val raw = typed?.trim()?.removePrefix("#") ?: return null
    val v = if (raw.length == 3) raw.map { "$it$it" }.joinToString("") else raw
    return if (v.length == 6 && v.all { it in '0'..'9' || it.lowercaseChar() in 'a'..'f' }) "#" + v.lowercase() else null
}

fun customizeColor(hex: String?): Color? = customizeHex(hex)?.let { Color(0xFF000000 or it.drop(1).toLong(16)) }

/** Any colour, typed as a hex value; it applies once all six digits are there. */
@Composable
fun CustomizeHexField(label: String, value: String?, testTag: String, enabled: Boolean = true, onPick: (String) -> Unit) {
    var typed by remember(value) { mutableStateOf(value.orEmpty()) }
    FieldBox(typed, "#RRGGBB", label, testTag, enabled, onDone = null, onLeave = null) { v ->
        val next = v.take(7)
        if (next != typed && next.removePrefix("#").length == 6) customizeHex(next)?.let(onPick)
        typed = next
    }
}

/** A line of text, applied on Done or when the field is left, not per keystroke. */
@Composable
fun CustomizeField(saved: String, label: String, placeholder: String, testTag: String, maxLength: Int, modifier: Modifier = Modifier, enabled: Boolean = true, onApply: (String) -> Unit) {
    var draft by remember { mutableStateOf<String?>(null) }
    val savedNow by rememberUpdatedState(saved)
    val applyNow by rememberUpdatedState(onApply)
    fun apply() {
        val typed = draft ?: return
        draft = null
        if (typed != savedNow) applyNow(typed)
    }
    // Closing the sheet or leaving the tab also leaves the field.
    DisposableEffect(Unit) { onDispose { apply() } }
    val focus = LocalFocusManager.current
    FieldBox(draft ?: saved, placeholder, label, testTag, enabled, onDone = { apply(); focus.clearFocus() }, onLeave = { apply() }, modifier = modifier) { draft = it.take(maxLength) }
}

@Composable
private fun FieldBox(
    value: String, placeholder: String, label: String, testTag: String, enabled: Boolean,
    onDone: (() -> Unit)?, onLeave: (() -> Unit)?, modifier: Modifier = Modifier, onChange: (String) -> Unit,
) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(10.dp)
    val focus = LocalFocusManager.current
    Box(modifier.fillMaxWidth().heightIn(min = 48.dp).border(1.dp, c.borderStrong, shape).padding(horizontal = 12.dp, vertical = 10.dp), contentAlignment = Alignment.CenterStart) {
        BasicTextField(
            value = value, onValueChange = onChange, enabled = enabled, singleLine = true,
            textStyle = TextStyle(color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 16.sp),
            cursorBrush = SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { if (onDone != null) onDone() else focus.clearFocus() }),
            modifier = Modifier.fillMaxWidth().onFocusChanged { if (!it.isFocused) onLeave?.invoke() }.testTag(testTag).semantics { contentDescription = label },
            decorationBox = { inner ->
                Box {
                    if (value.isEmpty()) Text(placeholder, color = c.textTertiary, fontSize = 16.sp)
                    inner()
                }
            },
        )
    }
}

/** A closed group of settings: a title, what is inside, and the settings once it is opened. */
@Composable
fun CustomizeFold(title: String, note: String, testTag: String, content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).clickable(role = Role.Button) { open = !open }
                .semantics { stateDescription = if (open) "Open" else "Closed" }.testTag(testTag).padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
            Text(note, color = c.textSecondary, fontSize = 13.sp)
            Icon(painterResource(R.drawable.ph_caret_right), null, tint = c.textSecondary, modifier = Modifier.size(14.dp).rotate(if (open) 90f else 0f))
        }
        if (open) Column(Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, bottom = 14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) { content() }
    }
}

/** A row that goes somewhere else. */
@Composable
fun CustomizeLinkRow(label: String, icon: Int, testTag: String, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val tint = if (enabled) c.textSecondary else c.textTertiary
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).testTag(testTag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), null, tint = tint, modifier = Modifier.size(18.dp))
        Text(label, color = tint, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
        Icon(painterResource(R.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(13.dp))
    }
}
