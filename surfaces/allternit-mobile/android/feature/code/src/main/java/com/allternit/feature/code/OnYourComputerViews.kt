package com.allternit.feature.code

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import kotlinx.coroutines.launch
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.SessionCard
import com.allternit.core.design.SessionCardChips
import com.allternit.core.design.SessionCardLayout
import com.allternit.core.design.SessionCardModel
import com.allternit.core.design.SessionCardTone
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.core.design.R as DesignR

/*
 * The terminal previews and "On your computer" rows of the Code threads screen (iOS
 * OnYourComputerViews.swift, web TerminalPreview / OnThisComputerRows / MoveConfirmSheet).
 */

// MARK: - Terminal previews

@Composable
private fun toneColor(tone: TerminalPreview.Tone): Color = when (tone) {
    TerminalPreview.Tone.Working -> AllternitTheme.colors.accentCode
    TerminalPreview.Tone.Waiting -> AllternitStatic.StatusWarning
    TerminalPreview.Tone.Idle -> AllternitStatic.StatusSuccess
    TerminalPreview.Tone.Done -> AllternitTheme.colors.textTertiary
}

/**
 * One Allternit terminal: title, folder, status (dot + word read off the screen) and its last rows above the
 * agent's input box, monospace and clipped. A tap opens that terminal.
 */
