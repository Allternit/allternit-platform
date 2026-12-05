package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.zIndex
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/**
 * Rail sections and customize mode (Shell IA 12-04, A3; web twin W3 `src/shell/rail/RailSections.tsx`).
 * User-made sections sit between Pinned and Recents on Home and Code; they ship empty. Items are ACI views or
 * chats. Every action is a visible tap (no long-press or hover menus): fold, rename, move up/down, add (picker),
 * delete (confirm), remove an item. Test ids: `railSection<id>`, `railSectionName<id>`, `railSectionRename<id>`,
 * `railSectionUp<id>`, `railSectionDown<id>`, `railSectionAddTo<id>`, `railSectionPlus<id>`, `railSectionDelete<id>`,
 * `railItem<kind>-<id>`, `railItemUp…`, `railItemDown…`, `railItemRemove…`, `railCustomizeDone`,
 * `railCustomizeNewSection`, `railRecents<3|5|10>`, `railPicker`, `railPickerSearch`, `railPickerItem<kind>-<id>`.
 * A7: drag grips `railSectionGrip<id>` and `railItemGrip<kind>-<id>` (A6's drag: half a row moves one place; the
 * Move up / down taps stay). "Add to rail" (W3b): `railAddViewsLabel`, `railAddView<id>`, `railViewsLabel`,
 * `railView<id>`, `railViewGrip<id>`, `railViewUp<id>`, `railViewDown<id>`, `railViewRemove<id>`.
 */
internal data class RailViewMeta(val label: String, val icon: Int)

internal object RailViews {
    private val meta: Map<String, RailViewMeta> = mapOf(
        "browser" to RailViewMeta("Browser", DesignR.drawable.ph_globe),
        "computers" to RailViewMeta("Computers", DesignR.drawable.ph_desktop),
        "projects" to RailViewMeta("Projects", DesignR.drawable.ph_folder),
        "artifacts" to RailViewMeta("Artifacts", DesignR.drawable.ph_file_text),
        "automation" to RailViewMeta("Automation Tasks", DesignR.drawable.ph_clock),
        "catalog" to RailViewMeta("Catalog", DesignR.drawable.ph_sliders_horizontal),
        "files" to RailViewMeta("Files", DesignR.drawable.ph_list_dashes),
        "freeweights" to RailViewMeta("Freeweights Studio", DesignR.drawable.ph_cpu),
        "extensions" to RailViewMeta("ACI Extensions", DesignR.drawable.ph_puzzle_piece),
        "teach" to RailViewMeta("Teach", DesignR.drawable.ph_record_fill),
        "meetings" to RailViewMeta("Meetings", DesignR.drawable.ph_video_camera),
        "phones" to RailViewMeta("Phones", DesignR.drawable.ph_device_mobile),
    )

    fun meta(id: String): RailViewMeta? = meta[id]

    /**
     * The existing Android page an ACI view opens (the same `ShellPage.Section` ids the drawer rows and ACI use).
     * Files has no page of its own (it sits in a computer's pane) so it opens Computers, as on web; Phones opens
     * the Phones page the footer button opens. Browser is not a section page: null means "open ACI".
     */
    fun rowId(viewId: String, mode: ShellMode): String? = when (viewId) {
        "browser" -> null
        "computers", "files" -> "computers"
        "projects" -> "projects"
        "artifacts" -> "artifacts-library"
        "automation" -> if (mode == ShellMode.Code) "code-automations" else "automation-tasks"
        "catalog" -> "customize"
        "freeweights" -> "models"
        "extensions" -> "browser-extensions"
        "teach" -> "site-apis"
        "meetings" -> "meetings"
        "phones" -> "phones"
        else -> null
    }

    fun row(viewId: String, mode: ShellMode): RailRow? {
        val m = meta[viewId] ?: return null
        val id = rowId(viewId, mode) ?: return null
        return RailRow(id, m.label, m.icon)
    }
}

