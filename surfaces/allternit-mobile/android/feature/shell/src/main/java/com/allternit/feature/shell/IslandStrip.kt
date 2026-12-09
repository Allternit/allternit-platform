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

/** How long the receipt line stays on the strip after you answer an approval (D2-16f). */
private const val RECEIPT_SHOWN_MS = 5000L

/** How often the shell reads pending kernel approvals again while the app is in front (Shell IA D2-16j). */
internal const val KERNEL_POLL_MS = 30_000L

/** What one strip draws: a bar job or the top kernel approval (one renderer for both). */
private data class IslandContent(
    val kind: IslandKind,
    /** The header word: the job title, or "Needs you". */
    val head: String,
    /** The quiet text beside the header. */
    val side: String?,
    /** NeedsYou only: the big line and the line under it. */
    val title: String?,
    val line: String?,
    val steps: Int?,
    val spoken: String,
    val tapLabel: String?,
    val onTap: (() -> Unit)?,
)

/** "Needs you" for pending kernel approvals: the count and the top item, as the Inbox lists them (D2-16j). */
internal fun kernelIslandLines(items: List<KernelApproval>): Triple<String, String, String>? {
    val top = items.firstOrNull() ?: return null
    val side = if (items.size > 1) "${items.size} approvals" else top.assignee?.takeIf { it.isNotBlank() } ?: "Approval"
    val title = top.actionSummary?.takeIf { it.isNotBlank() } ?: "An action is waiting for your answer."
    val line = listOfNotNull(KernelText.classLabel(top.actionClass), KernelText.timeLeft(top.deadlineMs), "tap to review").joinToString(" · ")
    return Triple(side, title, line)
}

/**
 * The Island strip at the top of the phone shell, under the status bar (D2 pick H: strip in the top cut-out; mockup
 * H-phone Island). Idle draws nothing.
 *
 * Shell IA D2-16j: a pending kernel approval (the Inbox's own list, [InboxStore.kernelItems] from the cloud relay)
 * wins over any bar job and shows whether or not `bar.island` is on: the flag gates the bar job system, not
 * approvals. It shows the count and the top item; a tap opens that approval ([onOpenKernel]), where Approve needs
 * DeviceAuth first ([KernelApprovalSheet]).
 *
 * Otherwise (D2-15i) it follows [BarJobs.current], the one job the bar follows, behind `bar.island` (off by default):
 * Android keeps no job list, so with several jobs live the strip shows the current one. A job waiting on approval is
 * "Needs you"; a tap opens the Inbox ([onOpenInbox]).
 */
@Composable
internal fun IslandStrip(
    kernelApprovals: List<KernelApproval>,
    onOpenInbox: () -> Unit,
    onOpenKernel: (String) -> Unit,
    /** D2-16f: the receipt for an approval just answered, or null. Shown for [RECEIPT_SHOWN_MS], then [onReceiptShown]. */
    receipt: ReceiptNotice? = null,
    onReceiptShown: () -> Unit = {},
) {
    val context = LocalContext.current
    val barOn = remember(context) { BarFlag.isOn(context) }
    val job by BarJobs.current.collectAsState()
    val j = if (barOn) job else null
    var hidden by remember(j?.jobId, j?.state) { mutableStateOf(false) }
    val jobKind = j?.let(::islandKind)
    if (jobKind == IslandKind.Done || jobKind == IslandKind.Failed) {
        LaunchedEffect(j?.jobId, j?.state) {
            kotlinx.coroutines.delay(FINISHED_SHOWN_MS)
            hidden = true
        }
    }

    if (receipt != null) {
        LaunchedEffect(receipt.receiptId) {
            kotlinx.coroutines.delay(RECEIPT_SHOWN_MS)
            onReceiptShown()
        }
    }
    val kernel = kernelIslandLines(kernelApprovals)
    val content: IslandContent = when {
        kernel != null -> {
            val top = kernelApprovals.first()
            val (side, title, line) = kernel
            IslandContent(
                kind = IslandKind.NeedsYou, head = "Needs you", side = side, title = title, line = line, steps = null,
                spoken = "Needs you. ${if (kernelApprovals.size > 1) "${kernelApprovals.size} approvals waiting" else "An approval is waiting"}. $title. Opens the approval",
                tapLabel = "Open the approval", onTap = { onOpenKernel(top.id) },
            )
        }
        // D2-16f: the record of the answer you just gave (Done look, no tap). Only when the receipt list returned a row for it.
        receipt != null -> IslandContent(
            kind = IslandKind.Done, head = "Recorded", side = listOfNotNull(receipt.decision, receipt.line).joinToString(" · "),
            title = null, line = null, steps = null,
            spoken = "Recorded. ${receipt.line}", tapLabel = null, onTap = null,
        )
        j == null || jobKind == null || hidden -> return
        else -> {
            val title = j.title.ifBlank { j.appName ?: "Job" }
            val line = j.stateLine
            if (jobKind == IslandKind.NeedsYou) {
                IslandContent(
                    kind = jobKind, head = "Needs you", side = j.botName, title = title, line = "$line · tap to review", steps = null,
                    spoken = "$title. $line. Opens your Inbox", tapLabel = "Open Inbox", onTap = onOpenInbox,
                )
            } else {
                IslandContent(
                    kind = jobKind, head = title,
                    side = j.progressLine?.takeIf { it.isNotBlank() && jobKind == IslandKind.Working } ?: line,
                    title = null, line = null,
                    steps = if (jobKind == IslandKind.Working || jobKind == IslandKind.Waiting) j.stepsReached else null,
                    spoken = "$title. $line", tapLabel = null, onTap = null,
                )
            }
        }
    }
    IslandPill(content)
}

@Composable
private fun IslandPill(content: IslandContent) {
    val context = LocalContext.current
    val kind = content.kind
    // Settings > animation scale 0 (same read as ThinkingOrb): no spring, no pulse.
    val reduceMotion = remember(context) {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
    val c = AllternitTheme.colors
    // The pill uses app tokens only: the ink colour as the surface and the page colour as its text (both themes).
    val surface = c.textPrimary
    val ink = c.bgPrimary
    val quiet = ink.copy(alpha = 0.62f)
    val onTap = content.onTap
    val tappable = onTap != null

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
                    if (onTap != null) Modifier.clickable(onClickLabel = content.tapLabel, role = Role.Button, onClick = onTap)
                    else Modifier,
                )
                .semantics(mergeDescendants = true) { contentDescription = content.spoken }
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
                    content.head,
                    color = if (kind == IslandKind.NeedsYou) dot else ink,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.width(if (kind == IslandKind.NeedsYou) 78.dp else 120.dp),
                )
                content.side?.let { Text(it, color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                content.steps?.let { Steps(it, ink) }
            }
            content.title?.let {
                Text(
                    it,
                    color = ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                    maxLines = 2, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 6.dp, bottom = 2.dp),
                )
            }
            content.line?.let { Text(it, color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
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