@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
internal fun TerminalPreviewRow(
    terminal: TerminalListItem,
    layout: TerminalPreview.Layout,
    /** Grid and Deck draw it as a card, so the row's own side padding goes. */
    padded: Boolean = true,
    /** Long-press arms [onDelete]: a "Hold to end and delete" strip opens under the row. Null = no delete. */
    onDelete: (() -> Unit)? = null,
    armed: Boolean = false,
    onArm: () -> Unit = {},
    onDisarm: () -> Unit = {},
    onOpen: () -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val status = TerminalPreview.status(terminal)
    val title = TerminalPreview.title(terminal)
    val detail = listOfNotNull(OnYourComputer.basename(terminal.cwd), status.agent).filter { it.isNotEmpty() }.joinToString(" · ")
    val rows = TerminalPreview.rows(terminal.preview, terminal.title, TerminalPreview.rowCount(layout))
    val label = listOf(title, detail, status.word).filter { it.isNotEmpty() }.joinToString(", ") +
        if (rows.isEmpty()) "" else ". Last lines: " + rows.joinToString(". ")
    Column(
        Modifier.fillMaxWidth()
            .testTag("codeTerminalPreview-${terminal.sessionId}")
            .combinedClickable(
                role = Role.Button,
                onClickLabel = "Open this terminal",
                onLongClickLabel = if (onDelete != null) "Delete this terminal" else null,
                onLongClick = if (onDelete != null) ({ Haptics.perform(view, Haptics.Kind.Tap); onArm() }) else null,
            ) { Haptics.perform(view, Haptics.Kind.Tap); if (armed) onDisarm() else onOpen() }
            .semantics(mergeDescendants = true) { contentDescription = label }
            .padding(horizontal = if (padded) 16.dp else 0.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(painterResource(DesignR.drawable.ph_terminal), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
            Column(Modifier.weight(1f)) {
                Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (detail.isNotEmpty()) Text(detail, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Box(Modifier.size(7.dp).clip(CircleShape).background(toneColor(status.tone)))
            Text(status.word, color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
        }
        if (rows.isNotEmpty()) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.bgTertiary.copy(alpha = 0.6f))
                    .padding(horizontal = 8.dp, vertical = 6.dp).clearAndSetSemantics { },
                verticalArrangement = Arrangement.spacedBy(1.dp),
            ) {
                rows.forEach { row ->
                    Text(
                        row.ifEmpty { " " }, color = c.textSecondary, fontSize = 11.sp, lineHeight = 14.sp, fontFamily = CodeMono,
                        maxLines = 1, softWrap = false, overflow = TextOverflow.Clip,
                    )
                }
            }
        }
        if (armed && onDelete != null) DeleteStrip("Hold to end and delete", "codeTerminalDelete-${terminal.sessionId}", onHeld = onDelete, onCancel = onDisarm)
    }
}

// MARK: - On your computer

/**
 * A coding-agent session running outside Allternit (Terminal.app, iTerm2, Ghostty…) and what can be done
 * with it here: Move here (always through the confirm sheet on a phone), Open a copy, New session here,
 * and the Move's progress or failure.
 */
@Composable
internal fun OnYourComputerRow(
    session: LiveSession,
    store: TerminalSessionsStore,
    onOpenTerminal: (terminalId: String, name: String) -> Unit,
    /** The caller's List / Grid / Deck; Grid and Deck cells draw their own panel (chrome = false). */
    layout: SessionCardLayout = SessionCardLayout.List,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var confirming by remember { mutableStateOf(false) }
    var steering by remember { mutableStateOf(false) }
    val name = OnYourComputer.displayName(session)
    val harness = OnYourComputer.harnessName(session.harness)
    val set = OnYourComputer.rowActions(session.movable, session.canCopy)
    val job = store.adoptJobs[session.sessionId]
    val progress = job?.takeIf { !it.finished }?.let { OnYourComputer.jobStateText(it.state) }
    val failure = job?.takeIf { it.state == "failed" }?.let { OnYourComputer.moveErrorText(it.code, it.error) }
    val detail = listOfNotNull(OnYourComputer.basename(session.cwd), OnYourComputer.appLine(session), OnYourComputer.statusWord(session.status))
        .filter { it.isNotEmpty() }.joinToString(" · ")

    var menuOpen by remember { mutableStateOf(false) }
    val model = SessionCardModel(
        runtime = session.harness.lowercase(),
        title = name,
        subtitle = "$harness · ${session.machineName.ifEmpty { "Your computer" }}",
        status = OnYourComputer.statusWord(session.status),
        tone = when (session.status) {
            "busy" -> SessionCardTone.Working
            "blocked" -> SessionCardTone.Waiting
            "idle" -> SessionCardTone.Idle
            else -> SessionCardTone.Done
        },
        preview = null,
        chips = SessionCardChips.from(session.carriedFlags),
    )
    SessionCard(
        model = model,
        layout = layout,
        working = session.status == "busy",
        accent = c.accentCode,
        chrome = false,
        modifier = Modifier.testTag("codeLiveSession-${session.sessionId}").padding(horizontal = 16.dp, vertical = 2.dp),
        menu = {
            Box {
                Box(
                    Modifier.size(28.dp).clickable(role = Role.Button, onClickLabel = "More") { menuOpen = true }
                        .semantics { contentDescription = "More for $name" },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(DesignR.drawable.ph_dots_three), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(13.dp)) }
                androidx.compose.material3.DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                    set.actions.forEach { action ->
                        androidx.compose.material3.DropdownMenuItem(text = { Text(action.label) }, onClick = {
                            menuOpen = false
                            if (action.isMove) confirming = true else { Haptics.perform(view, Haptics.Kind.Tap); store.start(session, action, onOpenTerminal) }
                        })
                    }
                    session.terminalId?.takeIf { it.isNotEmpty() }?.let { id ->
                        androidx.compose.material3.DropdownMenuItem(text = { Text("Open") }, onClick = { menuOpen = false; Haptics.perform(view, Haptics.Kind.Tap); onOpenTerminal(id, name) })
                    }
                    if (OnYourComputer.canSteer(session)) androidx.compose.material3.DropdownMenuItem(text = { Text("Steer") }, onClick = { menuOpen = false; steering = true })
                }
            }
        },
    ) {
        Text(
            detail, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.semantics(mergeDescendants = true) { contentDescription = "$harness, $name, $detail" },
        )
        if (OnYourComputer.isBlocked(session)) {
            val badge = "Needs you · ${OnYourComputer.blockedLabel(session.blockedSince)}"
            Text(
                badge, color = AllternitStatic.StatusWarning, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clip(RoundedCornerShape(50)).background(AllternitStatic.StatusWarning.copy(alpha = 0.14f))
                    .padding(horizontal = 8.dp, vertical = 3.dp).testTag("codeLiveBlocked-${session.sessionId}"),
            )
        }
        if (set.openElsewhere) {
            Text(OnYourComputer.openElsewhereText(session.holders), color = AllternitStatic.StatusWarning, fontSize = 13.sp, modifier = Modifier.testTag("codeLiveElsewhere-${session.sessionId}"))
        }
        if (set.noResume) Text("This CLI can't resume a session by id.", color = c.textTertiary, fontSize = 13.sp)

        when {
            job != null && progress != null -> ProgressLine(progress, job, name, onCancel = { store.cancel(session) })
            failure != null -> FailureBox(failure, onDismiss = { store.dismiss(session.sessionId) })
            set.actions.isNotEmpty() -> {
                val pending = store.pending[session.sessionId]
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    set.actions.forEach { action ->
                        ActionPill(
                            label = if (pending == action) "Opening…" else action.label,
                            spoken = "${action.label}: $name",
                            primary = action.isMove,
                            busy = pending == action,
                            enabled = pending == null,
                            testTag = "codeLiveAction-${action.name}-${session.sessionId}",
                        ) {
                            if (action.isMove) {
                                // Eoj's rule: on a phone a Move always goes through the confirm sheet.
                                confirming = true
                            } else {
                                Haptics.perform(view, Haptics.Kind.Tap)
                                store.start(session, action, onOpenTerminal)
                            }
                        }
                    }
                }
            }
        }
        if (OnYourComputer.hasTerminal(session) || OnYourComputer.canSteer(session)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                session.terminalId?.takeIf { it.isNotEmpty() }?.let { id ->
                    ActionPill("Open", "Open: $name", primary = true, busy = false, enabled = true, testTag = "codeLiveOpen-${session.sessionId}") {
                        Haptics.perform(view, Haptics.Kind.Tap)
                        onOpenTerminal(id, name)
                    }
                }
                if (OnYourComputer.canSteer(session)) {
                    ActionPill("Steer", "Steer: $name", primary = false, busy = false, enabled = true, testTag = "codeLiveSteer-${session.sessionId}") { steering = true }
                }
            }
        }
    }

    // A blocked push for this row opens its terminal (or the steer sheet when it has none).
    val target = store.pushTarget
    LaunchedEffect(target, session.sessionId, session.terminalId) {
        val t = target ?: return@LaunchedEffect
        if (store.session(t)?.sessionId != session.sessionId) return@LaunchedEffect
        store.pushTarget = null
        val id = session.terminalId
        if (!id.isNullOrEmpty()) onOpenTerminal(id, name) else if (OnYourComputer.canSteer(session)) steering = true
    }

    if (steering) SteerSheet(session, name, store, onDone = { steering = false })

    if (confirming) {
        MoveConfirmSheet(
            session = session,
            onCancel = { confirming = false },
            onMove = {
                confirming = false
                Haptics.perform(view, Haptics.Kind.Tap)
                store.start(session, if (session.movable == "busy") OnYourComputer.RowAction.MoveWhenIdle else OnYourComputer.RowAction.Move, onOpenTerminal)
            },
        )
    }
}

