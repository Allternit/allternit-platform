package com.allternit.feature.computer

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.OnBackPressedDispatcherOwner
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.LocalDockOffset
import com.allternit.core.design.LocalIsViewPreview
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.rememberReducedMotion
import com.allternit.core.design.R as DesignR
import kotlin.math.roundToInt

/*
 * ACI home cards (Shell IA 12-04 A5; DECISIONS "ACI home cards = live view previews" and "Rail Bots row + Browser
 * card"). A live card draws the real Compose screen of the view it opens, laid out in a fixed phone-sized window and
 * scaled down to the card: clipped, no touches (a blocker sits on top so the card's own tap still works), no focus,
 * semantics cleared, no Back handling, no system-bar insets, and LocalIsViewPreview = true so the screen skips intros,
 * seen flags and other on-enter actions. A front layer (big icon, dot-word name, one mono caps line) sits on a solid
 * panel over the lower part. The Browser card is drawn as a browser window, never a second live browser. Teach,
 * Files and Phones are text cards.
 */

/** The window a live preview lays its screen out in, in dp (a phone screen). */
internal const val PREVIEW_VIEW_W = 400
internal const val PREVIEW_VIEW_H = 720

/** At most this many live previews mounted at once (the ones on screen first). */
internal const val MAX_LIVE_PREVIEWS = 4

/** Views whose card is text only: nothing safe to draw (Teach takes a pending recording; Files and Phones have no screen of their own). */
internal val ACI_TEXT_ONLY_VIEWS = setOf("teach", "files", "phones")

/**
 * The real screen in a scaled, inert window. [live] false (no slot yet, or not on screen) shows the neutral fill only;
 * the front layer is drawn either way, so the card never jumps.
 */
@OptIn(ExperimentalComposeUiApi::class, ExperimentalLayoutApi::class)
@Composable
internal fun AciLivePreview(id: String, keyLine: String, live: Boolean, content: @Composable () -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val reduced = rememberReducedMotion()
    Box(modifier.fillMaxSize().clipToBounds().background(c.fillNeutral).clearAndSetSemantics {}) {
        if (live) {
            // Fade in and settle from 1.02 when the screen mounts (300 ms); at once when animations are off.
            val appear = remember { Animatable(if (reduced) 1f else 0f) }
            LaunchedEffect(Unit) { if (!reduced) appear.animateTo(1f, tween(300, easing = FastOutSlowInEasing)) }
            // A slow vertical pan (12 s each way, at most 48 dp, never past the screen's own edge); none when animations are off.
            val drift = if (reduced) null else rememberInfiniteTransition(label = "aciPreviewDrift").animateFloat(
                initialValue = 0f, targetValue = 1f,
                animationSpec = infiniteRepeatable(tween(12_000, easing = FastOutSlowInEasing), RepeatMode.Reverse),
                label = "aciPreviewDriftValue",
            )
            val density = LocalDensity.current
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val boxW = constraints.maxWidth.toFloat()
                val boxH = constraints.maxHeight.toFloat()
                val vwPx = with(density) { PREVIEW_VIEW_W.dp.toPx() }
                val scale = if (boxW > 0f) boxW / vwPx else 0f
                // A tall box (Deck, Big) gets a taller window rather than empty room under the screen.
                val vhPx = if (scale > 0f) maxOf(with(density) { PREVIEW_VIEW_H.dp.toPx() }, boxH / scale) else 0f
                val travel = if (scale > 0f) minOf(with(density) { 48.dp.toPx() }, maxOf(0f, vhPx * scale - boxH)) else 0f
                if (scale > 0f) {
                    Box(
                        Modifier
                            .layout { measurable, cons ->
                                val p = measurable.measure(Constraints.fixed(vwPx.roundToInt(), vhPx.roundToInt()))
                                layout(cons.maxWidth, cons.maxHeight) {
                                    p.placeWithLayer(0, 0) {
                                        val settle = 1.02f - 0.02f * appear.value
                                        transformOrigin = TransformOrigin(0f, 0f)
                                        scaleX = scale * settle
                                        scaleY = scale * settle
                                        alpha = appear.value
                                        translationY = if (travel >= 4f) -travel * (drift?.value ?: 0f) else 0f
                                    }
                                }
                            }
                            .focusProperties { canFocus = false; onEnter = { cancelFocusChange() } }
                            .consumeWindowInsets(WindowInsets.safeDrawing),
                    ) { AciPreviewScope { Box(Modifier.fillMaxSize().background(c.bgPrimary)) { content() } } }
                }
                // Touch blocker on top: the preview's own buttons and lists never get a touch; the card's tap still fires.
                Box(
                    Modifier.matchParentSize().pointerInput(Unit) {
                        awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial) }
                    },
                )
            }
        }
        AciFrontLayer(id, keyLine, Modifier.align(Alignment.BottomCenter).padding(10.dp))
    }
}

/**
 * What a preview's screen sees: it is a preview, its Back handlers go to a dispatcher nobody calls, and the ACI bar,
 * dock title and page menu locals are cleared so nothing registers with the real ACI header.
 */
