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
 * `railSectionPlus<id>`,
 * `railItem<kind>-<id>`, `railItemUp…`, `railItemDown…`, `railItemRemove…`, `railCustomizeDone`,
 * `railPicker`, `railPickerSearch`, `railPickerItem<kind>-<id>`. A7: the drag grip `railItemGrip<kind>-<id>` (A6's drag:
 * half a row moves one place; the Move up / down taps stay). Sections are added, renamed, moved and removed in Customize.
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
    /** A chat picked in customize (tap a chat, then a section). */
    val pendingChat: AgentSession?,
    val renamingId: String?,
    val onToggle: (String) -> Unit,
    val onRename: (String, String) -> Unit,
    val onMoveItem: (String, Int, Int) -> Unit,
    val onOpenView: (String) -> Unit,
    val onOpenSession: (AgentSession) -> Unit,
    val onAddPending: (String) -> Unit,
    val onOpenPicker: (String) -> Unit,
    val onRemoveItem: (String, RailSectionItem) -> Unit,
)

internal fun LazyListScope.railSections(ui: RailSectionsUi) {
    ui.sections.forEach { section ->
        item(key = "sec-${section.id}") { RailSectionHeader(ui, section) }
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
private fun RailSectionHeader(ui: RailSectionsUi, section: RailSection) {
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
                if (renaming || (ui.customizing && ui.pendingChat == null)) Modifier
                else if (ui.pendingChat != null) Modifier.clickable(role = Role.Button, onClickLabel = "Put ${ui.pendingChat.title} in ${section.name}") { ui.onAddPending(section.id) }
                else Modifier.clickable(role = Role.Button, onClickLabel = if (section.open) "Fold ${section.name}" else "Unfold ${section.name}") { ui.onToggle(section.id) },
            )
            .heightIn(min = if (ui.customizing) 48.dp else 44.dp)
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (!ui.customizing) {
            Icon(
                painterResource(if (folded) DesignR.drawable.ph_caret_right else DesignR.drawable.ph_caret_down),
                contentDescription = if (folded) "Folded" else "Open", tint = c.textSecondary, modifier = Modifier.size(12.dp),
            )
        }
        if (renaming) {
            RailRenameField(section.name, "railSectionRename${section.id}", { ui.onRename(section.id, it) }, Modifier.weight(1f))
        } else {
            Text(
                section.name, color = c.textSecondary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() }
                    .testTag("railSectionName${section.id}"),
            )
        }
        if (ui.customizing && !renaming) {
            RailIconButton(DesignR.drawable.ph_plus, "Add views or chats to ${section.name}", "railSectionPlus${section.id}") { ui.onOpenPicker(section.id) }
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

/** The bar over the drawer while chats are put into sections. */
internal fun LazyListScope.railCustomizeHeader(hasSections: Boolean, onDone: () -> Unit) {
    item(key = "customize-banner") {
        val c = AllternitTheme.colors
        Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (hasSections) "Tap a chat, then a section" else "Add a section in Customize first",
                color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f).semantics { heading() },
            )
            TextButton(onClick = onDone, modifier = Modifier.heightIn(min = 48.dp).testTag("railCustomizeDone")) {
                Text("Done", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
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