/** A short message to a pane's CLI: typed into its terminal, or delivered through the Factory inbox, by the row's `steer` route. */
@Composable
private fun SteerSheet(session: LiveSession, name: String, store: TerminalSessionsStore, onDone: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LibrarySheet(title = "Steer", testTag = "codeSteerSheet", onDismiss = onDone, leading = LibrarySheetAction("Cancel", onClick = onDone)) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Steer $name", color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            Text(if (session.steer == "terminal") "Sent to its terminal as typed text." else "Delivered to its inbox.", color = c.textSecondary, fontSize = 13.sp)
            Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.bgTertiary).padding(10.dp)) {
                if (text.isEmpty()) Text("Say what it should do next", color = c.textTertiary, fontSize = 15.sp)
                BasicTextField(
                    text, { text = it }, maxLines = 5, textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), cursorBrush = SolidColor(c.textPrimary),
                    modifier = Modifier.fillMaxWidth().testTag("codeSteerField").semantics { contentDescription = "Steer message" },
                )
            }
            error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.testTag("codeSteerError")) }
            Row(Modifier.fillMaxWidth().padding(bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                SheetButton("Cancel", "Cancel", primary = false, testTag = "codeSteerCancel", modifier = Modifier.weight(1f), onClick = onDone)
                SheetButton(if (sending) "Sending…" else "Send", "Send to $name", primary = true, testTag = "codeSteerSend", modifier = Modifier.weight(1f)) {
                    if (sending || text.isBlank()) return@SheetButton
                    sending = true; error = null
                    scope.launch {
                        val failure = store.steer(session, text)
                        sending = false
                        if (failure != null) error = failure else { Haptics.perform(view, Haptics.Kind.Success); onDone() }
                    }
                }
            }
        }
    }
}