/** What the sections list needs from the drawer (state and callbacks; the drawer owns both). */
internal class RailSectionsUi(
    val sections: List<RailSection>,
    val sessions: Map<String, AgentSession>,
    val customizing: Boolean,
    /** A chat picked in customize (tap a chat, then tap a section's "Add"). */
    val pendingChat: AgentSession?,
    val renamingId: String?,
    val onToggle: (String) -> Unit,
    val onStartRename: (String) -> Unit,
    val onRename: (String, String) -> Unit,
    val onMoveSection: (Int, Int) -> Unit,
    val onMoveItem: (String, Int, Int) -> Unit,
    val onOpenView: (String) -> Unit,
    val onOpenSession: (AgentSession) -> Unit,
    val onAddPending: (String) -> Unit,
    val onOpenPicker: (String) -> Unit,
    val onDeleteSection: (String) -> Unit,
    val onRemoveItem: (String, RailSectionItem) -> Unit,
)

internal fun LazyListScope.railSections(ui: RailSectionsUi) {
    ui.sections.forEachIndexed { index, section ->
        item(key = "sec-${section.id}") { RailSectionHeader(ui, section, index) }
        if (section.open || ui.customizing) {
            if (section.items.isEmpty() && ui.customizing) {
                item(key = "sec-${section.id}-empty") {
                    Text(
                        "Nothing here yet. Tap + to add views or chats.",
                        color = AllternitTheme.colors.textSecondary, fontSize = 13.sp,
                        modifier = Modifier.padding(start = 40.dp, end = 14.dp, bottom = 6.dp),
                    )
                }
            }
            items(section.items, key = { "sec-${section.id}-${it.kind}-${it.id}" }) { item ->
                RailSectionItemRow(ui, section, item)
            }
        }
    }
}

@Composable
private fun RailSectionHeader(ui: RailSectionsUi, section: RailSection, index: Int) {
    val c = AllternitTheme.colors
    val renaming = ui.renamingId == section.id
    val folded = !section.open && !ui.customizing
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 8.dp, end = 6.dp, top = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .testTag("railSection${section.id}")
            .then(
                if (renaming || ui.customizing) Modifier
                else Modifier.clickable(role = Role.Button, onClickLabel = if (section.open) "Fold ${section.name}" else "Unfold ${section.name}") { ui.onToggle(section.id) },
            )
            .heightIn(min = 44.dp)
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (!ui.customizing) {
            Icon(
                painterResource(if (folded) DesignR.drawable.ph_caret_right else DesignR.drawable.ph_caret_down),
                contentDescription = if (folded) "Folded" else "Open", tint = c.textSecondary, modifier = Modifier.size(12.dp),
            )
        } else if (!renaming) {
            // Sections are blocks of different heights, so the header steps one place per row of drag without following the finger.
            RailGrip("railSectionGrip${section.id}", canUp = index > 0, canDown = index < ui.sections.lastIndex, onMove = { d -> ui.onMoveSection(index, index + d) })
        }
        if (renaming) {
            RailRenameField(section.name, "railSectionRename${section.id}", { ui.onRename(section.id, it) }, Modifier.weight(1f))
        } else {
            Text(
                section.name, color = c.textSecondary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() }
                    .testTag("railSectionName${section.id}")
                    .then(
                        if (ui.customizing) Modifier.clickable(role = Role.Button, onClickLabel = "Rename ${section.name}") { ui.onStartRename(section.id) }.heightIn(min = 44.dp).padding(top = 12.dp)
                        else Modifier,
                    ),
            )
        }
        if (ui.customizing && !renaming) {
            if (ui.pendingChat != null) {
                TextButton(onClick = { ui.onAddPending(section.id) }, modifier = Modifier.testTag("railSectionAddTo${section.id}")) {
                    Text("Add", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                }
            }
            RailIconButton(DesignR.drawable.ph_plus, "Add views or chats to ${section.name}", "railSectionPlus${section.id}") { ui.onOpenPicker(section.id) }
            RailIconButton(DesignR.drawable.ph_arrow_up, "Move ${section.name} up", "railSectionUp${section.id}", enabled = index > 0) { ui.onMoveSection(index, index - 1) }
            RailIconButton(DesignR.drawable.ph_arrow_down, "Move ${section.name} down", "railSectionDown${section.id}", enabled = index < ui.sections.lastIndex) { ui.onMoveSection(index, index + 1) }
            RailIconButton(DesignR.drawable.ph_trash, "Delete ${section.name}", "railSectionDelete${section.id}", tint = AllternitStatic.StatusError) { ui.onDeleteSection(section.id) }
        }
    }
}

