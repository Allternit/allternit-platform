package com.allternit.feature.artifacts

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.zIndex
import com.allternit.core.design.DockingBlockTitle
import com.allternit.core.design.dockDescription
import com.allternit.core.design.LocalDockOffset
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.barSubtitleAllowed
import com.allternit.core.design.dockLeadAnchor
import com.allternit.core.design.dockTrailAnchor
import androidx.compose.ui.layout.positionInParent
import com.allternit.core.api.launchDeleteBound as launch
import kotlin.math.roundToInt
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.GlassPill
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR

/*
 * The library chrome both wave D modules share (iOS LibrarySectionChrome / ProjectsChrome and the
 * PhoneHeader the shell uses): a 52dp header with a leading back, a title (docked at the leading edge when the page
 * scrolls, CONTRACT A1) and trailing 44dp buttons; an inline-bar sheet; a pill segment row; a search field; a spinner.
 */

/**
 * A docking block title for a header: a zero-size layer (put it first in a TopStart Box) that draws the page-sized
 * [DockingBlockTitle] overlay in window coordinates, so the big title sits in the page under the bar and spells into
 * the bar at its leading edge (after the control marked with [dockLeadAnchor], else 16 dp) as [scrollOffset] grows.
 * It never takes touches. [barSubtitle] (CONTRACT A1, D1) is the explicit one-line bar subtitle; it is never taken
 * from [description]. With no [description] it is also the resting grey line under the big title.
 */
@Composable
fun DockTitleLayer(
    title: String,
    scrollOffset: () -> Float,
    modifier: Modifier = Modifier,
    barCenter: Dp = com.allternit.core.design.DockSpec.BAR_CENTER.dp,
    top: Dp = com.allternit.core.design.DockSpec.TOP.dp,
    label: String? = null,
    /** The grey line under the big title; fades and drifts with the scroll but is visible at rest. */
    description: String? = null,
    /** One line, at most 24 characters, under the docked title (e.g. "4 waiting"). Longer text is not shown. */
    barSubtitle: String? = null,
) {
    var originX by remember { mutableIntStateOf(0) }
    var originY by remember { mutableIntStateOf(0) }
    val cfg = LocalConfiguration.current
    val density = LocalDensity.current
    val w = (cfg.screenWidthDp * density.density).roundToInt()
    val h = (cfg.screenHeightDp * density.density).roundToInt()
    Box(
        modifier
            .onGloballyPositioned { c ->
                val p = c.positionInWindow()
                originX = p.x.roundToInt(); originY = p.y.roundToInt()
            }
            .layout { m, _ ->
                val placeable = m.measure(Constraints.fixed(w, h))
                layout(0, 0) { placeable.place(IntOffset(-originX, -originY)) }
            },
    ) {
        DockingBlockTitle(title, scrollOffset, barCenter, Modifier, top, markLabel = label, barSubtitle = barSubtitle)
        // D1: the page's description, else the bar subtitle as the resting grey line (hidden from a11y: the
        // title's label already carries it).
        val restLine = description?.takeIf { it.isNotEmpty() } ?: barSubtitle?.takeIf { barSubtitleAllowed(it) }
        if (restLine != null) {
            val ds = com.allternit.core.design.DockSpec
            val lines = com.allternit.core.design.wrapLines(title).size.coerceAtLeast(1)
            Text(
                restLine, color = AllternitTheme.colors.textSecondary, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .padding(start = ds.LEFT.dp, end = ds.LEFT.dp, top = (top.value + lines * ds.LG + 6f).dp)
                    .dockDescription(scrollOffset)
                    .semantics { contentDescription = "" },
            )
        }
    }
}