@Composable
private fun ActionPill(label: String, spoken: String, primary: Boolean, busy: Boolean, enabled: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.heightIn(min = 40.dp).clip(RoundedCornerShape(20.dp))
            .background(if (primary) c.textPrimary.copy(alpha = if (enabled) 1f else 0.4f) else c.bgTertiary)
            .testTag(testTag)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = spoken }
            .padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
        Text(label, color = if (primary) c.bgPrimary else if (enabled) c.textPrimary else c.textTertiary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** "Keeps: --model opus --dangerously-skip-permissions" as small monospace chips. */
@Composable
private fun FlagChips(chips: List<String>) {
    val c = AllternitTheme.colors
    Row(
        Modifier.horizontalScroll(rememberScrollState()).clearAndSetSemantics { contentDescription = "Keeps: " + chips.joinToString(" ") },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text("Keeps:", color = c.textTertiary, fontSize = 11.sp)
        chips.forEach { chip ->
            Text(
                chip, color = c.textSecondary, fontSize = 11.sp, fontFamily = CodeMono, maxLines = 1,
                modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(c.bgTertiary).padding(horizontal = 5.dp, vertical = 2.dp),
            )
        }
    }
}

@Composable
private fun ProgressLine(text: String, job: AdoptJob, name: String, onCancel: () -> Unit) {
    val c = AllternitTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 40.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.textSecondary)
            Text(text, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f).semantics { contentDescription = "Moving $name: $text" })
            if (job.state == "waiting_idle") {
                Text(
                    "Cancel", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.heightIn(min = 40.dp).testTag("codeLiveCancel")
                        .clickable(role = Role.Button, onClickLabel = "Cancel moving $name", onClick = onCancel)
                        .semantics { contentDescription = "Cancel moving $name" }
                        .padding(horizontal = 8.dp, vertical = 10.dp),
                )
            }
        }
        job.notice?.let { Text(it, color = c.textTertiary, fontSize = 12.sp) }
    }
}

@Composable
private fun FailureBox(failure: OnYourComputer.MoveErrorText, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val view = LocalView.current
    var copied by remember(failure) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.Top) {
            Text(failure.text, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.weight(1f).padding(top = 6.dp).testTag("codeLiveFailure"))
            Box(
                Modifier.size(32.dp).clickable(role = Role.Button, onClickLabel = "Dismiss", onClick = onDismiss).semantics { contentDescription = "Dismiss" },
                contentAlignment = Alignment.Center,
            ) { Icon(painterResource(DesignR.drawable.ph_x), contentDescription = null, tint = c.textTertiary, modifier = Modifier.size(12.dp)) }
        }
        failure.command?.let { command ->
            failure.cwd?.let { Text("In $it:", color = c.textSecondary, fontSize = 12.sp) }
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.bgTertiary).padding(8.dp),
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                SelectionContainer(Modifier.weight(1f)) {
                    Text(command, color = c.textPrimary, fontSize = 12.sp, fontFamily = CodeMono)
                }
                Text(
                    if (copied) "Copied" else "Copy", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.heightIn(min = 32.dp).testTag("codeLiveCopyCommand")
                        .clickable(role = Role.Button) {
                            copyCommand(context, command)
                            copied = true
                            Haptics.perform(view, Haptics.Kind.Success)
                        }
                        .semantics { contentDescription = if (copied) "Copied" else "Copy the command" }
                        .padding(horizontal = 4.dp, vertical = 6.dp),
                )
            }
        }
    }
}

/**
 * The Move confirm (web MoveConfirmSheet, iOS MoveConfirmSheet): what Move runs, the flags it keeps, and what
 * happens to the old window, with Move / Cancel.
 */