@Composable
private fun RailSectionItemRow(ui: RailSectionsUi, section: RailSection, item: RailSectionItem) {
    val c = AllternitTheme.colors
    val index = section.items.indexOf(item)
    val tag = "${item.kind}-${item.id}"
    val session = if (item.isView) null else ui.sessions[item.id]
    val view = if (item.isView) RailViews.meta(item.id) else null
    // A view that is no longer known, or a chat that is gone, stays removable in customize and is skipped otherwise.
    if (!ui.customizing && view == null && session == null) return
    val label = view?.label ?: session?.title ?: if (item.isView) item.id else "Chat"
    val icon = view?.icon ?: session?.let { sessionIcon(it) } ?: DesignR.drawable.ph_chat_circle
    var dragging by remember { mutableStateOf(false) }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .zIndex(if (dragging) 1f else 0f)
            .graphicsLayer { translationY = if (dragging) dragOffset else 0f; shadowElevation = if (dragging) 8f else 0f }
            .padding(start = 8.dp, end = 6.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(c.bgPrimary)
            .testTag("railItem$tag")
            .clickable(role = Role.Button, onClickLabel = "Open $label") {
                if (view != null) ui.onOpenView(item.id) else session?.let(ui.onOpenSession)
            }
            .heightIn(min = 44.dp)
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (ui.customizing) {
            RailGrip(
                "railItemGrip$tag", canUp = index > 0, canDown = index < section.items.lastIndex,
                onMove = { d -> ui.onMoveItem(section.id, index, index + d) },
                onDrag = { on, y -> dragging = on; dragOffset = y },
            )
        }
        Icon(painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(label, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        if (ui.customizing) {
            RailIconButton(DesignR.drawable.ph_arrow_up, "Move $label up", "railItemUp$tag", enabled = index > 0) { ui.onMoveItem(section.id, index, index - 1) }
            RailIconButton(DesignR.drawable.ph_arrow_down, "Move $label down", "railItemDown$tag", enabled = index < section.items.lastIndex) { ui.onMoveItem(section.id, index, index + 1) }
            RailIconButton(DesignR.drawable.ph_x, "Remove $label from ${section.name}", "railItemRemove$tag") { ui.onRemoveItem(section.id, item) }
        }
    }
}

/** The customize banner: title + Done, the chat-picked hint, New section and the Recents 3/5/10 setting. */
internal fun LazyListScope.railCustomizeHeader(
    pendingChat: AgentSession?,
    recentsCount: Int,
    onRecentsCount: (Int) -> Unit,
    onNewSection: () -> Unit,
    onDone: () -> Unit,
    onClearPending: () -> Unit,
) {
    item(key = "customize-banner") {
        val c = AllternitTheme.colors
        Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Customize", color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f).semantics { heading() })
                TextButton(onClick = onDone, modifier = Modifier.testTag("railCustomizeDone")) {
                    Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                }
            }
            if (pendingChat != null) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).testTag("railCustomizePending"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Tap Add on a section to put “${pendingChat.title}” in it.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    TextButton(onClick = onClearPending) { Text("Cancel", color = c.textSecondary, fontSize = 13.sp) }
                }
            } else {
                Text(
                    "Tap a chat below to add it to a section, or use + on a section.",
                    color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
                )
            }
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).testTag("railCustomizeNewSection")
                    .clickable(role = Role.Button, onClickLabel = "New section", onClick = onNewSection)
                    .heightIn(min = 44.dp).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_plus), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
                Text("New section", color = c.textPrimary, fontSize = 15.sp)
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Recents · show", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                ShellIA.recentsOptions.forEach { n ->
                    val on = n == recentsCount
                    Box(
                        Modifier.size(44.dp).testTag("railRecents$n")
                            .clickable(role = Role.RadioButton, onClickLabel = "Show $n recents") { onRecentsCount(n) }
                            .semantics { contentDescription = if (on) "$n recents, selected" else "$n recents" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            Modifier.size(34.dp).clip(RoundedCornerShape(17.dp))
                                .then(if (on) Modifier.background(c.textPrimary) else Modifier.border(1.dp, c.borderStrong, RoundedCornerShape(17.dp))),
                            contentAlignment = Alignment.Center,
                        ) { Text("$n", color = if (on) c.bgPrimary else c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
                    }
                }
            }
        }
    }
}

