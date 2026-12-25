package com.allternit.feature.shell

import com.allternit.core.design.GizziCodeWordmark
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.AProtocolMark
import com.allternit.core.design.AllternitSerif
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.auth.Account
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.design.AllternitRadii
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookPanelTab
import com.allternit.core.design.LookPanelTarget
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.ModeAccents
import com.allternit.core.design.R as DesignR
import com.allternit.feature.onboarding.R as OnboardingR
import com.allternit.core.api.launchDeleteBound as launch
import androidx.compose.runtime.CompositionLocalProvider
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.dockLeadAnchor
import com.allternit.core.design.dockTrailAnchor

/**
 * The shell's sans face: Roboto, bundled by :feature:onboarding so the app reads the same on
 * every phone (the Moto's system face is a wide geometric one). iOS uses SF Pro at the same sizes.
 */
internal val ShellSans = FontFamily(
    Font(OnboardingR.font.roboto_regular, FontWeight.Normal),
    Font(OnboardingR.font.roboto_semibold, FontWeight.Medium),
    Font(OnboardingR.font.roboto_semibold, FontWeight.SemiBold),
    Font(OnboardingR.font.roboto_bold, FontWeight.Bold),
)

// MARK: - Header

/**
 * Phone top bar (iOS PhoneHeader, SPEC batch 2): one 52 dp row. The menu (or back) leads in its round glass button, the
 * title or wordmark is left-aligned beside it, and the view's icons (at most 3) sit in one white capsule on the right
 * ([com.allternit.feature.artifacts.HeaderCapsule]). [wideSides] is kept for callers and ignored. [titleMenu] makes a
 * plain [title] open a menu of its own (an open chat's actions). The mode's pages live behind the capsule's Pages button
 * ([com.allternit.feature.artifacts.ModePagesButton]), never behind the wordmark.
 */