@Composable
internal fun MoveConfirmSheet(session: LiveSession, onCancel: () -> Unit, onMove: () -> Unit) {
    val c = AllternitTheme.colors
    val name = OnYourComputer.displayName(session)
    val holder = session.holders.firstOrNull()
    val holderText = holder?.let { OnYourComputer.holderLabel(it.app, it.pid) } ?: session.pid?.let { "pid $it" }
    val whenIdle = session.movable == "busy"
    val command = OnYourComputer.moveCommandLine(session.moveCommand)
    val flags = OnYourComputer.flagChips(session.carriedFlags)
    LibrarySheet(title = "Move here", testTag = "codeMoveSheet", onDismiss = onCancel, leading = LibrarySheetAction("Cancel", onClick = onCancel)) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text("Move $name here?", color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            if (command != null) {
                Box(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.bgTertiary)
                        .horizontalScroll(rememberScrollState()).testTag("codeMoveCommand")
                        .semantics { contentDescription = "Command: $command" },
                ) {
                    SelectionContainer {
                        Text(command, color = c.textPrimary, fontSize = 12.sp, fontFamily = CodeMono, softWrap = false, modifier = Modifier.padding(10.dp))
                    }
                }
            }
            if (flags.isNotEmpty()) FlagChips(flags)
            Text(OnYourComputer.confirmText(holder?.app, holderText, whenIdle), color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp, modifier = Modifier.testTag("codeMoveText"))
            Row(Modifier.fillMaxWidth().padding(bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                SheetButton("Cancel", "Cancel", primary = false, testTag = "codeMoveCancel", modifier = Modifier.weight(1f), onClick = onCancel)
                SheetButton(
                    if (whenIdle) "Move when idle" else "Move",
                    if (whenIdle) "Move $name when idle" else "Move $name here",
                    primary = true, testTag = "codeMoveConfirm", modifier = Modifier.weight(1f), onClick = onMove,
                )
            }
        }
    }
}

@Composable
private fun SheetButton(label: String, spoken: String, primary: Boolean, testTag: String, modifier: Modifier, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp))
            .then(if (primary) Modifier.background(c.textPrimary) else Modifier.background(c.bgTertiary).border(1.dp, c.borderSubtle, RoundedCornerShape(24.dp)))
            .testTag(testTag)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = spoken },
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = if (primary) c.bgPrimary else c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    }
}

private fun copyCommand(context: Context, text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText("Command", text))
}

// MARK: - On <computer> outside the Code home (drawer recents, Sessions overview; web OnThisComputerRows, R45.3/R51/R52)

/**
 * The shared live-sessions store for the shell (null until the shell has made its backend). While [enabled] and
 * the app is in the foreground it refreshes once, then every [periodMs] (0 = once per [refreshKey] change).
 * A runtime without the route (404), no computer, or a signed-out account leaves [TerminalSessionsStore.rows] empty.
 */
@Composable
fun rememberComputerSessions(enabled: Boolean, periodMs: Long = TerminalPoll.LIVE_SESSION_MS, refreshKey: Any? = null): TerminalSessionsStore? {
    val backend = com.allternit.feature.chat.PendingStart.backend ?: return null
    val store = remember(backend) { ComputerSessions.store(backend) }
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    var resumed by remember { mutableStateOf(owner.lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)) }
    androidx.compose.runtime.DisposableEffect(owner) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            if (event == androidx.lifecycle.Lifecycle.Event.ON_RESUME) resumed = true
            else if (event == androidx.lifecycle.Lifecycle.Event.ON_PAUSE) resumed = false
        }
        owner.lifecycle.addObserver(observer)
        onDispose { owner.lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(store, enabled && resumed, refreshKey) {
        if (!enabled || !resumed) return@LaunchedEffect
        while (true) {
            store.refreshLive()
            if (periodMs <= 0L) break
            kotlinx.coroutines.delay(periodMs)
        }
    }
    return store
}

/** "Working" / "Needs you · blocked 3m" / "Idle", or the Move's progress while one runs. */
private fun computerStatusText(session: LiveSession, job: AdoptJob?): String {
    job?.takeIf { !it.finished }?.let { j -> OnYourComputer.jobStateText(j.state)?.let { return it } }
    if (OnYourComputer.isBlocked(session)) return "Needs you · ${OnYourComputer.blockedLabel(session.blockedSince)}"
    return OnYourComputer.statusWord(session.status)
}

@Composable
private fun computerStatusColor(session: LiveSession): Color = when (session.status) {
    "busy", "working" -> AllternitTheme.colors.accentCode
    "blocked" -> AllternitStatic.StatusWarning
    "idle" -> AllternitStatic.StatusSuccess
    else -> AllternitTheme.colors.textTertiary
}

/** Folder (~/…), app · pid, "started N ago": the card body and the sheet's detail line. */
private fun computerDetails(session: LiveSession): List<String> = listOfNotNull(
    OnYourComputer.tildePath(session.cwd).takeIf { it.isNotEmpty() },
    OnYourComputer.appLine(session),
    OnYourComputer.startedAgo(session),
)

/** Which sheet a live row has open: its actions, or the Move confirm (a Move always asks first on a phone). */
private enum class ComputerSheet { Actions, ConfirmMove }

