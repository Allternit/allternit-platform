package com.allternit.feature.computer

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs
import kotlin.math.roundToInt

/*
 * Agents wall, Android step A2 (iOS ACIAgentTile / ACIAgentReplayView; PLAN picks P3, P5, P11).
 * One tile per computer-use run: header (avatar, bot, "app · computer", status dot and word, Stop),
 * the last screen with one cursor marker, then the step line. A finished tile keeps its last frame and offers Replay.
 */

private val AVATAR_COLORS = listOf(Color(0xFFD97706), Color(0xFF6D5BD0), Color(0xFF0E7490), Color(0xFFBE185D))

/** The bot name a tile shows (iOS `displayName`). */
internal val ComputerAgent.displayName: String
    get() = agentName?.takeIf { it.isNotEmpty() } ?: botId?.takeIf { it.isNotEmpty() } ?: "Agent"

private fun ComputerAgent.statusWord() = when (status) {
    "working" -> "Working"
    "needs_you" -> "Needs you"
    "paused" -> "Paused"
    "stopped" -> "Stopped"
    "done" -> "Done"
    "failed" -> "Failed"
    else -> "Unknown"
}

private fun decodeBitmap(bytes: ByteArray): ImageBitmap? = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()

/**
 * One agent tile. [loadFrame] returns PNG bytes (auth needed, so no image loader); it runs again whenever
 * [ComputerAgent.frameStepId] changes. The old screen stays up while the next one loads.
 */