@Composable
private fun RailIconButton(icon: Int, label: String, testTag: String, enabled: Boolean = true, tint: androidx.compose.ui.graphics.Color? = null, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).testTag(testTag)
            .then(if (enabled) Modifier.clickable(role = Role.Button, onClickLabel = label, onClick = onClick) else Modifier)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painterResource(icon), contentDescription = null,
            tint = (tint ?: c.textPrimary).copy(alpha = if (enabled) 1f else 0.3f), modifier = Modifier.size(18.dp),
        )
    }
}

/** The inline name field: Done on the keyboard or the check button saves; a blank name keeps the old one. */
@Composable
private fun RailRenameField(initial: String, testTag: String, onCommit: (String) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    var text by remember { mutableStateOf(initial) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(
            value = text,
            onValueChange = { text = it.take(40) },
            singleLine = true,
            textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp),
            cursorBrush = SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { onCommit(text) }),
            modifier = Modifier.weight(1f).heightIn(min = 36.dp).focusRequester(focus).testTag(testTag)
                .border(1.dp, c.borderStrong, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 8.dp),
        )
        RailIconButton(DesignR.drawable.ph_check, "Save name", "$testTag-save") { onCommit(text) }
    }
}

@Composable
internal fun RailDeleteSectionDialog(section: RailSection, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Delete “${section.name}”?") },
        text = { Text("The section goes away. The chats and views in it are not deleted.") },
        confirmButton = {
            TextButton(onClick = onConfirm, modifier = Modifier.testTag("railDeleteConfirm")) { Text("Delete", color = AllternitStatic.StatusError) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** The + picker: ACI views and chats with search; tapping an item adds it, tapping it again removes it. */
@Composable
internal fun RailAddPicker(
    section: RailSection,
    sessions: List<AgentSession>,
    onToggle: (RailSectionItem) -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    var query by remember { mutableStateOf("") }
    val q = query.trim().lowercase()
    // Meetings is offered only while its flag is on (or when it is already in the section), as on web.
    val meetingsOn = com.allternit.feature.meetings.MeetingsStore.isEnabled
    val views = ShellIA.aciViewIds
        .filter { id -> id != "meetings" || meetingsOn || RailSectionItem(RailSectionItem.KIND_VIEW, id) in section.items }
        .filter { id -> q.isEmpty() || (RailViews.meta(id)?.label.orEmpty().lowercase().contains(q)) }
    val chats = sessions.filter { !it.isTerminal && (q.isEmpty() || it.title.lowercase().contains(q)) }.take(60)
    Dialog(onDismissRequest = onDismiss) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.bgPrimary).testTag("railPicker").padding(vertical = 12.dp),
        ) {
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Add to ${section.name}", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                TextButton(onClick = onDismiss, modifier = Modifier.testTag("railPickerDone")) { Text("Done", color = c.textPrimary) }
            }
            BasicTextField(
                value = query, onValueChange = { query = it }, singleLine = true,
                textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp),
                cursorBrush = SolidColor(c.textPrimary),
                decorationBox = { inner ->
                    Box {
                        if (query.isEmpty()) Text("Search views and chats", color = c.textSecondary, fontSize = 15.sp)
                        inner()
                    }
                },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp).testTag("railPickerSearch")
                    .border(1.dp, c.borderStrong, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp, vertical = 10.dp),
            )
            LazyColumn(Modifier.fillMaxWidth().heightIn(max = 440.dp)) {
                if (views.isNotEmpty()) item(key = "h-views") { PickerLabel("Views") }
                items(views, key = { "v-$it" }) { id ->
                    val meta = RailViews.meta(id) ?: return@items
                    PickerRow(meta.icon, meta.label, RailSectionItem(RailSectionItem.KIND_VIEW, id) in section.items, "railPickerItemview-$id") {
                        onToggle(RailSectionItem(RailSectionItem.KIND_VIEW, id))
                    }
                }
                if (chats.isNotEmpty()) item(key = "h-chats") { PickerLabel("Chats") }
                items(chats, key = { "c-${it.id}" }) { s ->
                    PickerRow(sessionIcon(s), s.title, RailSectionItem(RailSectionItem.KIND_SESSION, s.id) in section.items, "railPickerItemsession-${s.id}") {
                        onToggle(RailSectionItem(RailSectionItem.KIND_SESSION, s.id))
                    }
                }
                if (views.isEmpty() && chats.isEmpty()) item(key = "none") {
                    Text("Nothing matches.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
                }
            }
        }
    }
}