/**
 * Hold (long-press) on a live row or card: the peek (the last screen rows of its Allternit terminal, else what is
 * known about it) with the row's actions under it. Move goes through the confirm sheet.
 */
@Composable
private fun rememberComputerHold(
    session: LiveSession,
    store: TerminalSessionsStore,
    onOpenTerminal: (String, String) -> Unit,
    onSheet: (ComputerSheet) -> Unit,
): com.allternit.core.design.SessionHoldState {
    val name = OnYourComputer.displayName(session)
    val screen = !session.terminalId.isNullOrEmpty()
    return com.allternit.core.design.rememberSessionHold(
        title = name,
        screen = screen,
        emptyText = if (screen) "Nothing on screen yet." else "Running in ${OnYourComputer.harnessName(session.harness)} outside Allternit.",
        actions = {
            buildList {
                OnYourComputer.rowActions(session.movable, session.canCopy).actions.forEach { action ->
                    val icon = when (action) {
                        OnYourComputer.RowAction.Move, OnYourComputer.RowAction.MoveWhenIdle -> DesignR.drawable.ph_arrow_square_out
                        OnYourComputer.RowAction.Copy -> DesignR.drawable.ph_copy
                        OnYourComputer.RowAction.New -> DesignR.drawable.ph_plus
                    }
                    add(com.allternit.core.design.SessionHoldAction(action.label, icon) {
                        if (action.isMove) onSheet(ComputerSheet.ConfirmMove) else store.start(session, action, onOpenTerminal)
                    })
                }
                session.terminalId?.takeIf { it.isNotEmpty() }?.let { id ->
                    add(com.allternit.core.design.SessionHoldAction("Open", DesignR.drawable.ph_terminal_window) { onOpenTerminal(id, name) })
                }
                if (OnYourComputer.canSteer(session)) {
                    add(com.allternit.core.design.SessionHoldAction("Tell it what to do", DesignR.drawable.ph_chat_circle) { onSheet(ComputerSheet.Actions) })
                }
            }
        },
        load = {
            if (screen) store.screenRows(session)?.map { com.allternit.core.design.SessionHoldLine(user = false, text = it) }
            else listOfNotNull(session.doing?.let { com.allternit.core.design.SessionHoldLine(false, it) }) +
                computerDetails(session).map { com.allternit.core.design.SessionHoldLine(user = true, text = it) }
        },
    )
}

/**
 * One session in the drawer's Code recents "On <computer>" group: the CLI's logo, doing ?: name ?: folder, and a
 * status dot. Tap opens the actions sheet; hold shows the peek.
 */
@Composable
fun ComputerSessionRow(session: LiveSession, store: TerminalSessionsStore, onOpenTerminal: (terminalId: String, name: String) -> Unit) {
    var sheet by remember { mutableStateOf<ComputerSheet?>(null) }
    val name = OnYourComputer.displayName(session)
    val hold = rememberComputerHold(session, store, onOpenTerminal) { sheet = it }
    com.allternit.core.design.SessionHoldOverlay(hold)
    val dot = computerStatusColor(session)
    com.allternit.core.design.QuietSessionRow(
        title = name,
        testTag = "drawerLive-${session.sessionId}",
        onLongClick = hold::show,
        onClick = { sheet = ComputerSheet.Actions },
        leading = {
            Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
                com.allternit.core.design.SessionRuntimeMark(OnYourComputer.logoKey(session), 20.dp)
            }
        },
        status = {
            Box(
                Modifier.size(7.dp).clip(CircleShape).background(dot)
                    .semantics { contentDescription = computerStatusText(session, store.adoptJobs[session.sessionId]) },
            )
        },
    )
    ComputerSessionSheets(session, store, sheet, onSheet = { sheet = it }, onOpenTerminal = { id, n -> sheet = null; onOpenTerminal(id, n) })
}

