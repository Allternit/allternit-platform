package com.allternit.feature.computer

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/**
 * ✎ Edit ACI home (Shell IA 12-04 A5; web AciEditSheet.tsx): Reset · Edit ACI home · Done, then Layout
 * (List / Grid / Deck), Widgets on/off, and Views: drag the grip to reorder, Big, show / hide. Every change is saved
 * at once to [AciViewsStore]; the drawer's ACI list reads the same list. Screen readers move a row with the
 * "Move up" / "Move down" actions.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciHomeEditSheet(onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val views = AciViewsStore.current(context)
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        containerColor = c.bgPrimary,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().testTag("aciEditSheet")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp))
                        .clickable(role = Role.Button, onClickLabel = "Reset ACI home to the default order") { AciViewsStore.reset(context) }
                        .padding(horizontal = 4.dp).testTag("aciEditReset"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_arrow_counter_clockwise), null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                    Text("Reset", color = c.textSecondary, fontSize = 14.sp)
                }
                Text(
                    "Edit ACI home", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                Box(
                    Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClick = onDismiss)
                        .padding(horizontal = 4.dp).testTag("aciEditDone"),
                    contentAlignment = Alignment.Center,
                ) { Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
            }
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 20.dp)) {
                SectionHead("Layout")
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(2.dp).selectableGroup(),
                ) {
                    AciHomeLayout.entries.forEach { l ->
                        val on = views.layout == l
                        Row(
                            Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp))
                                .background(if (on) c.bgPrimary else c.fillNeutral)
                                .selectable(selected = on, role = Role.RadioButton) { AciViewsStore.update(context) { it.withLayout(l) } }
                                .testTag("aciEditLayout_${l.raw}"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                        ) {
                            Icon(painterResource(l.icon), null, tint = if (on) c.textPrimary else c.textSecondary, modifier = Modifier.size(14.dp))
                            Text(l.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                }

                SectionHead("Widgets")
                Group {
                    AciViews.widgetLabels.forEachIndexed { i, (id, label) ->
                        val on = id in views.widgets
                        Row(
                            Modifier.fillMaxWidth()
                                .toggleable(value = on, role = Role.Switch) { AciViewsStore.update(context) { it.toggleWidget(id) } }
                                .then(if (i > 0) Modifier.topBorder() else Modifier)
                                .padding(horizontal = 12.dp, vertical = 6.dp)
                                .testTag("aciEditWidget_$id"),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                            Switch(
                                checked = on, onCheckedChange = null,
                                colors = SwitchDefaults.colors(checkedTrackColor = c.textPrimary, checkedThumbColor = c.bgPrimary),
                            )
                        }
                    }
                }

                SectionHead("Views · drag to reorder")
                ViewsList(views)
                Text(
                    "The ACI menu uses this same list. Reset puts back the order it shipped in.",
                    color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 4.dp, vertical = 8.dp),
                )
            }
        }
    }
}

private val RowHeight = 52.dp

/** The views, each with Big, show / hide and a grip; dragging the grip moves the row one place per half a row. */
@Composable
private fun ViewsList(views: AciViewsState) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val rowPx = with(LocalDensity.current) { RowHeight.toPx() }
    var dragId by remember { mutableStateOf<String?>(null) }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    fun move(id: String, by: Int): Boolean {
        val order = AciViewsStore.current(context).order
        val from = order.indexOf(id)
        val to = from + by
        if (from < 0 || to !in order.indices) return false
        AciViewsStore.update(context) { it.move(from, to) }
        return true
    }
    Group {
        views.order.forEachIndexed { index, id ->
            key(id) {
                val meta = AciViews.meta(id)
                val hidden = id in views.hidden
                val big = id in views.big
                val dragging = dragId == id
                Row(
                    Modifier.fillMaxWidth().height(RowHeight)
                        .zIndex(if (dragging) 1f else 0f)
                        .graphicsLayer { translationY = if (dragging) dragOffset else 0f; shadowElevation = if (dragging) 8f else 0f }
                        .background(c.bgPrimary)
                        .then(if (index > 0 && !dragging) Modifier.topBorder() else Modifier)
                        .semantics {
                            customActions = listOfNotNull(
                                if (index > 0) CustomAccessibilityAction("Move up") { move(id, -1) } else null,
                                if (index < views.order.lastIndex) CustomAccessibilityAction("Move down") { move(id, 1) } else null,
                            )
                        }
                        .padding(start = 12.dp, end = 4.dp)
                        .testTag("aciEditView_$id"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(Modifier.weight(1f).alpha(if (hidden) 0.45f else 1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Icon(painterResource(meta.icon), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
                        Text(meta.label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1)
                    }
                    Box(
                        Modifier.heightIn(min = 36.dp).clip(RoundedCornerShape(8.dp))
                            .toggleable(value = big, role = Role.Switch) { AciViewsStore.update(context) { it.toggleBig(id) } }
                            .semantics { stateDescription = if (big) "Big card" else "Normal card" }
                            .testTag("aciEditBig_$id"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            "Big", color = if (big) c.textPrimary else c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(if (big) c.borderStrong.copy(alpha = 0.35f) else c.fillNeutral)
                                .padding(horizontal = 9.dp, vertical = 3.dp),
                        )
                    }
                    Box(
                        Modifier.size(40.dp).clip(RoundedCornerShape(8.dp))
                            .clickable(role = Role.Button, onClickLabel = if (hidden) "Show ${meta.label}" else "Hide ${meta.label}") {
                                AciViewsStore.update(context) { it.toggleHidden(id) }
                            }
                            .semantics { stateDescription = if (hidden) "Hidden" else "Shown" }
                            .testTag("aciEditHide_$id"),
                        contentAlignment = Alignment.Center,
                    ) {
                        // No eye-slash glyph in core/design: a hidden view shows the eye dimmed with a strike.
                        Box(contentAlignment = Alignment.Center) {
                            Icon(painterResource(DesignR.drawable.ph_eye), null, tint = if (hidden) c.textTertiary else c.textSecondary, modifier = Modifier.size(17.dp))
                            if (hidden) Box(Modifier.size(width = 20.dp, height = 1.5.dp).graphicsLayer { rotationZ = -40f }.background(c.textTertiary))
                        }
                    }
                    // Grip: drag to reorder (a drag of half a row moves it one place).
                    Box(
                        Modifier.size(40.dp)
                            .pointerInput(id) {
                                detectDragGestures(
                                    onDragStart = { dragId = id; dragOffset = 0f },
                                    onDragEnd = { dragId = null; dragOffset = 0f },
                                    onDragCancel = { dragId = null; dragOffset = 0f },
                                ) { change, amount ->
                                    change.consume()
                                    dragOffset += amount.y
                                    while (dragOffset > rowPx / 2 && move(id, 1)) dragOffset -= rowPx
                                    while (dragOffset < -rowPx / 2 && move(id, -1)) dragOffset += rowPx
                                }
                            }
                            .testTag("aciEditGrip_$id"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_dots_three_vertical), null, tint = c.textTertiary, modifier = Modifier.size(16.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun SectionHead(title: String) {
    Text(
        title.uppercase(), color = AllternitTheme.colors.textTertiary, fontSize = 10.5.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
        modifier = Modifier.padding(start = 4.dp, top = 16.dp, bottom = 6.dp).semantics { heading() },
    )
}

@Composable
private fun Group(content: @Composable () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, c.borderSubtle, shape).background(c.bgPrimary)) { content() }
}

/** The 1 dp line between rows of a group. */
@Composable
private fun Modifier.topBorder(): Modifier {
    val line = AllternitTheme.colors.borderSubtle
    return drawBehind { drawLine(line, Offset(0f, 0f), Offset(size.width, 0f), strokeWidth = 1.dp.toPx()) }
}
