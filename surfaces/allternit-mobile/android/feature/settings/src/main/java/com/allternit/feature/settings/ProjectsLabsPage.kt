package com.allternit.feature.settings

import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import com.allternit.core.api.FeatureFlags

@Composable
internal fun ProjectsLabsPage(back: () -> Unit) {
    val context = LocalContext.current
    var enabled by remember { mutableStateOf(FeatureFlags.isOn(context, FeatureFlags.SPACES)) }
    SPage("Labs", "projectsLabs", onBack = back) {
        SNote("Beta features can change. Spaces is off by default; turning it off returns Projects to its flat view.")
        SToggleRow("Spaces · Beta", "spacesBetaToggle", enabled, { value -> enabled = value; FeatureFlags.set(context, FeatureFlags.SPACES, value) })
    }
}