@Composable
internal fun AciAgentTile(
    agent: ComputerAgent,
    cursor: ComputerAgentCursor?,
    isStopping: Boolean,
    onStop: () -> Unit,
    onReplay: () -> Unit,
    loadFrame: suspend (ComputerAgent) -> ByteArray?,
    modifier: Modifier = Modifier,
    /** "Take over" on the needs-you banner (the existing take-control call). */
    onTakeOver: () -> Unit = {},
    isTakingOver: Boolean = false,
) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    var image by remember(agent.runId) { mutableStateOf<ImageBitmap?>(null) }
    var frameLoaded by remember(agent.runId) { mutableStateOf(false) }
    LaunchedEffect(agent.runId, agent.frameStepId) {
        val bytes = loadFrame(agent)
        val decoded = bytes?.let { withContext(Dispatchers.Default) { decodeBitmap(it) } }
        if (decoded != null) image = decoded
        frameLoaded = true
    }
    val statusColor = when (agent.status) {
        "working" -> AllternitStatic.StatusSuccess
        "needs_you", "paused" -> AllternitStatic.StatusWarning
        "failed" -> AllternitStatic.StatusError
        else -> c.textTertiary
    }
    Column(modifier.fillMaxWidth().clip(shape).background(c.bgPanel).border(1.dp, c.borderSubtle, shape).testTag("aciAgentTile")) {
        // Header (48 dp min, 12 dp inset).
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.size(24.dp).clip(CircleShape).background(AVATAR_COLORS[abs(agent.displayName.hashCode().toLong() % AVATAR_COLORS.size).toInt()]), contentAlignment = Alignment.Center) {
                Text1(agent.displayName.take(1).uppercase(), Color.White, 12, FontWeight.SemiBold)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text1(agent.displayName, c.textPrimary, 14, FontWeight.SemiBold)
                Text1(listOfNotNull(agent.app, agent.computerName).filter { it.isNotEmpty() }.joinToString(" · "), c.textSecondary, 12)
            }
            Row(Modifier.semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(statusColor))
                Text1(agent.statusWord(), c.textSecondary, 12, softWrap = false)
            }
            if (agent.isActive) {
                Box(
                    Modifier.heightIn(min = 44.dp).clickable(enabled = !isStopping, onClickLabel = "Stop ${agent.displayName}") { onStop() }.testTag("aciAgentStop"),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.heightIn(min = 32.dp).widthIn(min = 44.dp).clip(CircleShape).background(c.fillNeutral).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                        Text1(if (isStopping) "Stopping" else "Stop", if (isStopping) c.textSecondary else c.textPrimary, 13, FontWeight.Medium, softWrap = false)
                    }
                }
            }
        }
        if (agent.status == "needs_you") {
            // "Scout needs you · reason" with one Take over button (iOS needsYouBanner).
            val view = LocalView.current
            Row(Modifier.fillMaxWidth().background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 8.dp).testTag("aciAgentNeedsYou"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val reason = agent.step?.trim()?.takeIf { it.isNotEmpty() }
                androidx.compose.material3.Text("${agent.displayName} needs you" + (reason?.let { " · $it" } ?: ""), color = c.textPrimary, fontSize = 13.sp,
                    fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                Box(
                    Modifier.heightIn(min = 44.dp).widthIn(min = 44.dp)
                        .clickable(enabled = !isTakingOver, onClickLabel = "Take over from ${agent.displayName}") { Haptics.perform(view, Haptics.Kind.Tap); onTakeOver() }
                        .testTag("aciAgentTakeOver"),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.heightIn(min = 36.dp).clip(CircleShape).background(c.textPrimary).padding(horizontal = 14.dp), contentAlignment = Alignment.Center) {
                        Text1(if (isTakingOver) "Taking over" else "Take over", c.bgPrimary, 13, FontWeight.SemiBold, softWrap = false)
                    }
                }
            }
        }
        // Frame, 16:10, hairlines top and bottom.
        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
        Box(Modifier.fillMaxWidth().aspectRatio(16f / 10f).background(c.fillNeutral).clip(RoundedCornerShape(0.dp))) {
            val img = image
            if (img != null) {
                BoxWithConstraints(Modifier.fillMaxSize()) {
                    Image(img, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                    if (cursor != null) {
                        // iOS centres the arrow on (x*w + 6, y*h + 8); the marker is 18 dp.
                        Icon(
                            painterResource(DesignR.drawable.ph_cursor_click), null, tint = c.textPrimary,
                            modifier = Modifier.size(18.dp).offset(maxWidth * cursor.x + 6.dp - 9.dp, maxHeight * cursor.y + 8.dp - 9.dp),
                        )
                    }
                }
            } else {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Text1(if (frameLoaded) "No screen yet" else "Waiting for the first screen", c.textSecondary, 13, textAlign = TextAlign.Center)
                }
            }
            if (!agent.isActive && img != null) {
                Row(Modifier.align(Alignment.BottomEnd).padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.height(24.dp).clip(CircleShape).background(c.bgPanel).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
                        Text1("Last frame", c.textSecondary, 11)
                    }
                    val view = LocalView.current
                    Box(
                        Modifier.heightIn(min = 32.dp).widthIn(min = 44.dp).clip(CircleShape).background(c.bgPanel).border(1.dp, c.borderSubtle, CircleShape)
                            .clickable(onClickLabel = "Replay ${agent.displayName}") { Haptics.perform(view, Haptics.Kind.Tap); onReplay() }
                            .padding(horizontal = 12.dp).testTag("aciAgentReplay"),
                        contentAlignment = Alignment.Center,
                    ) { Text1("Replay", c.textPrimary, 13, FontWeight.Medium) }
                }
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
        // Step line (36 dp).
        val step = agent.step
        val line = if (step.isNullOrEmpty()) "Starting" else if (agent.stepCount > 0) "Step ${agent.stepCount} · $step" else step
        Box(Modifier.fillMaxWidth().height(36.dp).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
            Text1(line, c.textSecondary, 13)
        }
    }
}

/** One-line text with the tile's defaults. */
@Composable
private fun Text1(text: String, color: Color, size: Int, weight: FontWeight? = null, softWrap: Boolean = true, textAlign: TextAlign? = null) {
    androidx.compose.material3.Text(text, color = color, fontSize = size.sp, fontWeight = weight, maxLines = 1, overflow = TextOverflow.Ellipsis, softWrap = softWrap, textAlign = textAlign)
}

private fun dataUrlBitmap(url: String?): ImageBitmap? {
    val b64 = url?.substringAfter("base64,", "")?.takeIf { it.isNotEmpty() } ?: return null
    return runCatching { decodeBitmap(Base64.decode(b64, Base64.DEFAULT)) }.getOrNull()
}

private sealed interface ReplayPhase {
    data object Loading : ReplayPhase
    data object Failed : ReplayPhase
    data class Ready(val steps: List<ComputerAgentStep>) : ReplayPhase
}

