package com.allternit.core.design

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Brush
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The one quiet list row (Claude polish a5, port of iOS QuietSessionRow): a leading glyph or avatar,
 * a one-line title, an optional status mark, and the last-used time at the right of the title line
 * ("2m", "3h", "Nov 17"). Touch has no hover, so the time is always visible. Used for recents, bot
 * thread and group rows, so every list reads the same.
 *
 * [status] is passed in by the caller from real data only (a running dot, an offline glyph, a tag).
 * Remote-control state is not read by the Android client yet, so rows show their type glyph until it is.
 * Swipe and hold actions stay with the caller: pass them through [modifier] or wrap the row.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun QuietSessionRow(
    title: String,
    modifier: Modifier = Modifier,
    time: String = "",
    emphasized: Boolean = false,
    testTag: String? = null,
    onLongClick: (() -> Unit)? = null,
    onClick: () -> Unit,
    leading: @Composable () -> Unit,
    status: @Composable RowScope.() -> Unit = {},
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val scale by animateFloatAsState(if (pressed) 0.98f else 1f, spring(dampingRatio = 0.7f, stiffness = 600f), label = "quietRowPress")
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .clip(RoundedCornerShape(AllternitRadii.MD))
            .let { if (testTag != null) it.testTag(testTag) else it }
            .graphicsLayer { scaleX = scale; scaleY = scale }
            .background(if (pressed) c.fillNeutral else Color.Transparent)
            .combinedClickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onLongClickLabel = if (onLongClick != null) "Preview and actions" else null,
                onLongClick = onLongClick,
            ) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onClick()
            }
            .heightIn(min = 44.dp)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leading()
        Text(
            text = title,
            color = c.textPrimary,
            fontSize = 16.5.sp,
            fontWeight = if (emphasized) FontWeight.SemiBold else FontWeight.Normal,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        status()
        if (time.isNotEmpty()) Text(time, color = c.textSecondary, fontSize = 12.sp, maxLines = 1)
    }
}

/** The type glyph at the row's left (20dp column, 16dp icon), the same slot group avatars fill. */
@Composable
fun QuietSessionGlyph(icon: Int) {
    Box(Modifier.width(20.dp), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), contentDescription = null, tint = AllternitTheme.colors.textSecondary, modifier = Modifier.size(16.dp))
    }
}

// MARK: - Session card (one card for List, Grid and Deck; iOS SessionCardView)

/** List · Grid · Deck as the card sees it (the card only changes size, never content). */
enum class SessionCardLayout { List, Grid, Deck }

/**
 * The overview card sizes (iOS OverviewLayoutSwitch, DECISIONS "List·Grid·Deck"), shared by the Sessions overview
 * and ACI home: List rows at least 60 dp; Grid two columns of 200 dp cards with 12 dp gaps inside 16 dp margins (a
 * Big card spans both columns); Deck one card w = min(screen − 64, 320), h = w × 1.2.
 */
object OverviewCardSizes {
    val ListRowMin = 60.dp
    val GridCardHeight = 200.dp
    val GridGap = 12.dp
    val GridMargin = 16.dp
    const val GRID_COLUMNS = 2

    /** Deck card width in dp for a screen [screenWidthDp] wide (never under 200). */
    fun deckWidth(screenWidthDp: Int): Int = minOf(screenWidthDp - 64, 320).coerceAtLeast(200)

    /** Deck card height in dp for a card [deckWidth] wide. */
    fun deckHeight(deckWidth: Int): Int = kotlin.math.round(deckWidth * 1.2f).toInt()
}

/** What a session card shows, whatever the session is (iOS SessionCardModel). */
data class SessionCardModel(
    /** Runtime key for the logo ("claude", "codex", "gizzi"...); null = a plain chat. */
    val runtime: String? = null,
    val title: String,
    /** "Claude Code · This Mac". */
    val subtitle: String,
    val status: String? = null,
    val tone: SessionCardTone = SessionCardTone.Idle,
    /** Light output preview (last lines), never a black terminal tile. */
    val preview: String? = null,
    /** Model, effort, permission. */
    val chips: List<String> = emptyList(),
    /** "5m", "2h". */
    val time: String? = null,
)

enum class SessionCardTone { Working, Waiting, Idle, Done }