@Composable
internal fun AciPreviewScope(content: @Composable () -> Unit) {
    val lc = LocalLifecycleOwner.current.lifecycle
    val owner = remember(lc) {
        object : OnBackPressedDispatcherOwner {
            override val onBackPressedDispatcher: OnBackPressedDispatcher = OnBackPressedDispatcher()
            override val lifecycle: Lifecycle get() = lc
        }
    }
    CompositionLocalProvider(
        LocalIsViewPreview provides true,
        LocalOnBackPressedDispatcherOwner provides owner,
        LocalAciBar provides null,
        LocalAciMenuEnd provides null,
        LocalDockLeadState provides null,
        LocalDockOffset provides null,
        com.allternit.feature.artifacts.LocalModePageMenu provides null,
        content = content,
    )
}

/** Front layer: large view icon, the name in the dot-word type, the key line in mono caps, on a solid panel. */
@Composable
internal fun AciFrontLayer(id: String, line: String, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val meta = AciViews.meta(id)
    val shape = RoundedCornerShape(14.dp)
    Row(
        modifier
            .fillMaxWidth()
            .shadow(4.dp, shape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.08f))
            .clip(shape)
            .background(c.bgPrimary)
            .border(1.dp, c.borderSubtle, shape)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(34.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            Icon(painterResource(meta.icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            // The dot-word name (the app's pixel wordmark letters); it scales down to fit a narrow card.
            PixelWordmark(height = 11.dp, suffix = meta.label.uppercase(), wordOnly = true)
            Text(
                line.uppercase(), color = c.textTertiary, fontSize = 9.5.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * The Browser card (W5e): a browser window drawn from what the browser remembers, never a live WebView. Tab strip
 * with the one tab, back / forward / reload and the URL bar, then the page: the last page's icon, title and host, or
 * the start page look (dot grid, globe, "Search or enter URL") when nothing was opened yet.
 */
@Composable
internal fun AciBrowserCardPreview(modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val page = AciBrowserRecent.current(context)
    val tabTitle = page?.let { it.title.ifEmpty { it.host.ifEmpty { it.url } } } ?: "New tab"
    Column(modifier.fillMaxSize().background(c.fillNeutral).padding(8.dp).clearAndSetSemantics {}) {
        val window = RoundedCornerShape(10.dp)
        Column(Modifier.fillMaxSize().clip(window).background(c.bgPrimary).border(1.dp, c.borderSubtle, window)) {
            // Tab strip.
            Row(Modifier.fillMaxWidth().background(c.fillNeutral).padding(start = 6.dp, top = 5.dp, end = 6.dp), verticalAlignment = Alignment.Bottom) {
                Row(
                    Modifier.weight(1f, fill = false).clip(RoundedCornerShape(topStart = 7.dp, topEnd = 7.dp)).background(c.bgPrimary)
                        .padding(horizontal = 7.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_globe), null, tint = c.textSecondary, modifier = Modifier.size(9.dp))
                    Text(tabTitle, color = c.textPrimary, fontSize = 8.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textTertiary, modifier = Modifier.padding(start = 5.dp, bottom = 5.dp).size(9.dp))
            }
            // Toolbar: back, forward, reload and the URL bar.
            Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                listOf(DesignR.drawable.ph_caret_left, DesignR.drawable.ph_caret_right, DesignR.drawable.ph_arrow_clockwise).forEach {
                    Icon(painterResource(it), null, tint = c.textTertiary, modifier = Modifier.size(9.dp))
                }
                Row(
                    Modifier.weight(1f).height(16.dp).clip(CircleShape).background(c.fillNeutral).padding(horizontal = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(painterResource(if (page != null) DesignR.drawable.ph_lock else DesignR.drawable.ph_magnifying_glass), null, tint = c.textTertiary, modifier = Modifier.size(8.dp))
                    Text(page?.url ?: "Search or enter URL", color = if (page != null) c.textSecondary else c.textTertiary, fontSize = 8.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
            // The page.
            Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                val dot = c.textPrimary.copy(alpha = 0.14f)
                Canvas(Modifier.fillMaxSize()) {
                    val step = 12.dp.toPx()
                    var y = step / 2
                    while (y < size.height) {
                        var x = step / 2
                        while (x < size.width) {
                            drawCircle(dot, radius = 0.7.dp.toPx(), center = Offset(x, y))
                            x += step
                        }
                        y += step
                    }
                }
                Column(Modifier.padding(horizontal = 10.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Box(Modifier.size(24.dp).clip(RoundedCornerShape(7.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(7.dp)), contentAlignment = Alignment.Center) {
                        Icon(painterResource(DesignR.drawable.ph_globe), null, tint = c.textSecondary, modifier = Modifier.size(13.dp))
                    }
                    if (page != null) {
                        Text(page.title.ifEmpty { page.url }, color = c.textPrimary, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(page.host, color = c.textTertiary, fontSize = 8.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    } else {
                        Text("Search or enter URL", color = c.textTertiary, fontSize = 9.sp, maxLines = 1)
                    }
                }
            }
        }
    }
}

/** A text card's body (Teach, Files, Phones, and every card in List): the blurb, then its live lines or the empty line. */
@Composable
internal fun AciCardText(id: String, lines: List<String>, note: String?, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(AciViews.meta(id).blurb, color = c.textSecondary, fontSize = 13.sp, lineHeight = 17.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
        if (lines.isNotEmpty()) Spacer(Modifier.height(2.dp))
        lines.take(4).forEach { Text(it, color = c.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        if (lines.isEmpty() && note != null) Text(note, color = c.textTertiary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}
