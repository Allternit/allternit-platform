package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic

/**
 * The mode orb left the drawer (it is on every view, on the composer line). Kept as a no-op so ShellDrawer's
 * header compiles until A8 makes the drawer sessions-only. Shell IA 12-04: the orb picks Home · Code · ACI
 * ([ModeHubSpec.modes]); [mode] is [ShellMode.Bots] while the Bots rail is open (no mode lit).
 */
@Composable
internal fun DrawerModeOrb(mode: ShellMode, botsWaiting: Int, onPickMode: (ShellMode) -> Unit) = Unit

/** The red unread count (`phone-mode-badge`): waiting bots on the rest orb. 16dp, "9+" past nine. */
@Composable
internal fun ModeDialBadge(count: Int, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .defaultMinSize(minWidth = 16.dp, minHeight = 16.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(AllternitStatic.StatusError)
            .padding(horizontal = 4.dp)
            .clearAndSetSemantics {},
        contentAlignment = Alignment.Center,
    ) {
        Text(if (count > 9) "9+" else "$count", color = Color.White, fontSize = 10.sp, fontWeight = FontWeight.Bold, maxLines = 1)
    }
}