@Composable
internal fun PhoneHeader(
    title: String,
    subtitle: String? = null,
    wideSides: Boolean = false,
    leading: @Composable () -> Unit,
    trailing: @Composable () -> Unit = {},
    /** Drawn in place of the title text (Code's gizzi code lockup); [title] stays the heading. */
    titleContent: (@Composable () -> Unit)? = null,
    /** An open chat: the title (with a small chevron) opens this menu; [dismiss] closes it. */
    titleMenu: (@Composable (expanded: Boolean, dismiss: () -> Unit) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leading()
        // 10dp after the 44dp menu button (gap 8-12dp): the wordmark never touches it in any mode header.
        Column(Modifier.weight(1f).padding(start = 10.dp), horizontalAlignment = Alignment.Start) {
            // A blank title draws nothing (iOS PhoneHeader `if let title, !title.isEmpty`).
            if (titleContent != null) Box(Modifier.semantics { heading(); contentDescription = title }) { titleContent() } else if (title.isNotBlank()) {
                val text: @Composable () -> Unit = {
                    Text(
                        text = title,
                        color = c.textPrimary,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = (-0.2).sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (titleMenu != null) {
                    var open by remember { mutableStateOf(false) }
                    Box {
                        Row(
                            Modifier.heightIn(min = 44.dp).clickable(role = Role.Button, onClickLabel = "Chat options") { open = true }
                                .testTag("chatOptions").semantics { contentDescription = "$title, chat options" },
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                        ) {
                            Box(Modifier.weight(1f, fill = false)) { text() }
                            Icon(painterResource(DesignR.drawable.ph_caret_down), null, tint = c.textSecondary, modifier = Modifier.size(10.dp))
                        }
                        titleMenu(open) { open = false }
                    }
                } else Box(Modifier.semantics { heading() }) { text() }
            }
            if (!subtitle.isNullOrEmpty()) {
                Text(subtitle, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        com.allternit.feature.artifacts.HeaderCapsule(Modifier.dockTrailAnchor()) { trailing() }
    }
}

/** The id of a mode's home in its Pages menu ([pagesMenuOf]). */
internal const val MODE_HOME_PAGE = "home"

/** The id of the More row in a Pages menu: it opens ACI, like the drawer's More row. */
internal const val MODE_MORE_PAGE = "more"

/**
 * The Pages button's list for a main mode. Shell IA 12-04 (Eoj: "fix it"): Home and Code no longer list views that
 * ACI holds (Projects, Artifacts, Automation Tasks, Catalog, Phones, Meetings…). Their menu is the mode's home, then
 * More, which opens ACI like the drawer's More row. The Bots rail (a scope, not a mode): none, it has its own
 * capsule menu (RAIL-SPEC section 5). ACI: Computers, ACI Extensions, Teach, unchanged until the ACI header step (A5).
 * [onHome] goes to the mode's home (clearing a pushed page or an open session); [onMore] opens ACI; [onOpen] opens a rail page.
 */
internal fun pagesMenuOf(mode: ShellMode, onHome: () -> Unit, onMore: () -> Unit, onOpen: (RailRow) -> Unit): List<com.allternit.feature.artifacts.ModePage> {
    return when (mode) {
        ShellMode.Home, ShellMode.Code -> listOf(
            if (mode == ShellMode.Home) {
                com.allternit.feature.artifacts.ModePage(MODE_HOME_PAGE, "Chat", com.allternit.core.design.R.drawable.ph_chat_circle, onHome)
            } else {
                com.allternit.feature.artifacts.ModePage(MODE_HOME_PAGE, "${mode.label} home", com.allternit.core.design.R.drawable.ph_house, onHome)
            },
            com.allternit.feature.artifacts.ModePage(MODE_MORE_PAGE, "More", DesignR.drawable.ph_dots_three, onMore),
        )
        // ACI home opens from the mode switcher, not from a page row (RAIL-SPEC section 7).
        ShellMode.Aci -> railRows(mode).map { row -> com.allternit.feature.artifacts.ModePage(row.id, row.label, row.icon) { onOpen(row) } }
        ShellMode.Bots -> emptyList()
    }
}

/** A 44dp header button (iOS PhoneIconButton). */
@Composable
internal fun PhoneIconButton(icon: Int, label: String, testTag: String? = null, iconSize: Int = 22, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        modifier = Modifier
            .size(44.dp)
            .clip(CircleShape)
            .then(if (testTag != null) Modifier.testTag(testTag) else Modifier)
            .clickable(role = Role.Button, onClickLabel = label) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onClick()
            }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painter = painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(iconSize.dp))
    }
}

// MARK: - Home

/**
 * The signed-in home (iOS ChatView in launch style): the header (☰ with the mode badge,
 * "Allternit", ••• and New chat), the pixel A:// mark over the serif headline, and the composer.
 * Recents live in the drawer, as on iOS. Bots and ACI have their own roots (waves E, F3); Code adds its home.
 */
@Composable
internal fun ShellHome(
    mode: ShellMode,
    store: ShellSessionsStore,
    models: ModelStore,
    menuButton: @Composable () -> Unit,
    onNewChat: (ComposerDraft) -> Unit,
    onOpenSection: (RailRow) -> Unit,
    onOpenCode: (() -> Unit)? = null,
    linkedCode: Pair<String, () -> Unit>? = null,
    /** Wave F1: Code mode's home (folder, tools, recent threads) replaces the placeholder and the composer starts a thread. */
    codeHome: (@Composable () -> Unit)? = null,
    /** Code mode's header button: the Code sessions view (iOS CodeSessionsButton → CodeOverview). */
    onCodeSessions: (() -> Unit)? = null,
    /** Home's Sessions button (SPEC batch 2): the Sessions view, every session (the rail's View all target). */
    onSessions: (() -> Unit)? = null,
    /** Code mode's composer deck row (iOS CodeDeckRow): environment, folder, branch, worktree, permission, usage, view menu. */
    codeActions: CodeComposerActions? = null,
    /** The home composer's voice button (iOS ComposerView onVoiceMode on the home chat): a new chat in voice mode. */
    onVoiceMode: (() -> Unit)? = null,
    /** Artifact mode + Send starts that kind's artifact session (Artifacts redesign D5); PDF opens the file picker. */
    onStartArtifact: ((DeckMode, ComposerDraft, Map<String, Boolean>) -> Unit)? = null,
    onPickPdf: (() -> Unit)? = null,
    onOpenArtifactId: ((String) -> Unit)? = null,
    /** The shell chat's upload states and callbacks: attachments on the home composer upload on attach. */
    attachmentUploads: Map<String, com.allternit.feature.chat.AttachmentUploadState> = emptyMap(),
    onStageAttachment: (ComposerAttachment, String?) -> Unit = { _, _ -> },
    onRemoveAttachment: (String) -> Unit = {},
    onRetryAttachment: (String) -> Unit = {},
) {
    // "Run on my phone" (the old Home ⋯ item) lives under Home's Pages menu while no chat is open.
    var phoneArmed by remember { mutableStateOf(false) }
    val look = LocalLookChrome.current
    // A1: Code's home title docks into this bar 12 dp after the ☰. The header and the Code home sit in different
    // subtrees, so both get this one lead state: the ☰ reports its edge, CodeHome's DockingBlockTitle reads it.
    val codeDockLead = remember { DockLeadState() }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        // The ☰ and the capsule both report to Code's dock lead state, so Code's docked title fits between them.
        CompositionLocalProvider(LocalDockLeadState provides codeDockLead) {
        PhoneHeader(
            // Home's title is the A://TERNIT wordmark, left-aligned (no pages menu behind it: the Pages button is in the capsule).
            title = if (mode == ShellMode.Home) "" else mode.label,
            leading = { Box(Modifier.dockLeadAnchor()) { menuButton() } },
            // SPEC batch 2 table 2. Home: Sessions · Pages. Code: Sessions · Code⇄Terminal · Pages. No Search, no Filter.
            trailing = {
                if (mode == ShellMode.Home && onSessions != null) {
                    PhoneIconButton(
                        com.allternit.core.design.R.drawable.ph_list_checks, "Sessions",
                        testTag = "homeSessionsButton", iconSize = 20, onClick = onSessions,
                    )
                }
                if (mode == ShellMode.Code && onCodeSessions != null) {
                    PhoneIconButton(
                        com.allternit.core.design.R.drawable.ph_list_checks, "Code sessions",
                        testTag = "codeSessionsButton", iconSize = 20, onClick = onCodeSessions,
                    )
                }
                if (mode == ShellMode.Code && codeActions != null) {
                    // B1: the Code <-> Terminal switch sits in the header icons, always visible.
                    com.allternit.feature.code.CodeTerminalSwitch(codeActions.onTerminal)
                }
                com.allternit.feature.artifacts.ModePagesButton(
                    extra = { dismiss ->
                        if (mode == ShellMode.Home) MenuRow(
                            icon = com.allternit.core.design.R.drawable.ph_device_mobile, title = "Run on my phone", checked = phoneArmed,
                            testTag = "chatMenurunOnPhone",
                        ) { phoneArmed = !phoneArmed; dismiss() }
                        // A new chat has no title menu, so the Look is here.
                        MenuRow(icon = com.allternit.core.design.R.drawable.ph_paint_brush, title = "Wallpaper & look", testTag = "pagesMenuLook") {
                            dismiss()
                            look.openPanel(LookPanelTab.Wallpaper, LookPanelTarget.Screen)
                        }
                    },
                )
            },
            // The mode wordmark (iOS ShellWordmark): A://TERNIT on Home, the gizzi code lockup on the Code launchpad.
            titleContent = when {
                mode == ShellMode.Home -> ({ PixelWordmark(height = 16.dp, modifier = Modifier.testTag("homeMark")) })
                mode == ShellMode.Code && onCodeSessions != null -> ({ GizziCodeWordmark(height = 15.dp) })
                else -> null
            },
        )
        }
        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            if (mode == ShellMode.Home) LaunchGreeting(showMark = false)
            else if (codeHome != null && mode == ShellMode.Code) {
                Column(Modifier.fillMaxSize()) {
                    // iOS CodeModeView: What's new sits under the sessions capsule with a 12dp gap (item 59, 11-30: 2dp was too tight).
                    Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp).padding(top = 12.dp), horizontalArrangement = Arrangement.End) {
                        com.allternit.feature.code.CodeWhatsNewButton()
                    }
                    Box(Modifier.weight(1f).fillMaxWidth()) {
                        CompositionLocalProvider(LocalDockLeadState provides codeDockLead) { codeHome() }
                    }
                }
            } else ModeArrives(mode)
        }
        if (mode == ShellMode.Code && codeHome != null && codeActions != null) {
            CodeLaunchComposer(models = models, noComputer = store.noComputer, actions = codeActions, onSend = onNewChat, onOpenSection = onOpenSection)
        } else if (mode == ShellMode.Home || (mode == ShellMode.Code && codeHome != null)) {
            Composer(
                models = models,
                noComputer = store.noComputer,
                phoneArmed = phoneArmed,
                onClearPhone = { phoneArmed = false },
                onSend = onNewChat,
                onOpenSection = onOpenSection,
                onOpenCode = onOpenCode,
                linkedCode = linkedCode,
                onVoiceMode = if (mode == ShellMode.Home) onVoiceMode else null,
                onStartArtifact = if (mode == ShellMode.Home) onStartArtifact else null,
                onPickPdf = if (mode == ShellMode.Home) onPickPdf else null,
                onOpenArtifactId = onOpenArtifactId,
                attachmentUploads = attachmentUploads,
                onStageAttachment = onStageAttachment,
                onRemoveAttachment = onRemoveAttachment,
                onRetryAttachment = onRetryAttachment,
            )
        } else {
            Spacer(Modifier.navigationBarsPadding())
        }
    }
}