object SessionCardChips {
    /** Model, effort and permission chips from carried CLI flags; any other flag becomes one "N flags" chip. */
    fun from(flags: List<String>): List<String> {
        var model: String? = null
        var effort: String? = null
        var permission: String? = null
        var other = 0
        var i = 0
        while (i < flags.size) {
            val value = flags.getOrNull(i + 1)?.takeIf { !it.startsWith("-") }
            when (flags[i]) {
                "--model", "-m" -> { model = value; if (value != null) i++ }
                "--effort", "--reasoning-effort", "--thinking" -> { effort = value ?: "on"; if (value != null) i++ }
                "--permission-mode" -> { permission = value; if (value != null) i++ }
                "--dangerously-skip-permissions", "--yolo" -> permission = "bypass"
                else -> { other++; if (value != null) i++ }
            }
            i++
        }
        val chips = listOfNotNull(model, effort?.let { "effort $it" }, permission?.let { "$it permissions" }).toMutableList()
        if (other > 0) chips += "$other flag${if (other == 1) "" else "s"}"
        return chips
    }
}

/**
 * The runtime's official logo (Gizzi = the compact Gizzi Code mark, drawn a little larger since it is wide and
 * short; never the mascot), else a neutral glyph on a white tile with a hairline ring. Never a letter.
 */
@Composable
fun SessionRuntimeMark(runtime: String?, size: androidx.compose.ui.unit.Dp = 24.dp) {
    val c = AllternitTheme.colors
    if (runtime?.lowercase() in GIZZI_RUNTIMES) {
        val shape = RoundedCornerShape(size * 0.24f)
        Box(
            Modifier.size(size).clip(shape).background(androidx.compose.ui.graphics.Color.White).border(1.dp, c.borderSubtle, shape).clearAndSetSemantics { },
            contentAlignment = Alignment.Center,
        ) {
            androidx.compose.foundation.Image(painterResource(R.drawable.gizzi_mark_compact), contentDescription = null, modifier = Modifier.size(size * 0.72f))
        }
    } else {
        Box(Modifier.clearAndSetSemantics { }) { ProviderLogoMark(runtime ?: "", size) }
    }
}

private val GIZZI_RUNTIMES = setOf("gizzi", "gizzi-code", "gizzi-tui", "gizzi-cli")

/**
 * THE session card: the same content in List, Grid and Deck; only the size adapts. The ⋯ ([menu]) is
 * always visible; [footer] holds the card's actions (On your computer adds Move here / Open a copy).
 * [chrome] false leaves the panel to the caller (Code's grid cells already draw one). Tap, hold and
 * semantics go in [modifier].
 */
@Composable
fun SessionCard(
    model: SessionCardModel,
    layout: SessionCardLayout,
    modifier: Modifier = Modifier,
    working: Boolean = false,
    accent: Color = PixelCoral,
    chrome: Boolean = true,
    title: @Composable () -> Unit = {
        Text(model.title, color = AllternitTheme.colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
    },
    menu: @Composable () -> Unit = {},
    /**
     * Grid and Deck: the session's last messages as a mini chat (11-30 item 45, decision 1) in place of
     * [SessionCardModel.preview]. Null keeps the text preview (cards with no message history).
     */
    messages: SessionCardMessages? = null,
    footer: @Composable ColumnScope.() -> Unit = {},
) {
    val c = AllternitTheme.colors
    val deck = layout == SessionCardLayout.Deck
    val list = layout == SessionCardLayout.List
    val shape = RoundedCornerShape(16.dp)
    val panel = chrome && !list
    val statusColor = when (model.tone) {
        SessionCardTone.Working -> accent
        SessionCardTone.Waiting -> AllternitStatic.StatusWarning
        SessionCardTone.Idle -> AllternitStatic.StatusSuccess
        SessionCardTone.Done -> c.textTertiary
    }
    Column(
        modifier
            .fillMaxWidth()
            .then(if (deck) Modifier.fillMaxSize() else Modifier)
            .then(if (panel) Modifier.clip(shape).background(c.bgPanel).border(1.dp, if (working) accent else c.borderSubtle, shape) else Modifier)
            .padding(horizontal = if (panel) 12.dp else 0.dp, vertical = if (panel) 12.dp else 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            SessionRuntimeMark(model.runtime, if (deck) 30.dp else 24.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                title()
                Text(model.subtitle, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            model.time?.let { Text(it, color = c.textSecondary, fontSize = 11.sp, maxLines = 1, modifier = Modifier.padding(top = 2.dp)) }
            menu()
        }
        model.status?.takeIf { it.isNotEmpty() }?.let {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Box(Modifier.size(7.dp).clip(CircleShape).background(statusColor))
                Text(it, color = if (working) accent else c.textSecondary, fontSize = 11.5.sp, fontWeight = FontWeight.Medium)
            }
        }
        if (messages != null && !list) {
            SessionCardChatPreview(messages, deck, fade = if (panel) c.bgPanel else c.bgPrimary, modifier = Modifier.weight(1f).fillMaxWidth())
        } else model.preview?.takeIf { it.isNotBlank() }?.let {
            Text(
                it, color = c.textSecondary, fontSize = 13.sp, lineHeight = 17.sp,
                maxLines = if (deck) 12 else if (list) 1 else 4, overflow = TextOverflow.Ellipsis,
                modifier = if (list) Modifier else Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.fillNeutral).padding(8.dp),
            )
        }
        if (model.chips.isNotEmpty()) {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                model.chips.forEach { chip ->
                    Text(chip, color = c.textSecondary, fontSize = 11.sp, maxLines = 1, modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(c.bgTertiary).padding(horizontal = 6.dp, vertical = 2.dp))
                }
            }
        }
        footer()
    }
}

