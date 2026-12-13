package com.allternit.feature.projects

import com.allternit.core.api.launchDeleteBound as launch
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction

/** Existing sheet editors also run inside the native full-screen pane. */
@Composable
internal fun ProjectEditorFrame(
    fullScreen: Boolean = false,
    title: String,
    testTag: String,
    onDismiss: () -> Unit,
    leading: LibrarySheetAction? = null,
    trailing: LibrarySheetAction? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (!fullScreen) {
        LibrarySheet(title, testTag, onDismiss, leading, trailing, content = content)
    } else {
        Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary)) {
            // Hosted by ProjectCustomizeScreen, which already draws the one header (feedback 12-02 M2).
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                // Editors supply their actual save action; no substitute local save.
                trailing?.let { action ->
                    TextButton(onClick = action.onClick, enabled = action.enabled) { Text(action.title) }
                }
            }
            content()
        }
    }
}

@Composable
internal fun ProjectCustomizeScreen(
    project: LibraryProject, look: Appearance?, pad: ProjectPadStore,
    store: ProjectsLibraryStore, nav: ProjectsNav,
    onSaved: (Appearance) -> Unit, onDelete: () -> Unit, onClose: () -> Unit,
) {
    var selected by remember { mutableStateOf("Templates") }
    var expanded by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val groups = listOf("Dashboard" to listOf("Templates", "Styles", "Tiles"),
        "Appearance" to listOf("Cover", "Colors", "Background"), "Project" to listOf("Details", "Manage"))
    BackHandler(onBack = onClose)
    Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary).statusBarsPadding().navigationBarsPadding()) {
        LibraryHeader("Customize", subtitle = project.title, onBack = onClose)
        Box {
            TextButton(onClick = { expanded = true }) { Text("Section: $selected ▾") }
            DropdownMenu(expanded, onDismissRequest = { expanded = false }) {
                groups.forEach { (group, sections) ->
                    Text(group, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                    sections.forEach { section ->
                        DropdownMenuItem(text = { Text(if (selected == section) "$section ✓" else section) }, onClick = { selected = section; expanded = false })
                    }
                }
            }
        }
        Box(Modifier.weight(1f)) {
            when (selected) {
                "Templates", "Styles", "Tiles", "Colors" -> key(selected) {
                    PadEditSheet(pad, onDismiss = onClose, section = selected, fullScreen = true)
                }
                "Cover" -> FolderLookSheet(project, look, onSaved, onClose, fullScreen = true)
                "Background" -> Column(Modifier.fillMaxSize().padding(16.dp)) {
                    nav.backgroundEditor(ProjectPadStore.scope(project.mode, project.nativeId))
                }
                "Details" -> ProjectDetailsSheet(project, look, store, onDismiss = onClose, fullScreen = true)
                "Manage" -> Column(Modifier.padding(16.dp).verticalScroll(rememberScrollState())) {
                    TextButton(onClick = { scope.launch { store.setArchived(project, !project.isArchived) } }) {
                        Text(if (project.isArchived) "Unarchive" else "Archive")
                    }
                    TextButton(onClick = onDelete) { Text("Delete project") }
                    ProjectMembershipPanel(project.canonicalProjectId, nav)
                }
            }
        }
    }
}