/** Phone top bar (iOS PhoneHeader), the same metrics as :feature:shell's. */
@Composable
fun LibraryHeader(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)?,
    backTag: String = "shellBack",
    leading: (@Composable () -> Unit)? = null,
    /** iOS glass chrome: the menu in a round glass button, the trailing actions in one glass capsule. */
    glass: Boolean = false,
    /** A mode's landing: its pixel wordmark sits centred in the bar instead of [title] (iOS PhoneHeader wordmark). */
    titleContent: (@Composable () -> Unit)? = null,
    /** The docked bar subtitle (CONTRACT A1, D1): explicit only, never [subtitle]. One line, at most 24 characters. */
    barSubtitle: String? = null,
    /**
     * Opt-in (default none, every other screen unchanged): content centred in the bar while the page is at rest, in the
     * docking path only (a view with a [LocalDockOffset]), e.g. the bot chat's bot pill. The caller drops it once docked,
     * so the docked title has the bar to itself.
     */
    centerContent: (@Composable () -> Unit)? = null,
    /** The view's icons (at most 3, SPEC batch 2 table 2). They sit in one white capsule on the right. */
    trailing: @Composable () -> Unit = {},
) {
    // Docks only when a screen gave a scroll (ProvideDockScroll); with no provider this is the plain bar.
    val offset = LocalDockOffset.current
    if (titleContent != null) {
        LibraryHeaderRow(title, null, onBack, backTag, leading, glass, trailing, titleContent = titleContent)
    } else if (offset != null && title.isNotBlank()) {
        Box(Modifier.fillMaxWidth().zIndex(1f)) {
            DockTitleLayer(
                title, offset, label = if (subtitle.isNullOrEmpty()) null else "$title, $subtitle",
                description = subtitle, barSubtitle = barSubtitle,
            )
            LibraryHeaderRow(title, null, onBack, backTag, leading, glass, trailing, showTitle = false, centerContent = centerContent)
        }
    } else {
        LibraryHeaderRow(title, subtitle, onBack, backTag, leading, glass, trailing)
    }
}

/**
 * The 52dp bar. With [showTitle] false (a docked title) the title slot stays empty: the overlay draws the title at the
 * leading edge, 12 dp after the leading control, which reports its edge with [dockLeadAnchor].
 */
@Composable
private fun LibraryHeaderRow(
    title: String,
    subtitle: String?,
    onBack: (() -> Unit)?,
    backTag: String,
    leading: (@Composable () -> Unit)?,
    glass: Boolean,
    trailing: @Composable () -> Unit,
    showTitle: Boolean = true,
    titleContent: (@Composable () -> Unit)? = null,
    centerContent: (@Composable () -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    // SPEC batch 2 (the iOS Artifacts standard): the menu (or back) in a round glass button on the left, the title /
    // wordmark left-aligned beside it, and the view's icons in one white capsule on the right. [glass] is kept for
    // callers and ignored.
    Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        // The anchor sits on the control itself so the docked title starts after it.
        when {
            leading != null -> Box(Modifier.dockLeadAnchor()) { leading() }
            onBack != null -> Box(Modifier.dockLeadAnchor()) { PhoneBackButton(backTag, onBack) }
        }
        Column(Modifier.weight(1f).padding(start = 10.dp), horizontalAlignment = Alignment.Start) {
            if (titleContent != null) Box(Modifier.semantics(mergeDescendants = true) { heading() }) { titleContent() }
            else if (centerContent != null) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { centerContent() }
            else if (showTitle) Text(
                title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.2).sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() },
            )
            if (!subtitle.isNullOrEmpty()) Text(subtitle, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        HeaderCapsule(Modifier.dockTrailAnchor()) { trailing() }
    }
}

/** The ‹ back in a round glass button (the same 40 dp glass circle as the shell's ☰). */
@Composable
fun PhoneBackButton(testTag: String = "shellBack", onBack: () -> Unit) {
    com.allternit.core.design.GlassCircleButton(onClick = onBack, contentDescription = "Back", modifier = Modifier.testTag(testTag)) {
        Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = AllternitTheme.colors.textPrimary, modifier = Modifier.size(20.dp))
    }
}

/**
 * The white capsule on the right of the phone top bar (iOS PhoneHeader trailing glass): the view's icons in one row, at
 * most 3. Draws nothing when [content] emits nothing. Put [Modifier.dockTrailAnchor] on it so a docked title stops
 * before it.
 */
@Composable
fun HeaderCapsule(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val dark = com.allternit.core.design.PolishGlass.isDark()
    val shape = CircleShape
    androidx.compose.ui.layout.Layout(
        content = content,
        modifier = modifier
            .shadow(6.dp, shape, ambientColor = Color.Black.copy(alpha = if (dark) .35f else .08f), spotColor = Color.Black.copy(alpha = if (dark) .35f else .12f))
            .clip(shape)
            .background(com.allternit.core.design.PolishGlass.fill())
            .border(BorderStroke(1.dp, com.allternit.core.design.PolishGlass.border()), shape),
    ) { measurables, constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val placeables = measurables.map { it.measure(loose) }
        if (placeables.isEmpty() || placeables.all { it.width == 0 }) return@Layout layout(0, 0) {}
        val pad = 2.dp.roundToPx()
        val h = maxOf(44.dp.roundToPx(), placeables.maxOf { it.height })
        val w = placeables.sumOf { it.width } + pad * 2
        layout(w, h) {
            var x = pad
            placeables.forEach { p -> p.placeRelative(x, (h - p.height) / 2); x += p.width }
        }
    }
}