/** A card's mini-chat preview: [lines] null while loading, empty when the session has no messages yet. */
class SessionCardMessages(val lines: List<SessionHoldLine>?)

/**
 * The mini chat on a Grid or Deck card (decision 1): up to 3 lines (Grid) or 6 (Deck), oldest first. A user line is a
 * right-hand FillNeutral bubble (12sp, one line, at most 80% wide); an assistant line is left-aligned 12sp secondary
 * text clamped to 2 (Grid) or 4 (Deck) lines. A 20dp fade to [fade] closes the bottom. Loading = two static 8dp bars;
 * empty = "No messages yet".
 */
@Composable
fun SessionCardChatPreview(messages: SessionCardMessages, deck: Boolean, fade: Color, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val lines = messages.lines
    Box(modifier.clipToBounds()) {
        when {
            lines == null -> Column(
                Modifier.fillMaxWidth().padding(top = 4.dp).semantics { contentDescription = "Loading messages" },
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(Modifier.fillMaxWidth(0.6f).height(8.dp).clip(RoundedCornerShape(4.dp)).background(c.fillNeutral))
                Box(Modifier.fillMaxWidth(0.4f).height(8.dp).clip(RoundedCornerShape(4.dp)).background(c.fillNeutral))
            }
            lines.isEmpty() -> Text("No messages yet", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 4.dp))
            else -> Column(Modifier.fillMaxWidth().padding(top = 2.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                lines.takeLast(if (deck) 6 else 3).forEach { line ->
                    val text = line.text.replace(Regex("\\s+"), " ")
                    if (line.user) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                            Text(
                                text, color = c.textPrimary, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.fillMaxWidth(0.8f).wrapContentWidth(Alignment.End)
                                    .clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(horizontal = 9.dp, vertical = 4.dp),
                            )
                        }
                    } else {
                        Text(text, color = c.textSecondary, fontSize = 12.sp, lineHeight = 16.sp, maxLines = if (deck) 4 else 2, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(20.dp).background(Brush.verticalGradient(listOf(fade.copy(alpha = 0f), fade))))
    }
}

// MARK: - Hold preview (long-press a session: lifted preview card + menu; iOS sessionHold)

/**
 * One line of the hold preview: one of the last few messages (code / chat sessions), or one of a terminal's last
 * screen rows (pass `screen = true` to [rememberSessionHold]; [user] is ignored there).
 */
data class SessionHoldLine(val user: Boolean, val text: String)

/** One menu row under the preview. A session type that cannot do an action simply leaves it out of the list. */
class SessionHoldAction(val label: String, val icon: Int, val destructive: Boolean = false, val onClick: () -> Unit)

/** Open/closed state of one session's hold preview; [show] runs on long-press (light haptic). */
class SessionHoldState internal constructor(
    internal val title: String,
    internal val actions: () -> List<SessionHoldAction>,
    internal val load: suspend () -> List<SessionHoldLine>?,
    /** The preview is a terminal's last screen rows (monospace, one row per line), not messages. */
    internal val screen: Boolean = false,
    internal val emptyText: String = "No messages yet.",
) {
    var open by androidx.compose.runtime.mutableStateOf(false)
        internal set
    internal var view: android.view.View? = null

    fun show() {
        view?.let { PolishHaptic.perform(it, PolishHaptic.Kind.Light) }
        open = true
    }
}

/**
 * Hold state for one row or card. [actions] is read each time the menu draws (so Pin/Unpin is fresh);
 * [load] returns the last message lines (null or empty shows "No messages yet."). Wire [SessionHoldState.show]
 * to the row's long-press and emit [SessionHoldOverlay] next to it; a tap still opens the row.
 */
@Composable
fun rememberSessionHold(
    title: String,
    actions: () -> List<SessionHoldAction>,
    load: suspend () -> List<SessionHoldLine>?,
    /** True for terminals: [load] returns the last screen rows, drawn monospace on a neutral panel. */
    screen: Boolean = false,
    emptyText: String = if (screen) "Nothing on screen yet." else "No messages yet.",
): SessionHoldState {
    val view = LocalView.current
    val latestActions = androidx.compose.runtime.rememberUpdatedState(actions)
    val latestLoad = androidx.compose.runtime.rememberUpdatedState(load)
    return remember(title, screen, emptyText) { SessionHoldState(title, { latestActions.value() }, { latestLoad.value() }, screen, emptyText) }.also { it.view = view }
}

/** The lifted card (title + last messages, skeleton while loading) and its menu over a blurred, dimmed backdrop. Tap outside closes it. */
@Composable
fun SessionHoldOverlay(state: SessionHoldState) {
    if (!state.open) return
    val c = AllternitTheme.colors
    androidx.compose.ui.window.Dialog(
        onDismissRequest = { state.open = false },
        properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        val window = (LocalView.current.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        androidx.compose.runtime.SideEffect {
            window?.let { w ->
                w.addFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND)
                w.setDimAmount(0.35f)
                if (android.os.Build.VERSION.SDK_INT >= 31) {
                    w.addFlags(android.view.WindowManager.LayoutParams.FLAG_BLUR_BEHIND)
                    w.attributes = w.attributes.also { it.blurBehindRadius = 24 }
                }
            }
        }
        var lines by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<List<SessionHoldLine>>(emptyList()) }
        var loaded by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
        androidx.compose.runtime.LaunchedEffect(Unit) {
            lines = runCatching { state.load() }.getOrNull().orEmpty()
            loaded = true
        }
        Box(
            Modifier.fillMaxSize().clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { state.open = false },
            contentAlignment = Alignment.Center,
        ) {
            Column(Modifier.padding(horizontal = 24.dp).widthIn(max = 320.dp).testTag("sessionHold"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.bgPanel)
                        .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { }
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(state.title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    when {
                        !loaded -> Column(Modifier.semantics { contentDescription = if (state.screen) "Loading the screen" else "Loading messages" }, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            repeat(3) { i ->
                                Box(Modifier.fillMaxWidth(if (i == 2) 0.45f else 1f).height(12.dp).clip(RoundedCornerShape(4.dp)).background(c.bgTertiary))
                            }
                        }
                        lines.isEmpty() -> Text(state.emptyText, color = c.textTertiary, fontSize = 14.sp)
                        // A terminal: its last screen rows as they read on screen (light panel, never a black tile).
                        state.screen -> Column(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 8.dp)
                                .testTag("sessionHoldScreen"),
                            verticalArrangement = Arrangement.spacedBy(1.dp),
                        ) {
                            lines.takeLast(8).forEach { line ->
                                Text(
                                    line.text, color = c.textPrimary, fontSize = 12.sp, lineHeight = 16.sp,
                                    fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                                    maxLines = 1, softWrap = false, overflow = TextOverflow.Clip,
                                )
                            }
                        }
                        else -> lines.forEach { line ->
                            Text(
                                line.text,
                                color = if (line.user) c.textSecondary else c.textPrimary,
                                fontSize = 14.sp,
                                maxLines = if (line.user) 1 else 3,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgPrimary)) {
                    state.actions().forEach { a ->
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 48.dp)
                                .clickable(role = Role.Button) { state.open = false; a.onClick() }
                                .padding(horizontal = 16.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(painterResource(a.icon), contentDescription = null, tint = if (a.destructive) AllternitStatic.StatusError else c.textPrimary, modifier = Modifier.size(18.dp))
                            Text(a.label, color = if (a.destructive) AllternitStatic.StatusError else c.textPrimary, fontSize = 16.sp)
                        }
                    }
                }
            }
        }
    }
}