/**
 * One session as a Sessions overview card (List, Grid or Deck): logo, doing ?: name ?: folder, "<CLI> · <computer>";
 * body folder (~/…), app · pid, started N ago; footer one line: status, then the one main action. Every line is a
 * single line (ellipsis), so nothing wraps or clips. Tap opens the actions sheet; hold shows the peek.
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun ComputerSessionCard(
    session: LiveSession,
    store: TerminalSessionsStore,
    onOpenTerminal: (terminalId: String, name: String) -> Unit,
    layout: SessionCardLayout,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var sheet by remember { mutableStateOf<ComputerSheet?>(null) }
    val name = OnYourComputer.displayName(session)
    val harness = OnYourComputer.harnessName(session.harness)
    val job = store.adoptJobs[session.sessionId]
    val running = job != null && !job.finished
    val set = OnYourComputer.rowActions(session.movable, session.canCopy)
    val pending = store.pending[session.sessionId]
    val hold = rememberComputerHold(session, store, onOpenTerminal) { sheet = it }
    com.allternit.core.design.SessionHoldOverlay(hold)
    val open: (String, String) -> Unit = { id, n -> sheet = null; onOpenTerminal(id, n) }
    val status = computerStatusText(session, job)
    val details = computerDetails(session)
    SessionCard(
        model = SessionCardModel(
            runtime = OnYourComputer.logoKey(session),
            title = name,
            subtitle = "$harness · ${session.machineName.ifEmpty { "Your computer" }}",
        ),
        layout = layout,
        working = session.status == "busy" || session.status == "working",
        accent = c.accentCode,
        chrome = layout != SessionCardLayout.List,
        modifier = modifier
            .testTag("overviewLive-${session.sessionId}")
            .combinedClickable(role = Role.Button, onLongClickLabel = "Preview and actions", onLongClick = hold::show) { sheet = ComputerSheet.Actions }
            .semantics { contentDescription = "$name, $harness, $status" }
            .then(if (layout == SessionCardLayout.List) Modifier.padding(horizontal = 20.dp) else Modifier),
    ) {
        details.firstOrNull()?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        details.drop(1).takeIf { it.isNotEmpty() }?.let {
            Text(it.joinToString(" · "), color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (layout == SessionCardLayout.Deck) Spacer(Modifier.weight(1f))
        // The footer: status (it gives way first), then the one main action. One line, never wraps.
        Row(Modifier.fillMaxWidth().heightIn(min = 32.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (running) CircularProgressIndicator(Modifier.size(10.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
            else Box(Modifier.size(7.dp).clip(CircleShape).background(computerStatusColor(session)))
            Text(
                status, color = if (OnYourComputer.isBlocked(session)) AllternitStatic.StatusWarning else c.textSecondary,
                fontSize = 11.5.sp, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            val terminal = session.terminalId?.takeIf { it.isNotEmpty() }
            val main = set.actions.firstOrNull()
            if (!running) when {
                main != null -> FooterPill(
                    label = if (pending == main) "Opening…" else if (main.isMove) "Move here" else if (main == OnYourComputer.RowAction.New) "New session" else "Copy",
                    spoken = "${main.label}: $name", enabled = pending == null, testTag = "overviewLiveMain-${session.sessionId}",
                ) {
                    if (main.isMove) sheet = ComputerSheet.ConfirmMove else { Haptics.perform(view, Haptics.Kind.Tap); store.start(session, main, open) }
                }
                terminal != null -> FooterPill("Open", "Open: $name", enabled = true, testTag = "overviewLiveOpen-${session.sessionId}") {
                    Haptics.perform(view, Haptics.Kind.Tap)
                    open(terminal, name)
                }
            }
        }
    }
    ComputerSessionSheets(session, store, sheet, onSheet = { sheet = it }, onOpenTerminal = open)
}

/** A small one-line pill for the card footer (dark = the main action). */
@Composable
private fun FooterPill(label: String, spoken: String, enabled: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 28.dp).clip(RoundedCornerShape(14.dp)).background(c.textPrimary.copy(alpha = if (enabled) 1f else 0.4f))
            .testTag(testTag)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = spoken }
            .padding(horizontal = 10.dp, vertical = 5.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = c.bgPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, softWrap = false)
    }
}

/** The row's sheets: the actions sheet, or the Move confirm. */
@Composable
private fun ComputerSessionSheets(
    session: LiveSession,
    store: TerminalSessionsStore,
    sheet: ComputerSheet?,
    onSheet: (ComputerSheet?) -> Unit,
    onOpenTerminal: (String, String) -> Unit,
) {
    val view = LocalView.current
    when (sheet) {
        null -> Unit
        ComputerSheet.ConfirmMove -> MoveConfirmSheet(
            session = session,
            onCancel = { onSheet(ComputerSheet.Actions) },
            onMove = {
                Haptics.perform(view, Haptics.Kind.Tap)
                store.start(session, if (session.movable == "busy") OnYourComputer.RowAction.MoveWhenIdle else OnYourComputer.RowAction.Move, onOpenTerminal)
                // Back to the actions sheet, which follows the Move's progress.
                onSheet(ComputerSheet.Actions)
            },
        )
        ComputerSheet.Actions -> ComputerSessionSheet(session, store, onOpenTerminal, onMove = { onSheet(ComputerSheet.ConfirmMove) }, onDismiss = { onSheet(null) })
    }
}