/**
 * iOS ChatLaunchGreeting on the main chat: the A:// mark (not Gizzi), 22dp, over a 32sp serif
 * headline. Pinned to the reference build's line.
 */
@Composable
internal fun LaunchGreeting(showMark: Boolean = true) {
    val c = AllternitTheme.colors
    // Panel A: fades up 8dp on open. Reduced motion (animations off) shows it at rest.
    val context = androidx.compose.ui.platform.LocalContext.current
    val reduced = remember {
        android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
    val rise = remember { androidx.compose.animation.core.Animatable(if (reduced) 1f else 0f) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    androidx.compose.runtime.LaunchedEffect(Unit) { rise.animateTo(1f, com.allternit.core.design.Motion.standardSpring()) }
    // One background edge to edge (iOS #3352 dropped the launch wash): no header band or tint behind the greeting.
    // Night line from 23:00 to 04:59 (matches web launchGreeting.ts) (iOS pool's "Up late" slot).
    val hour = remember { java.util.Calendar.getInstance().get(java.util.Calendar.HOUR_OF_DAY) }
    // The person's own greeting (Look › Logo) wins.
    val line = LocalLookChrome.current.greeting.ifBlank { if (hour >= 23 || hour < 5) "Hello, night owl" else "What are we working on?" }
    // The greeting recenters when the keyboard resizes the feed: chase the jump with a spring
    // so it glides (about 0.4 s) instead of snapping.
    val glide = remember { androidx.compose.animation.core.Animatable(0f) }
    var lastY by remember { androidx.compose.runtime.mutableFloatStateOf(Float.NaN) }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .onPlaced { coords ->
                val y = coords.positionInParent().y
                if (!lastY.isNaN() && !reduced && kotlin.math.abs(y - lastY) > 1f) {
                    val delta = lastY - y
                    lastY = y
                    scope.launch {
                        glide.snapTo(glide.value + delta)
                        glide.animateTo(0f, com.allternit.core.design.Motion.standardSpring())
                    }
                } else lastY = y
            }
            .padding(horizontal = 24.dp)
            .padding(bottom = 24.dp)
            .graphicsLayer {
                alpha = rise.value.coerceIn(0f, 1f)
                translationY = (1f - rise.value) * 8.dp.toPx() + glide.value
            },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (showMark) AProtocolMark(height = 22.dp, modifier = Modifier.testTag("homeMark"))
        Text(
            text = line,
            color = c.textPrimary,
            lineHeight = 39.sp,
            fontFamily = AllternitSerif,
            letterSpacing = (-1.04).sp, // panel A: tracking -0.4 tighter than the old -0.64
            textAlign = TextAlign.Center,
            // One line like iOS: 32sp, stepping down on narrower phones instead of wrapping.
            maxLines = 1,
            softWrap = false,
            autoSize = TextAutoSize.StepBased(minFontSize = 23.sp, maxFontSize = 33.sp, stepSize = 1.sp),
            modifier = Modifier.fillMaxWidth().testTag("homeGreeting"),
        )
    }
}

/** One 44dp menu row: 24dp glyph, 15sp label, an optional check (iOS ChatMenuPopover row). */
@Composable
internal fun MenuRow(icon: Int?, title: String, checked: Boolean = false, testTag: String? = null, onClick: () -> Unit) {
    if (title.startsWith("Delete", ignoreCase = true)) {
        com.allternit.core.design.HoldButton("Hold to ${title.lowercase()}", testTag ?: "menuDelete", danger = true, onHeld = onClick)
        return
    }
    val c = AllternitTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .clip(RoundedCornerShape(10.dp))
            .then(if (testTag != null) Modifier.testTag(testTag) else Modifier)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = 44.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) {
            Icon(painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        }
        Text(title, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        if (checked) Icon(painterResource(DesignR.drawable.ph_check), contentDescription = "On", tint = c.textPrimary, modifier = Modifier.size(16.dp))
    }
}

/** A mode whose screen is not built yet: say so plainly. */
@Composable
private fun ModeArrives(mode: ShellMode) {
    val c = AllternitTheme.colors
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp).testTag("modeArrives${mode.raw}"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .size(64.dp)
                .clip(RoundedCornerShape(AllternitRadii.XL))
                .background(mode.accent.copy(alpha = ModeAccents.SOFT_ALPHA)),
            contentAlignment = Alignment.Center,
        ) {
            com.allternit.core.design.ModeGlyph(mode.glyph, tint = mode.accent, size = 28.dp, bold = true)
        }
        Text(
            text = "${mode.label} arrives in the next update",
            color = c.textPrimary,
            fontSize = 20.sp,
            fontFamily = AllternitSerif,
            textAlign = TextAlign.Center,
        )
        Text(
            text = when (mode) {
                ShellMode.Bots -> "Your bots, their threads and their phones come to this app next."
                ShellMode.Code -> "Code threads, terminals and reviews come to this app next."
                ShellMode.Aci -> "Open the mode again from the menu."
                ShellMode.Home -> ""
            },
            color = c.textSecondary,
            fontSize = 14.sp,
            lineHeight = 20.sp,
            textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 340.dp),
        )
    }
}

