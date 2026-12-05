package com.allternit.feature.computer

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.glassSurface

/*
 * Shell IA D2-10a: the glass dock beside the mode orb on ACI home (PLAN-D2 decision 12; iOS ACIHomeDock). Pinned views
 * from the device-local key allternit:aci:dock (default pins browser, computers, projects, automation, artifacts, files,
 * catalog). A tap opens the view full screen, as the icon grid does. Scrolls sideways when the pins outgrow the line.
 * Nothing animates here, so reduced motion needs no branch.
 */
@Composable
internal fun AciHomeDock(pins: List<String>, onOpen: (String) -> Unit, modifier: Modifier = Modifier) {
    if (pins.isEmpty()) return
    val c = AllternitTheme.colors
    Row(
        modifier.height(DockHeight).glassSurface(CircleShape)
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 4.dp)
            .semantics { contentDescription = "Dock" }
            .testTag("aciHomeDock"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        pins.forEach { id ->
            val meta = AciViews.meta(id)
            Box(
                Modifier.size(DockHeight - 8.dp).clip(CircleShape).background(c.fillNeutral)
                    .clickable(role = Role.Button, onClickLabel = "Open ${meta.label}") { onOpen(id) }
                    .semantics { contentDescription = meta.label }
                    .testTag("aciDock-$id"),
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(meta.icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp)) }
        }
    }
}

/** The orb line's height (the mode orb and the old address bar were 41 dp). */
private val DockHeight = 41.dp