/**
 * Tap on a live row or card (R45.3): who it is (logo, title, CLI · computer, folder, app · pid, started), its state,
 * then Move here (main; asks first), Open a copy, New session here, Open (an Allternit terminal), and "Tell it what
 * to do" (steer) when the runtime can send it text. A running Move shows its progress and Cancel instead.
 */
@Composable
fun ComputerSessionSheet(
    session: LiveSession,
    store: TerminalSessionsStore,
    onOpenTerminal: (terminalId: String, name: String) -> Unit,
    onMove: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val name = OnYourComputer.displayName(session)
    val harness = OnYourComputer.harnessName(session.harness)
    val set = OnYourComputer.rowActions(session.movable, session.canCopy)
    val job = store.adoptJobs[session.sessionId]
    val progress = job?.takeIf { !it.finished }?.let { OnYourComputer.jobStateText(it.state) }
    val failure = job?.takeIf { it.state == "failed" }?.let { OnYourComputer.moveErrorText(it.code, it.error) }
    val pending = store.pending[session.sessionId]
    var text by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var steerError by remember { mutableStateOf<String?>(null) }
    LibrarySheet(title = session.machineName.ifEmpty { "Your computer" }, testTag = "computerSessionSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Done", onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                com.allternit.core.design.SessionRuntimeMark(OnYourComputer.logoKey(session), 36.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(name, color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
                    Text("$harness · ${computerStatusText(session, job)}", color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            computerDetails(session).takeIf { it.isNotEmpty() }?.let {
                Text(it.joinToString(" · "), color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            if (set.openElsewhere) Text(OnYourComputer.openElsewhereText(session.holders), color = AllternitStatic.StatusWarning, fontSize = 13.sp)
            if (set.noResume) Text("This CLI can't resume a session by id.", color = c.textTertiary, fontSize = 13.sp)
            when {
                job != null && progress != null -> ProgressLine(progress, job, name, onCancel = { store.cancel(session) })
                failure != null -> FailureBox(failure, onDismiss = { store.dismiss(session.sessionId) })
                else -> {
                    set.actions.forEachIndexed { i, action ->
                        SheetButton(
                            label = if (pending == action) "Opening…" else action.label,
                            spoken = "${action.label}: $name",
                            primary = i == 0,
                            testTag = "computerSheet-${action.name}",
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            if (pending != null) return@SheetButton
                            if (action.isMove) onMove() else { Haptics.perform(view, Haptics.Kind.Tap); store.start(session, action, onOpenTerminal) }
                        }
                    }
                    session.terminalId?.takeIf { it.isNotEmpty() }?.let { id ->
                        SheetButton("Open", "Open: $name", primary = set.actions.isEmpty(), testTag = "computerSheetOpen", modifier = Modifier.fillMaxWidth()) {
                            Haptics.perform(view, Haptics.Kind.Tap)
                            onOpenTerminal(id, name)
                        }
                    }
                }
            }
            if (OnYourComputer.canSteer(session)) {
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(c.fillNeutral).padding(start = 14.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box(Modifier.weight(1f)) {
                        if (text.isEmpty()) Text("Tell it what to do", color = c.textTertiary, fontSize = 15.sp, maxLines = 1)
                        BasicTextField(
                            text, { text = it; steerError = null }, maxLines = 4, textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), cursorBrush = SolidColor(c.textPrimary),
                            modifier = Modifier.fillMaxWidth().testTag("computerSheetSteer").semantics { contentDescription = "Tell $name what to do" },
                        )
                    }
                    FooterPill(if (sending) "Sending…" else "Send", "Send to $name", enabled = !sending && text.isNotBlank(), testTag = "computerSheetSend") {
                        sending = true
                        scope.launch {
                            val error = store.steer(session, text)
                            sending = false
                            if (error != null) steerError = error else { text = ""; Haptics.perform(view, Haptics.Kind.Success) }
                        }
                    }
                }
                steerError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
            }
            Spacer(Modifier.height(8.dp))
        }
    }
}