/** One page in a mode's pages menu (the drawer rail row's id, label, glyph and destination). */
data class ModePage(val id: String, val label: String, val icon: Int, val onClick: () -> Unit)

/** The open main mode's pages and which one is on screen ([currentId], a [ModePage.id]), provided by the shell. */
data class ModePageMenu(val pages: List<ModePage>, val currentId: String?)

/** The pages of the open main mode (Home, Bots, Code, ACI), provided by the shell. Null outside the four mode homes. */
val LocalModePageMenu = androidx.compose.runtime.compositionLocalOf<ModePageMenu?> { null }

private val PAGE_ROW_H = 44.dp

/**
 * The Pages button (stacked-pages glyph, SPEC batch 2): it opens the mode's pages with the CURRENT page highlighted;
 * a pick slides the highlight to that row, then the menu closes and navigates (picking the current page goes there too).
 * [extra] adds rows under a divider (Home's "Run on my phone", Bots options); each calls dismiss.
 */
@Composable
fun ModePagesButton(extra: (@Composable (dismiss: () -> Unit) -> Unit)? = null) {
    val menu = LocalModePageMenu.current
    val pages = menu?.pages.orEmpty()
    if (pages.isEmpty() && extra == null) return
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val reduce = android.provider.Settings.Global.getFloat(LocalContext.current.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    val current = pages.indexOfFirst { it.id == menu?.currentId }
    var open by remember { mutableStateOf(false) }
    var picked by remember { mutableIntStateOf(-1) }
    val y = remember { androidx.compose.animation.core.Animatable(0f) }
    androidx.compose.runtime.LaunchedEffect(open, current) { if (open && picked < 0) y.snapTo(current.coerceAtLeast(0).toFloat()) }
    Box {
        LibraryIconButton(DesignR.drawable.pages_stack, "Pages", "modePagesButton", iconSize = 21) { picked = -1; open = true }
        androidx.compose.material3.DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
            Box(Modifier.width(236.dp).padding(horizontal = 6.dp)) {
                // Item 56 (11-30): the selected row is the mode switcher's glass lens (a capsule inset 4/3dp), not a filled strip.
                if (current >= 0 || picked >= 0) Box(
                    Modifier.layout { m, cons ->
                        val p = m.measure(cons)
                        layout(p.width, p.height) { p.place(0, (y.value * PAGE_ROW_H.toPx()).roundToInt()) }
                    }.fillMaxWidth().height(PAGE_ROW_H).padding(horizontal = 4.dp, vertical = 3.dp).modeGlassLens(),
                )
                Column(Modifier.fillMaxWidth()) {
                    pages.forEachIndexed { i, page ->
                        val on = if (picked >= 0) i == picked else i == current
                        Row(
                            Modifier.fillMaxWidth().height(PAGE_ROW_H).clip(RoundedCornerShape(12.dp)).testTag("modePage_${page.id}")
                                .clickable(enabled = picked < 0, role = Role.Button) {
                                    Haptics.perform(view, Haptics.Kind.Tap)
                                    picked = i
                                    scope.launch {
                                        if (!reduce && i != current) {
                                            launch { y.animateTo(i.toFloat(), androidx.compose.animation.core.spring(dampingRatio = 0.85f, stiffness = 600f)) }
                                            kotlinx.coroutines.delay(220)
                                        } else y.snapTo(i.toFloat())
                                        open = false
                                        page.onClick()
                                    }
                                }
                                .semantics { selected = on; contentDescription = page.label }
                                .padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(painterResource(page.icon), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
                            Text(page.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
            if (extra != null) {
                if (pages.isNotEmpty()) androidx.compose.material3.HorizontalDivider(color = c.borderSubtle, modifier = Modifier.padding(vertical = 4.dp))
                extra { open = false }
            }
        }
    }
}

/**
 * The mode switcher's liquid lens (ModeOrb's OrbPill lens values): a clear capsule with a soft shadow, a top-left
 * highlight and a white rim; no fill, no blur. The pages menu and the Shelves sheet mark their selected row with it.
 */
@Composable
fun Modifier.modeGlassLens(): Modifier {
    val dark = com.allternit.core.design.PolishGlass.isDark()
    return this
        .shadow(6.dp, CircleShape, ambientColor = Color.Black.copy(alpha = if (dark) 0.35f else 0.16f), spotColor = Color.Black.copy(alpha = if (dark) 0.35f else 0.16f))
        .clip(CircleShape)
        .drawBehind {
            drawRect(
                androidx.compose.ui.graphics.Brush.radialGradient(
                    0f to Color.White.copy(alpha = 0.55f),
                    0.45f to Color.Transparent,
                    center = androidx.compose.ui.geometry.Offset(size.width * 0.28f, size.height * 0.12f),
                    radius = size.width * 0.6f,
                ),
            )
        }
        .border(BorderStroke(1.dp, Color.White.copy(alpha = if (dark) 0.14f else 0.55f)), CircleShape)
}

/** The iOS glass surface the Projects and Artifacts bars share: a soft white fill with a hairline border and a light shadow. */
@Composable
fun Modifier.glassSurface(shape: androidx.compose.ui.graphics.Shape): Modifier {
    val c = AllternitTheme.colors
    return this.shadow(4.dp, shape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.08f))
        .clip(shape).background(c.bgPanel.copy(alpha = 0.92f)).border(BorderStroke(0.5.dp, c.borderSubtle), shape)
}

/** The floating "New artifact" / "New project" glass pill with a "+". */
@Composable
fun LibraryNewButton(label: String, testTag: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    GlassPill(onClick = onClick, modifier = modifier.testTag(testTag), height = 50.dp, contentPadding = PaddingValues(horizontal = 22.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
            Text(label, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

/**
 * The mode orb's centre above the navigation bar on a view without a composer (11-30 item 50): the shell's orb line
 * (ComposerOrbLineBottom, 96dp) + ComposerOrbs' 8dp bottom padding + half the 41dp orb (ModeHubSpec.ORB_DP). The
 * shell draws that orb with navigation-bar padding only, so the keyboard covers both rather than moving either.
 */
val LibraryOrbLineCenter: Dp = 124.5.dp

private val NewPillHeight = 46.dp

/**
 * The dark "+ New ..." pill, bottom-right, for views without a composer (iOS PhoneNewPill). Its centre sits on the mode
 * orb's centre (item 50): [orbCenter] is that centre's height above the Box's bottom (after the navigation bar), the
 * shell's [LibraryOrbLineCenter] by default; a page that ends above its own orb row passes a negative value. Slides down
 * and fades while the page scrolls down ([hidden], from [rememberScrollHidden]) and returns on scroll up. Place it in a
 * Box over the page.
 */
@Composable
fun BoxScope.LibraryNewPill(label: String, testTag: String, hidden: Boolean = false, modifier: Modifier = Modifier, orbCenter: Dp = LibraryOrbLineCenter, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val lift = orbCenter - NewPillHeight / 2
    androidx.compose.animation.AnimatedVisibility(
        visible = !hidden,
        modifier = Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(end = 16.dp).offset { IntOffset(0, -lift.roundToPx()) },
        enter = androidx.compose.animation.fadeIn() + androidx.compose.animation.slideInVertically { it },
        exit = androidx.compose.animation.fadeOut() + androidx.compose.animation.slideOutVertically { it },
    ) {
        Row(
            modifier.height(NewPillHeight).shadow(8.dp, CircleShape).clip(CircleShape).background(c.textPrimary).testTag(testTag)
                .clickable(role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
                .padding(horizontal = 18.dp).semantics { contentDescription = label },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.bgPrimary, modifier = Modifier.size(14.dp))
            Text(label, color = c.bgPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

/**
 * One Filter menu that grows out of its round button (iOS PhoneFilterMenu, I10): the button's shape stretches into the
 * menu (spring, about 0.25 s), the rows fade in, and it shrinks back on close. No blur behind; a tap outside closes it.
 * Put it in the header's trailing slot. [activeIcon] (a drawable) shows on the accent fill while a Type is picked; [dot]
 * adds the small accent dot (Who is not All). [content] holds [LibraryFilterTitle] / [LibraryFilterRow] rows and scrolls.
 */
@Composable
fun LibraryFilterMenu(
    open: Boolean,
    onOpenChange: (Boolean) -> Unit,
    label: String,
    testTag: String,
    activeIcon: Int? = null,
    dot: Boolean = false,
    menuWidth: Dp = 248.dp,
    maxMenuHeight: Dp = 440.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val density = LocalDensity.current
    val reduce = android.provider.Settings.Global.getFloat(LocalContext.current.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    val p by androidx.compose.animation.core.animateFloatAsState(
        if (open) 1f else 0f,
        if (reduce) androidx.compose.animation.core.tween(150)
        else androidx.compose.animation.core.spring(dampingRatio = 0.8f, stiffness = 520f), label = "filterMenu",
    )
    val coral = activeIcon != null
    val shape = RoundedCornerShape(22.dp)
    Box(Modifier.size(44.dp)) {
        // The in-place button: keeps the layout slot and the tap target; the popup draws over it while open or closing.
        Box(
            Modifier.size(44.dp).clip(CircleShape).testTag(testTag)
                .clickable(role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onOpenChange(true) }
                .semantics { contentDescription = label },
            contentAlignment = Alignment.Center,
        ) {
            if (coral) Box(Modifier.size(32.dp).clip(CircleShape).background(c.accentPrimary), contentAlignment = Alignment.Center) {
                Icon(painterResource(activeIcon!!), null, tint = Color.White, modifier = Modifier.size(18.dp))
            } else Icon(painterResource(DesignR.drawable.ph_sliders_horizontal), null, tint = c.textPrimary, modifier = Modifier.size(22.dp))
            if (dot) Box(Modifier.align(Alignment.TopEnd).padding(top = 7.dp, end = 7.dp).size(8.dp).clip(CircleShape).background(c.accentPrimary).border(BorderStroke(1.5.dp, c.bgPrimary), CircleShape))
        }
        if (open || p > 0.01f) {
            androidx.compose.ui.window.Popup(
                alignment = Alignment.TopEnd,
                onDismissRequest = { onOpenChange(false) },
                properties = androidx.compose.ui.window.PopupProperties(focusable = true),
            ) {
                val btn = with(density) { 44.dp.roundToPx() }
                val fill = if (coral) androidx.compose.ui.graphics.lerp(c.accentPrimary, c.bgPanel, p.coerceIn(0f, 1f)) else c.bgPanel
                Box(
                    Modifier.shadow((2 + 14 * p.coerceIn(0f, 1f)).dp, shape, ambientColor = Color.Black.copy(alpha = 0.2f), spotColor = Color.Black.copy(alpha = 0.2f))
                        .clip(shape).background(fill).border(BorderStroke(0.5.dp, c.borderSubtle), shape),
                ) {
                    Column(
                        Modifier
                            .layout { m, cons ->
                                val w = menuWidth.roundToPx()
                                val pl = m.measure(Constraints(minWidth = w, maxWidth = w, maxHeight = maxMenuHeight.roundToPx()))
                                val k = p.coerceIn(0f, 1.2f)
                                val ow = (btn + (pl.width - btn) * k).roundToInt().coerceAtLeast(btn)
                                val oh = (btn + (pl.height - btn) * k).roundToInt().coerceAtLeast(btn)
                                layout(ow, oh) { pl.place(ow - pl.width, 0) }
                            }
                            .graphicsLayer { alpha = ((p - 0.35f) / 0.5f).coerceIn(0f, 1f) }
                            .verticalScroll(rememberScrollState())
                            .padding(horizontal = 8.dp, vertical = 10.dp)
                            .semantics { contentDescription = label },
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        // SPEC batch 2: every option closes its menu ([LibraryFilterRow] calls this after its action).
                        CompositionLocalProvider(LocalFilterMenuClose provides { onOpenChange(false) }) { content() }
                    }
                }
            }
        }
    }
}

/**
 * Bottom content padding for a scrolling list screen the mode orb floats over: the orb's line offset (96dp,
 * ComposerOrbLineBottom in the shell) plus its height (41dp, ModeHubSpec.ORB_DP) plus a 15dp margin, so the last
 * item and the empty-state card clear it.
 */
val LibraryOrbClearance: Dp = 152.dp

/** Closes the [LibraryFilterMenu] around a row; every row calls it after its action. */
val LocalFilterMenuClose = androidx.compose.runtime.staticCompositionLocalOf<() -> Unit> { {} }

/** A group title in [LibraryFilterMenu]. */
@Composable
fun LibraryFilterTitle(text: String) {
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(start = 10.dp, top = 8.dp, bottom = 2.dp))
}

/** A single-select row in [LibraryFilterMenu]: a check slot, the icon, the title. */
@Composable
fun LibraryFilterRow(title: String, icon: Int, selected: Boolean, testTag: String, tinted: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val close = LocalFilterMenuClose.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 40.dp).clip(RoundedCornerShape(12.dp)).testTag(testTag)
            .clickable(role = Role.RadioButton) { Haptics.perform(view, Haptics.Kind.Tap); onClick(); close() }
            .semantics { this.selected = selected; contentDescription = title }
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(16.dp)) { if (selected) Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.textPrimary, modifier = Modifier.size(16.dp)) }
        // Full-colour artwork (the deck kind icons) keeps its own colours; line icons take the muted tint.
        Icon(painterResource(icon), null, tint = if (tinted) c.textSecondary else Color.Unspecified, modifier = Modifier.size(18.dp))
        Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** True while the grid scrolls down, false on scroll up (drives [LibraryNewPill]'s hide). */
@Composable
fun rememberScrollHidden(state: androidx.compose.foundation.lazy.grid.LazyGridState): Boolean {
    var hidden by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(state) {
        var last = 0
        androidx.compose.runtime.snapshotFlow { state.firstVisibleItemIndex * 100000 + state.firstVisibleItemScrollOffset }.collect { p ->
            if (p > last + 8) hidden = true else if (p < last - 8) hidden = false
            last = p
        }
    }
    return hidden
}

/**
 * The top search field (iOS phoneTopSearch, the Bots pattern): it drops in under the status bar in the header's slot,
 * the keyboard comes up, and Cancel closes it. Show it in place of the [LibraryHeader] while searching; the page below
 * keeps its place, one row down from the bar. [onCancel] must clear the query and close.
 */
@Composable
fun LibraryTopSearch(visible: Boolean, query: String, placeholder: String, testTag: String, onCancel: () -> Unit, onSubmit: ((String) -> Unit)? = null, onChange: (String) -> Unit) {
    val c = AllternitTheme.colors
    androidx.compose.animation.AnimatedVisibility(
        visible = visible,
        enter = androidx.compose.animation.slideInVertically { -it } + androidx.compose.animation.fadeIn(),
        exit = androidx.compose.animation.slideOutVertically { -it } + androidx.compose.animation.fadeOut(),
    ) {
        val focus = remember { androidx.compose.ui.focus.FocusRequester() }
        val keyboard = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
        androidx.compose.runtime.LaunchedEffect(Unit) { runCatching { focus.requestFocus() }; keyboard?.show() }
        Row(Modifier.fillMaxWidth().height(52.dp).background(c.bgPrimary).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            LibrarySearchField(query, placeholder, testTag, Modifier.weight(1f).focusRequester(focus), onSubmit = onSubmit, onChange = onChange)
            Text(
                "Cancel", color = c.textPrimary, fontSize = 16.sp,
                modifier = Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) { keyboard?.hide(); onCancel() }.testTag("topSearchCancel").wrapContentHeight(Alignment.CenterVertically),
            )
        }
    }
}

/** A 44dp round icon button (iOS PhoneIconButton). */
@Composable
fun LibraryIconButton(icon: Int, label: String, testTag: String? = null, tint: Color? = null, iconSize: Int = 22, enabled: Boolean = true, localCancellationKey: String? = null, onClick: () -> Unit) {
    if (listOf("Remove", "Delete", "Forget", "Disconnect", "Revoke", "Unpair").any { label.startsWith(it, ignoreCase = true) }) {
        var armed by remember(label) { mutableStateOf(false) }
        Box {
            androidx.compose.material3.IconButton(enabled = enabled, onClick = { armed = true }, modifier = Modifier.then(if (testTag != null) Modifier.testTag(testTag) else Modifier).semantics { contentDescription = label }) {
                Icon(painterResource(icon), null, tint = tint ?: AllternitTheme.colors.textPrimary, modifier = Modifier.size(iconSize.dp))
            }
            androidx.compose.material3.DropdownMenu(expanded = armed, onDismissRequest = { armed = false }) {
                if (localCancellationKey != null) com.allternit.core.design.LocalDeleteAction(label, localCancellationKey, Modifier.width(260.dp), enabled = enabled && armed) { if (armed) { armed = false; onClick() } }
                else com.allternit.core.design.HoldButton("Hold to ${label.lowercase()}", "${testTag ?: "iconDelete"}Hold", Modifier.width(260.dp), danger = true, enabled = enabled) { armed = false; onClick() }
            }
        }
        return
    }
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        Modifier.size(44.dp).clip(CircleShape)
            .then(if (testTag != null) Modifier.testTag(testTag) else Modifier)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(icon), null, tint = if (enabled) (tint ?: c.textPrimary) else c.textTertiary, modifier = Modifier.size(iconSize.dp))
    }
}

/** A text action in a sheet's top bar (iOS toolbar Cancel / Done / Save). */
data class LibrarySheetAction(val title: String, val enabled: Boolean = true, val bold: Boolean = false, val testTag: String? = null, val onClick: () -> Unit)

/**
 * A sheet with an iOS NavigationStack inline bar (grabber, title, leading and trailing text actions).
 *
 * [dockScroll] (T9): pass the sheet content's scroll offset in dp (`rememberDockOffset(state)`) and the title docks
 * into this header bar as the content scrolls; the scrolling content starts under the bar and leaves room for the big
 * title itself. It is deliberately not read from LocalDockOffset, which a screen behind the sheet may have provided.
 * Null (the default) is the plain static title. The docked title lands at the bar's leading edge, after the [leading]
 * action; [barSubtitle] (CONTRACT A1, D1) is its optional one-line subtitle.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibrarySheet(
    title: String,
    testTag: String,
    onDismiss: () -> Unit,
    leading: LibrarySheetAction? = null,
    trailing: LibrarySheetAction? = null,
    dockScroll: (() -> Float)? = null,
    barSubtitle: String? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = AllternitTheme.colors
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        containerColor = c.bgPrimary,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
        dragHandle = null,
    ) {
        if (dockScroll != null && title.isNotBlank()) {
            // Bar centre = the action row centre (8 grabber pad + 5 + 4 + 22); the bar is twice that tall.
            // The sheet gets its own lead state: a screen behind it may have provided one (LocalDockLeadState),
            // and the sheet's Cancel must not move that screen's docked title.
            val sheetLead = remember { DockLeadState() }
            CompositionLocalProvider(LocalDockLeadState provides sheetLead) {
                Box(Modifier.fillMaxWidth().navigationBarsPadding().testTag(testTag)) {
                    Column(Modifier.fillMaxWidth()) {
                        Spacer(Modifier.height(SHEET_DOCK_BAR_CENTER.dp * 2))
                        content()
                    }
                    // N15: a solid page-colour bar behind the grabber, actions and docked title, with a hairline once
                    // the content has scrolled, so scrolled content never shows through the X / title row.
                    Box(Modifier.fillMaxWidth().height((SHEET_DOCK_BAR_CENTER * 2).dp).background(c.bgPrimary)) {
                        Box(
                            Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(1.dp).background(c.borderSubtle)
                                .graphicsLayer { alpha = (dockScroll() / 12f).coerceIn(0f, 1f) },
                        )
                    }
                    DockTitleLayer(
                        title, dockScroll, barCenter = SHEET_DOCK_BAR_CENTER.dp, top = (SHEET_DOCK_BAR_CENTER * 2 + 10).dp,
                        barSubtitle = barSubtitle,
                    )
                    Column(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Box(Modifier.width(36.dp).height(5.dp).clip(CircleShape).background(c.borderStrong))
                        Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            leading?.let { SheetText(it, Modifier.dockLeadAnchor()) }
                            Spacer(Modifier.weight(1f))
                            trailing?.let { SheetText(it) }
                        }
                    }
                }
            }
        } else Column(Modifier.fillMaxWidth().navigationBarsPadding().testTag(testTag)) {
            Column(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, top = 8.dp, bottom = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Box(Modifier.width(36.dp).height(5.dp).clip(CircleShape).background(c.borderStrong))
                Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) {
                    Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        leading?.let { SheetText(it) }
                        Spacer(Modifier.weight(1f))
                        trailing?.let { SheetText(it) }
                    }
                }
            }
            content()
        }
    }
}

private const val SHEET_DOCK_BAR_CENTER = 39

@Composable
private fun SheetText(a: LibrarySheetAction, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Box(
        modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp))
            .then(if (a.testTag != null) Modifier.testTag(a.testTag) else Modifier)
            .clickable(enabled = a.enabled, role = Role.Button, onClick = a.onClick)
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(a.title, color = if (a.enabled) c.textPrimary else c.textTertiary, fontSize = 16.sp, fontWeight = if (a.bold) FontWeight.SemiBold else FontWeight.Normal)
    }
}

/**
 * A row of pills, one selected (iOS LibrarySectionChrome segment / filter chips). The dark highlight is one shape that
 * slides (position and width, spring) from the old pill to the picked one; reduced motion snaps it.
 */
@Composable
fun <T> PillRow(options: List<T>, selected: T, label: (T) -> String, tag: (T) -> String, modifier: Modifier = Modifier, onPick: (T) -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val density = LocalDensity.current
    val reduce = android.provider.Settings.Global.getFloat(LocalContext.current.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    val bounds = remember { androidx.compose.runtime.mutableStateMapOf<Int, Pair<Float, Float>>() }
    val selIndex = options.indexOf(selected)
    val target = bounds[selIndex]
    val x = remember { androidx.compose.animation.core.Animatable(0f) }
    val w = remember { androidx.compose.animation.core.Animatable(0f) }
    var placed by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(target) {
        val b = target ?: return@LaunchedEffect
        if (!placed || reduce) {
            x.snapTo(b.first); w.snapTo(b.second); placed = true
        } else {
            val spec = androidx.compose.animation.core.spring<Float>(dampingRatio = 0.82f, stiffness = 520f)
            launch { x.animateTo(b.first, spec) }
            launch { w.animateTo(b.second, spec) }
        }
    }
    Box(modifier.horizontalScrollable()) {
        if (placed && selIndex >= 0) Box(
            Modifier.layout { m, _ ->
                val p = m.measure(Constraints.fixed(w.value.roundToInt().coerceAtLeast(0), 34.dp.roundToPx()))
                layout(p.width, p.height) { p.place(x.value.roundToInt(), 0) }
            }.clip(CircleShape).background(c.textPrimary),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            options.forEachIndexed { i, o ->
                val on = o == selected
                val ink by androidx.compose.animation.animateColorAsState(if (on) c.bgPrimary else c.textPrimary, label = "pillInk")
                Box(
                    Modifier.height(34.dp)
                        .onGloballyPositioned { lc -> bounds[i] = lc.positionInParent().x to lc.size.width.toFloat() }
                        .clip(CircleShape)
                        .background(if (on) (if (placed) Color.Transparent else c.textPrimary) else c.fillNeutral)
                        .testTag(tag(o))
                        .clickable(role = Role.Tab) { Haptics.perform(view, Haptics.Kind.Tap); onPick(o) }
                        .semantics { contentDescription = label(o) + if (on) ", selected" else "" }
                        .padding(horizontal = 14.dp),
                    contentAlignment = Alignment.Center,
                ) { Text(label(o), color = ink, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
            }
        }
    }
}

@Composable
private fun Modifier.horizontalScrollable(): Modifier =
    this.horizontalScroll(androidx.compose.foundation.rememberScrollState())

/** The rounded search field at the top of a library (iOS .searchable look). */
@Composable
fun LibrarySearchField(value: String, placeholder: String, testTag: String, modifier: Modifier = Modifier, onSubmit: ((String) -> Unit)? = null, onChange: (String) -> Unit) {
    val c = AllternitTheme.colors
    Row(
        modifier.fillMaxWidth().height(40.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_magnifying_glass), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
        Box(Modifier.weight(1f)) {
            if (value.isEmpty()) Text(placeholder, color = c.textTertiary, fontSize = 15.sp)
            BasicTextField(
                value = value, onValueChange = onChange, singleLine = true,
                keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Search),
                keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSearch = { onSubmit?.invoke(value) }),
                textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), cursorBrush = SolidColor(c.textPrimary),
                modifier = Modifier.fillMaxWidth().testTag(testTag),
            )
        }
        if (value.isNotEmpty()) LibraryIconButton(DesignR.drawable.ph_x, "Clear search", iconSize = 14) { onChange("") }
    }
}

/** A labelled text field in a sheet form (iOS Form TextField). */
@Composable
fun LibraryField(label: String, value: String, placeholder: String, testTag: String, singleLine: Boolean = true, minHeight: Int = 48, onChange: (String) -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label.isNotEmpty()) Text(label.uppercase(), color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.4.sp)
        Box(
            Modifier.fillMaxWidth().heightIn(min = minHeight.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                .border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 13.dp),
        ) {
            if (value.isEmpty()) Text(placeholder, color = c.textTertiary, fontSize = 16.sp)
            BasicTextField(
                value = value, onValueChange = onChange, singleLine = singleLine,
                textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp, lineHeight = 22.sp), cursorBrush = SolidColor(c.textPrimary),
                modifier = Modifier.fillMaxWidth().testTag(testTag),
            )
        }
    }
}

/** The centered spinner a library shows on its first load. */
@Composable
fun LibrarySpinner(label: String, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Box(modifier.fillMaxWidth().padding(vertical = 48.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(24.dp).semantics { contentDescription = label }, strokeWidth = 2.dp, color = c.textSecondary)
    }
}

/** A full-width 52dp row button on a detail screen (iOS List row with an icon). */
@Composable
fun LibraryRowButton(title: String, icon: Int, testTag: String, destructive: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {

    val c = AllternitTheme.colors
    val view = LocalView.current
    val tint = if (destructive) com.allternit.core.design.AllternitStatic.StatusError else c.textPrimary
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).testTag(testTag)
            .clickable(enabled = enabled, role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .heightIn(min = 52.dp).padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Icon(painterResource(icon), null, tint = if (enabled) tint else c.textTertiary, modifier = Modifier.size(20.dp))
        Text(title, color = if (enabled) tint else c.textTertiary, fontSize = 16.sp)
    }
}