/** Replay sheet (iOS ACIAgentReplayView): scrub the steps of one run with a slider or Previous / Next. Thumbnails ride along with the step list. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciAgentReplaySheet(agent: ComputerAgent, loadSteps: suspend (ComputerAgent) -> ComputerAgentSteps, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    var phase by remember { mutableStateOf<ReplayPhase>(ReplayPhase.Loading) }
    var index by remember { mutableIntStateOf(0) }
    suspend fun load() {
        phase = ReplayPhase.Loading
        phase = try {
            val steps = loadSteps(agent).steps
            index = (steps.size - 1).coerceAtLeast(0)
            ReplayPhase.Ready(steps)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            ReplayPhase.Failed
        }
    }
    LaunchedEffect(agent.runId) { load() }
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = c.bgPrimary, shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)) {
        Column(Modifier.fillMaxWidth().padding(bottom = 24.dp).testTag("aciAgentReplaySheet")) {
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text1("Replay", c.textPrimary, 17, FontWeight.SemiBold)
                    Text1(listOfNotNull(agent.displayName, agent.app).joinToString(" · "), c.textSecondary, 13)
                }
                Box(Modifier.size(44.dp).clip(CircleShape).clickable(onClickLabel = "Close") { onDismiss() }, contentAlignment = Alignment.Center) {
                    Icon(painterResource(DesignR.drawable.ph_x), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
                }
            }
            when (val p = phase) {
                ReplayPhase.Loading -> ReplayNote("Loading steps…")
                ReplayPhase.Failed -> Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ReplayNote("Couldn't load the steps.")
                    AciPillButton("Try again", "aciAgentReplayRetry") { scope.launch { load() } }
                }
                is ReplayPhase.Ready -> if (p.steps.isEmpty()) ReplayNote("This run has no recorded steps.") else {
                    val steps = p.steps
                    val current = steps.getOrNull(index)
                    val thumb = remember(current?.id) { dataUrlBitmap(current?.thumbnail) }
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        val frameShape = RoundedCornerShape(12.dp)
                        Box(Modifier.fillMaxWidth().aspectRatio(16f / 10f).clip(frameShape).background(c.fillNeutral).border(1.dp, c.borderSubtle, frameShape), contentAlignment = Alignment.Center) {
                            if (thumb != null) Image(thumb, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
                            else Text1("No screen for this step", c.textSecondary, 13)
                        }
                        androidx.compose.material3.Text(
                            "Step ${index + 1} of ${steps.size} · ${current?.label.orEmpty()}",
                            color = c.textPrimary, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.fillMaxWidth(),
                        )
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            ReplayStepButton(DesignR.drawable.ph_caret_left, "Previous step", index > 0) { Haptics.perform(view, Haptics.Kind.Tap); index-- }
                            Slider(
                                value = index.toFloat(),
                                onValueChange = { v -> val i = v.roundToInt(); if (i != index) { Haptics.perform(view, Haptics.Kind.Tap); index = i } },
                                valueRange = 0f..(steps.size - 1).coerceAtLeast(1).toFloat(),
                                steps = (steps.size - 2).coerceAtLeast(0),
                                enabled = steps.size > 1,
                                colors = SliderDefaults.colors(thumbColor = c.textPrimary, activeTrackColor = c.textPrimary, inactiveTrackColor = c.fillNeutral),
                                modifier = Modifier.weight(1f).testTag("aciAgentReplaySlider").semantics {
                                    contentDescription = "Step"
                                    stateDescription = "${index + 1} of ${steps.size}"
                                },
                            )
                            ReplayStepButton(DesignR.drawable.ph_caret_right, "Next step", index < steps.size - 1) { Haptics.perform(view, Haptics.Kind.Tap); index++ }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReplayNote(text: String) {
    androidx.compose.material3.Text(
        text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(vertical = 40.dp),
    )
}

@Composable
private fun ReplayStepButton(icon: Int, label: String, enabled: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.size(44.dp).clip(CircleShape).background(c.fillNeutral).clickable(enabled = enabled, onClickLabel = label) { onClick() }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), null, tint = if (enabled) c.textPrimary else c.textTertiary, modifier = Modifier.size(14.dp)) }
}