@Composable
private fun PickerLabel(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(start = 20.dp, top = 10.dp, bottom = 2.dp).semantics { heading() })
}

@Composable
private fun PickerRow(icon: Int, label: String, selected: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp).clip(RoundedCornerShape(10.dp)).testTag(testTag)
            .clickable(role = Role.Button, onClickLabel = if (selected) "Remove $label" else "Add $label", onClick = onClick)
            .heightIn(min = 44.dp).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        if (selected) Icon(painterResource(DesignR.drawable.ph_check), contentDescription = "Added", tint = c.textPrimary, modifier = Modifier.size(16.dp))
    }
}

/**
 * A drag grip (A6's ACI edit-row drag, shared by rail views, sections and section items): a drag of half a row moves
 * the row one place. [onDrag] reports the live offset so a one-line row can follow the finger. Hidden from TalkBack:
 * every grip sits beside its visible Move up / Move down taps.
 */
@Composable
internal fun RailGrip(
    testTag: String,
    canUp: Boolean,
    canDown: Boolean,
    onMove: (Int) -> Unit,
    onDrag: (Boolean, Float) -> Unit = { _, _ -> },
) {
    val c = AllternitTheme.colors
    val rowPx = with(LocalDensity.current) { 44.dp.toPx() }
    // The gesture outlives recompositions: read the latest bounds and callbacks.
    val up by rememberUpdatedState(canUp)
    val down by rememberUpdatedState(canDown)
    val move by rememberUpdatedState(onMove)
    val drag by rememberUpdatedState(onDrag)
    var offset by remember { mutableFloatStateOf(0f) }
    Box(
        Modifier.size(36.dp)
            .pointerInput(testTag) {
                detectDragGestures(
                    onDragStart = { offset = 0f; drag(true, 0f) },
                    onDragEnd = { offset = 0f; drag(false, 0f) },
                    onDragCancel = { offset = 0f; drag(false, 0f) },
                ) { change, amount ->
                    change.consume()
                    offset += amount.y
                    if (offset > rowPx / 2 && down) { move(1); offset -= rowPx }
                    else if (offset < -rowPx / 2 && up) { move(-1); offset += rowPx }
                    drag(true, offset)
                }
            }
            .clearAndSetSemantics {}
            .testTag(testTag),
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(DesignR.drawable.ph_dots_three_vertical), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(16.dp)) }
}

/** What the "Add to rail" views need from the drawer (W3b; web twin `src/shell/rail/RailViews.tsx`). */
internal class RailViewsUi(
    /** The views on the rail, in the user's order (`allternit:rail:views`). */
    val views: List<String>,
    val customizing: Boolean,
    /** Meetings is offered and shown only while its flag is on (or it is already on the rail, in customize). */
    val meetingsOn: Boolean,
    val onToggle: (String) -> Unit,
    val onRemove: (String) -> Unit,
    val onMove: (Int, Int) -> Unit,
    val onOpen: (String) -> Unit,
)

/**
 * ACI views added straight to the rail: plain rows under Pinned and above the sections; none by default. In customize
 * an "Add to rail" list shows every ACI view with a + / ✓ toggle, then the added views with a grip, Move up / down
 * and × (remove).
 */