// MARK: - Sub-pages

@Composable
private fun BackButton(onBack: () -> Unit) {
    PhoneIconButton(DesignR.drawable.ph_caret_left, "Back", testTag = "shellBack", onClick = onBack)
}

/** A drawer section whose screen is not built yet (Projects, Artifacts, …). */
@Composable
internal fun SectionStub(row: RailRow, onBack: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().testTag("sectionStub${row.id}")) {
        PhoneHeader(title = row.label, leading = { BackButton(onBack) })
        FriendlyState(
            style = FriendlyStyle.Empty,
            title = "${row.label} arrives in the next update",
            message = "Everything you already have there stays where it is, and shows up here when this screen comes to the app.",
            modifier = Modifier.padding(horizontal = 20.dp),
        ) {
            Icon(painter = painterResource(row.icon), contentDescription = null, tint = c.textSecondary)
        }
    }
}

/* Settings moved to :feature:settings (wave G1); the shell hosts SettingsRoot. */

@Composable
internal fun PillButton(title: String, testTag: String? = null, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(22.dp))
            .border(BorderStroke(1.dp, c.borderStrong), RoundedCornerShape(22.dp))
            .then(if (testTag != null) Modifier.testTag(testTag) else Modifier)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 44.dp)
            .padding(horizontal = 18.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(title, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    }
}
