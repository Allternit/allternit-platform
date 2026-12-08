package com.allternit.feature.shell

import android.provider.Settings
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.bar.BarFlag
import com.allternit.feature.bar.BarJobState
import com.allternit.feature.bar.BarJobs

/** What the strip shows for the job the bar follows (Shell IA D2-15i). Idle = no strip at all. */
internal enum class IslandKind { Working, Waiting, NeedsYou, Done, Failed }

internal fun islandKind(job: BarJobState): IslandKind = when (job.state) {
    "waiting_approval" -> IslandKind.NeedsYou
    "input_required", "review" -> IslandKind.Waiting
    "completed" -> IslandKind.Done
    "failed", "cancelled" -> IslandKind.Failed
    else -> IslandKind.Working
}

/** How long a finished job's line stays up before the strip goes back to idle. */
private const val FINISHED_SHOWN_MS = 2600L

/**
 * The Island strip at the top of the phone shell, under the status bar (D2 pick H: strip in the top cut-out; mockup
 * H-phone Island). Fed only by [BarJobs.current], the one job the bar follows: Android keeps no job list, so with
 * several jobs live the strip shows the current one. Idle draws nothing. Behind the same `bar.island` flag as the bar
 * and its widget (off by default). A job waiting on approval is "Needs you"; a tap opens the Inbox
 * ([onOpenInbox]); approving with DeviceAuth is D2-16j.
 */
@Composable
internal fun IslandStrip(onOpenInbox: () -> Unit) {
    val context = LocalContext.current
    if (!remember(context) { BarFlag.isOn(context) }) return
    val job by BarJobs.current.collectAsState()
    val j = job ?: return
    val kind = islandKind(j)
    var hidden by remember(j.jobId, j.state) { mutableStateOf(false) }
    if (kind == IslandKind.Done || kind == IslandKind.Failed) {
        LaunchedEffect(j.jobId, j.state) {
            kotlinx.coroutines.delay(FINISHED_SHOWN_MS)
            hidden = true
        }
    }
    if (hidden) return

    // Settings > animation scale 0 (same read as ThinkingOrb): no spring, no pulse.
    val reduceMotion = remember(context) {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
    val c = AllternitTheme.colors
    // The pill uses app tokens only: the ink colour as the surface and the page colour as its text (both themes).
    val surface = c.textPrimary
    val ink = c.bgPrimary
    val quiet = ink.copy(alpha = 0.62f)
    val tappable = kind == IslandKind.NeedsYou
    val title = j.title.ifBlank { j.appName ?: "Job" }
    val line = j.stateLine
    val spoken = "$title. $line" + if (tappable) ". Opens your Inbox" else ""

    Box(
        Modifier
            .fillMaxSize()
            .padding(top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + 4.dp),
        contentAlignment = Alignment.TopCenter,
    ) {
        Column(
            Modifier
                .testTag("islandStrip")
                .animateContentSize(if (reduceMotion) snap() else spring<IntSize>(dampingRatio = 0.8f, stiffness = 400f))
                .clip(RoundedCornerShape(if (tappable) 24.dp else 18.dp))
                .background(surface)
                .then(
                    if (tappable) Modifier.clickable(onClickLabel = "Open Inbox", role = Role.Button, onClick = onOpenInbox)
                    else Modifier,
                )
                .semantics(mergeDescendants = true) { contentDescription = spoken }
                .padding(horizontal = 14.dp, vertical = if (tappable) 12.dp else 9.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val dot = when (kind) {
                    IslandKind.NeedsYou -> c.accentPrimary
                    IslandKind.Done -> AllternitStatic.StatusSuccess
                    IslandKind.Failed -> AllternitStatic.StatusWarning
                    else -> ink
                }
                IslandDot(dot, pulse = !reduceMotion && (kind == IslandKind.Working || kind == IslandKind.Waiting))
                Text(
                    if (kind == IslandKind.NeedsYou) "Needs you" else title,
                    color = if (kind == IslandKind.NeedsYou) dot else ink,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.width(if (kind == IslandKind.NeedsYou) 78.dp else 120.dp),
                )
                if (kind == IslandKind.NeedsYou) {
                    j.botName?.let { Text(it, color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                } else {
                    Text(
                        j.progressLine?.takeIf { it.isNotBlank() && kind == IslandKind.Working } ?: line,
                        color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                    if (kind == IslandKind.Working || kind == IslandKind.Waiting) Steps(j.stepsReached, ink)
                }
            }
            if (tappable) {
                Text(
                    title,
                    color = ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                    maxLines = 2, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 6.dp, bottom = 2.dp),
                )
                Text(line + " · tap to review", color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** Four small segments (Asked, Approval, Running, Done): the same 1-4 steps the bar shows ([BarJobState.stepsReached]). */
@Composable
private fun Steps(reached: Int, ink: androidx.compose.ui.graphics.Color) {
    Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
        for (i in 1..4) {
            Box(
                Modifier
                    .width(10.dp)
                    .height(3.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(ink.copy(alpha = if (i <= reached) 1f else 0.28f)),
            )
        }
    }
}

@Composable
private fun IslandDot(color: androidx.compose.ui.graphics.Color, pulse: Boolean) {
    val a = if (pulse) {
        val t = rememberInfiniteTransition(label = "island-dot")
        val v by t.animateFloat(
            initialValue = 0.35f, targetValue = 1f,
            animationSpec = infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "island-dot-alpha",
        )
        v
    } else 1f
    Box(Modifier.width(8.dp).height(8.dp).alpha(a).clip(RoundedCornerShape(8.dp)).background(color))
}