internal fun LazyListScope.railViewsList(ui: RailViewsUi) {
    // A view hidden by its flag (Meetings off) stays out of the normal rail, as on web.
    val shown = ui.views.filter { it != "meetings" || ui.meetingsOn || ui.customizing }
    if (ui.customizing) {
        item(key = "rail-add-label") { RailSmallLabel("Add to rail", "railAddViewsLabel") }
        val offered = ShellIA.aciViewIds.filter { it != "meetings" || ui.meetingsOn || it in ui.views }
        items(offered, key = { "rail-add-$it" }) { id -> AddToRailRow(id, on = id in ui.views) { ui.onToggle(id) } }
        if (shown.isNotEmpty()) item(key = "rail-views-label") { RailSmallLabel("On your rail", "railViewsLabel") }
    }
    items(shown, key = { "rail-view-$it" }) { id ->
        val index = ui.views.indexOf(id)
        if (ui.customizing) RailViewEditRow(id, index, ui) else RailViewRow(id) { ui.onOpen(id) }
    }
}

@Composable
private fun RailSmallLabel(text: String, testTag: String) {
    Text(
        text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp,
        modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 14.dp, top = 12.dp, bottom = 4.dp).semantics { heading() }.testTag(testTag),
    )
}

@Composable
private fun AddToRailRow(id: String, on: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val meta = RailViews.meta(id) ?: return
    Row(
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 6.dp).clip(RoundedCornerShape(10.dp)).testTag("railAddView$id")
            .clickable(role = Role.Switch, onClickLabel = if (on) "Remove ${meta.label} from the rail" else "Add ${meta.label} to the rail", onClick = onClick)
            .semantics { stateDescription = if (on) "On the rail" else "Not on the rail" }
            .heightIn(min = 44.dp).padding(start = 12.dp, end = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(painterResource(meta.icon), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Text(meta.label, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Icon(
            painterResource(if (on) DesignR.drawable.ph_check else DesignR.drawable.ph_plus), contentDescription = null,
            tint = if (on) c.textPrimary else c.textTertiary, modifier = Modifier.size(16.dp),
        )
    }
}

/** A view on the rail: a plain row like the others; a tap opens the view (the drawer routes it into ACI). */
@Composable
private fun RailViewRow(id: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val meta = RailViews.meta(id) ?: return
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp).clip(RoundedCornerShape(10.dp)).testTag("railView$id")
            .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}", onClick = onClick)
            .heightIn(min = 44.dp).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(meta.icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(meta.label, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun RailViewEditRow(id: String, index: Int, ui: RailViewsUi) {
    val c = AllternitTheme.colors
    val meta = RailViews.meta(id) ?: return
    var dragging by remember { mutableStateOf(false) }
    var dragOffset by remember { mutableFloatStateOf(0f) }
    Row(
        Modifier.fillMaxWidth()
            .zIndex(if (dragging) 1f else 0f)
            .graphicsLayer { translationY = if (dragging) dragOffset else 0f; shadowElevation = if (dragging) 8f else 0f }
            .padding(start = 8.dp, end = 6.dp).clip(RoundedCornerShape(10.dp)).background(c.bgPrimary)
            .heightIn(min = 44.dp).padding(start = 4.dp).testTag("railViewEdit$id"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        RailGrip(
            "railViewGrip$id", canUp = index > 0, canDown = index < ui.views.lastIndex,
            onMove = { d -> ui.onMove(index, index + d) },
            onDrag = { on, y -> dragging = on; dragOffset = y },
        )
        Icon(painterResource(meta.icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        Text(meta.label, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        RailIconButton(DesignR.drawable.ph_arrow_up, "Move ${meta.label} up", "railViewUp$id", enabled = index > 0) { ui.onMove(index, index - 1) }
        RailIconButton(DesignR.drawable.ph_arrow_down, "Move ${meta.label} down", "railViewDown$id", enabled = index < ui.views.lastIndex) { ui.onMove(index, index + 1) }
        RailIconButton(DesignR.drawable.ph_x, "Remove ${meta.label} from the rail", "railViewRemove$id") { ui.onRemove(id) }
    }
}
