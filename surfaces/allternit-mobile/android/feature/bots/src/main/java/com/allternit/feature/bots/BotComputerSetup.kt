package com.allternit.feature.bots

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.background
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.AppLogo
import com.allternit.core.design.HoldButton
import com.allternit.core.design.ProviderLogoMark
import com.allternit.core.design.R as DesignR
import com.allternit.core.rfb.ComputerCopy
import com.allternit.core.rfb.ComputerRecord
import com.allternit.core.rfb.ComputersApi
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

// A bot computer's setup (web twin: ai #1860, ComputerSetupSheet.tsx): what it is, the coding agents signed in on it, when
// it sleeps, its last copy and the way back to one. Every card uses a route that exists and hides when this computer has
// none. Signing in and erasing already have a home, so those rows link to it.

/** A coding agent on the computer the app is running on. */
class AgentSignIn(val id: String, val name: String, val logoKey: String?, val signedIn: Boolean)

/** What the shell knows about one computer ([BotsHost.computerExtras]). */
class BotComputerExtras(
    /** Empty unless the app is running on this computer, the only one whose sign-ins it can see. */
    val signIns: List<AgentSignIn>,
    /** Opens a cloud computer's own page in Computers, where it can be erased. Null when it has none. */
    val openDetails: (() -> Unit)?,
)

/** Your own machine: it can't be put to sleep or copied from here. `host` runs the service itself, `fabric` is paired. */
private val OWN_PROVIDERS = setOf("host", "fabric")

/** This server or this computer has no copies. */
private val NO_COPIES = setOf(400, 404, 405, 409, 501)

/** A server in between gave up waiting: the computer may still have done it. */
private val NO_REAL_ANSWER = setOf(408, 502, 503, 504)

private val SLEEP_CHOICES: List<Pair<Long?, String>> = listOf(
    15 * 60L to "After 15 minutes",
    30 * 60L to "After 30 minutes",
    3600L to "After 1 hour",
    4 * 3600L to "After 4 hours",
    24 * 3600L to "After 24 hours",
    null to "Never",
)

/**
 * Making a copy and going back to one. They outlive the sheet: closing it must not drop a request that is changing the
 * computer, and a sheet opened again shows it still running. Main thread only.
 */
internal object ComputerCopyWork {
    enum class Kind { Copy, GoBack }
    data class State(val busy: Kind? = null, val error: String? = null, val notice: String? = null, /** Finished requests. */ val done: Int = 0)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val states = mutableStateMapOf<String, State>()

    fun of(id: String): State = states[id] ?: State()

    /** A newly opened sheet doesn't repeat an old answer. */
    fun clearAnswer(id: String) {
        val s = states[id] ?: return
        if (s.busy == null) states[id] = State(done = s.done)
    }

    fun makeCopy(id: String) = run(id, Kind.Copy, "Copy made.", "Couldn’t make a copy. Try again.",
        "The connection dropped before Allternit answered. The copy may still be made. Check Last copy before you try again.") { ComputersApi.makeCopy(id) }

    fun goBack(id: String, copy: ComputerCopy, onRestored: suspend () -> Unit) =
        run(id, Kind.GoBack, "Back to the copy from ${copyWhen(copy.createdAt)}.", "Couldn’t go back to that copy. Try again.",
            "The connection dropped before Allternit answered. The computer may already be back at that copy. Look at its screen before you try again.") {
            ComputersApi.goBackTo(id, copy.id).also { if (it is ComputersApi.Result.Ok) onRestored() }
        }

    private fun run(id: String, kind: Kind, notice: String, fallback: String, lost: String, block: suspend () -> ComputersApi.Result<Unit>) {
        val before = of(id)
        if (before.busy != null) return
        states[id] = State(busy = kind, done = before.done)
        scope.launch {
            val r = block()
            states[id] = when (r) {
                is ComputersApi.Result.Ok -> State(notice = notice, done = before.done + 1)
                is ComputersApi.Result.Failed -> State(error = if (r.status == null || r.status in NO_REAL_ANSWER) lost else setupError(r, fallback), done = before.done + 1)
            }
        }
    }
}

/** A server fault shows [fallback]; anything else says what the server said. */
private fun setupError(r: ComputersApi.Result.Failed, fallback: String): String {
    val status = r.status
    return if (status != null && status >= 500) fallback else r.message
}

/** "today, 3:04 PM" or "Dec 3, 3:04 PM". Some servers send UTC without a zone. */
internal fun copyWhen(raw: String, today: LocalDate = LocalDate.now(), zone: ZoneId = ZoneId.systemDefault()): String {
    val at = copyInstant(raw)?.atZone(zone) ?: return raw
    val time = at.format(DateTimeFormatter.ofPattern("h:mm a", Locale.US))
    return if (at.toLocalDate() == today) "today, $time" else "${at.format(DateTimeFormatter.ofPattern("MMM d", Locale.US))}, $time"
}

private fun copyInstant(raw: String): Instant? = runCatching { OffsetDateTime.parse(raw).toInstant() }.getOrNull()
    ?: runCatching { LocalDateTime.parse(raw.replace(' ', 'T')).toInstant(ZoneOffset.UTC) }.getOrNull()

private fun describe(r: ComputerRecord): String {
    fun gb(mb: Int) = "${Math.round(mb / 1024.0)}\u00A0GB"
    val os = when (r.os?.lowercase()) {
        "linux" -> "Linux"
        "macos" -> "macOS"
        "windows" -> "Windows"
        "ubuntu" -> "Ubuntu"
        "android" -> "Android"
        else -> r.os
    }
    return listOfNotNull(
        os?.takeIf { it.isNotBlank() },
        r.cpuCores?.takeIf { it > 0 }?.let { "$it cores" },
        r.memoryMb?.takeIf { it > 0 }?.let { "${gb(it)}\u00A0memory" },
        r.diskMb?.takeIf { it > 0 }?.let { "${gb(it)}\u00A0disk" },
    ).joinToString(" · ")
}

/** The Setup sheet, opened from a bot's Computer screen. */
@Composable
internal fun ComputerSetupSheet(computer: ComputerRecord, bot: BotRecord, host: BotsHost, onChanged: (ComputerRecord) -> Unit, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val own = computer.provider in OWN_PROVIDERS
    // A computer several bots share has no bot on its row.
    val shared = computer.botId != bot.id
    var extras by remember(computer.id) { mutableStateOf<BotComputerExtras?>(null) }
    LaunchedEffect(computer.id) { extras = host.computerExtras?.invoke(listOfNotNull(computer.id, computer.nativeId)) }
    LibrarySheet("Setup", "computerSetup", onDismiss, trailing = LibrarySheetAction("Done", bold = true, testTag = "computerSetupDone") { onDismiss() }) {
        Column(
            Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(top = 4.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(painterResource(if (own) DesignR.drawable.ph_laptop else DesignR.drawable.ph_cloud), null, tint = c.textPrimary, modifier = Modifier.size(24.dp))
                Column(Modifier.weight(1f)) {
                    Text(computer.name.ifBlank { "Computer" }, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                    describe(computer).takeIf { it.isNotEmpty() }?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp) }
                    if (!own) Text(if (shared) "Shared by your bots" else "${bot.displayName} uses it", color = c.textSecondary, fontSize = 13.sp)
                }
                val (label, dot) = when (computer.status) {
                    "running" -> "Running" to AllternitStatic.StatusSuccess
                    "creating" -> "Setting up" to AllternitStatic.StatusWarning
                    "error" -> "Error" to AllternitStatic.StatusError
                    "deleted" -> "Deleted" to c.textTertiary
                    else -> "Stopped" to c.textTertiary
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Dot(dot)
                    Text(label, color = c.textPrimary, fontSize = 13.sp)
                }
            }
            extras?.signIns?.takeIf { it.isNotEmpty() }?.let { SignIns(it) { onDismiss(); host.openSettingsPage("subscriptions") } }
            if (!own) {
                SleepCard(computer, onChanged)
                StartOver(computer, bot, shared, extras?.openDetails?.let { open -> { onDismiss(); open() } })
            }
        }
    }
}

@Composable
private fun SetupCard(label: String, testTag: String, content: @Composable ColumnScope.() -> Unit) {
    RowGroup(Modifier.testTag(testTag)) {
        Text(label, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp).semantics { heading() })
        content()
    }
}

/** A title and a detail with the row's own control on the right. */
@Composable
private fun SetupRow(title: String, detail: String, control: (@Composable () -> Unit)? = null) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text(detail, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
        }
        control?.invoke()
    }
}

@Composable
private fun SetupLine(text: String, error: Boolean) = Text(
    text, color = if (error) AllternitStatic.StatusError else AllternitTheme.colors.textSecondary, fontSize = 13.sp, lineHeight = 18.sp,
    modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
)

/** The value and a caret; a tap lists the choices. */
@Composable
private fun <T> Choice(label: String, text: String, testTag: String, enabled: Boolean, options: List<Pair<T, String>>, onPick: (T) -> Unit) {
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.heightIn(min = 44.dp).clip(CircleShape).background(c.fillNeutral).testTag(testTag)
                .clickable(enabled = enabled, role = Role.DropdownList) { open = true }
                .semantics { contentDescription = "$label: $text" }.padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(text, color = if (enabled) c.textPrimary else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1)
            Icon(painterResource(DesignR.drawable.ph_caret_down), null, tint = c.textSecondary, modifier = Modifier.size(11.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary) {
            options.forEach { (value, name) ->
                DropdownMenuItem(text = { Text(name, color = c.textPrimary, fontSize = 15.sp) }, onClick = { open = false; onPick(value) })
            }
        }
    }
}

/** Sign-in itself lives in Settings > Connections. */
@Composable
private fun SignIns(agents: List<AgentSignIn>, onOpenConnections: () -> Unit) {
    val c = AllternitTheme.colors
    SetupCard("Agents signed in", "computerSetupAgents") {
        agents.forEachIndexed { i, a ->
            Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                if (a.logoKey != null) AppLogo(a.name, id = a.logoKey, size = 24.dp) else ProviderLogoMark(a.id, 24.dp)
                Text(a.name, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                if (a.signedIn) Text("Signed in", color = c.textSecondary, fontSize = 13.sp)
                else Pill("Sign in", "computerSetupSignIn_${a.id}", onClick = onOpenConnections)
            }
            if (i < agents.lastIndex) Hairline()
        }
    }
}

@Composable
private fun SleepCard(computer: ComputerRecord, onChanged: (ComputerRecord) -> Unit) {
    val scope = rememberCoroutineScope()
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val value = computer.idleTimeoutSecs
    val current = SLEEP_CHOICES.firstOrNull { it.first == value }?.second ?: "After ${(value ?: 0L) / 60} minutes"
    SetupCard("Sleep", "computerSetupSleep") {
        SetupRow("Sleep when idle", "Files and sign-ins stay. Start it again from its screen.") {
            Choice("Sleep when idle", if (saving) "Saving…" else current, "computerSetupSleepChoice", !saving, SLEEP_CHOICES) { next ->
                if (next != value) scope.launch {
                    saving = true
                    error = null
                    when (val r = ComputersApi.setIdleTimeout(computer.id, next)) {
                        is ComputersApi.Result.Ok -> onChanged(computer.copy(idleTimeoutSecs = next))
                        is ComputersApi.Result.Failed -> error =
                            if (r.status == 409) "This computer is still being set up. Try again in a few minutes."
                            else setupError(r, "Couldn’t save the sleep setting. Try again.")
                    }
                    saving = false
                }
            }
        }
        error?.let { SetupLine(it, error = true) }
    }
}

@Composable
private fun StartOver(computer: ComputerRecord, bot: BotRecord, shared: Boolean, onErase: (() -> Unit)?) {
    var copies by remember { mutableStateOf<List<ComputerCopy>?>(null) }
    var unsupported by remember { mutableStateOf(false) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableStateOf(0) }
    var picked by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(computer.id) { ComputerCopyWork.clearAnswer(computer.id) }
    val work = ComputerCopyWork.of(computer.id)
    LaunchedEffect(computer.id, work.done, attempt) {
        loadError = null
        when (val r = ComputersApi.copies(computer.id)) {
            is ComputersApi.Result.Ok -> copies = r.value
            is ComputersApi.Result.Failed ->
                if (r.status in NO_COPIES) unsupported = true else loadError = setupError(r, "Couldn’t load this computer’s copies.")
        }
    }
    if (unsupported && onErase == null) return
    val busy = work.busy != null
    val list = copies.orEmpty()
    val chosen = list.firstOrNull { it.id == picked } ?: list.firstOrNull()
    SetupCard("Start over", "computerSetupStartOver") {
        val problem = loadError
        if (!unsupported) {
            if (problem != null) SetupRow("Last copy", problem) { Pill("Try again", "computerSetupCopiesRetry") { attempt++ } }
            else SetupRow(
                "Last copy",
                when {
                    copies == null -> "Checking…"
                    list.isEmpty() -> "No copy yet. Make one before a big change."
                    else -> "From ${copyWhen(list.first().createdAt)}."
                },
            ) {
                val copying = work.busy == ComputerCopyWork.Kind.Copy
                Pill(if (copying) "Making a copy…" else "Make a copy", "computerSetupMakeCopy", enabled = !busy && copies != null, busy = copying) {
                    picked = null
                    ComputerCopyWork.makeCopy(computer.id)
                }
            }
            if (chosen != null && problem == null) {
                Hairline()
                SetupRow("Go back", "Restores the copy from ${copyWhen(chosen.createdAt)}. Changes since then are lost${if (shared) ", for every bot on this computer" else ""}.")
                Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (list.size > 1) Choice("Copy to go back to", copyWhen(chosen.createdAt).replaceFirstChar { it.uppercase() }, "computerSetupCopyChoice", !busy,
                        list.map { it.id to copyWhen(it.createdAt).replaceFirstChar { ch -> ch.uppercase() } }) { picked = it }
                    HoldButton(if (work.busy == ComputerCopyWork.Kind.GoBack) "Going back…" else "Hold to go back", "computerSetupGoBack", enabled = !busy, deferDelete = false) {
                        ComputerCopyWork.goBack(computer.id, chosen) { BotDesktopStore.refresh(bot.id) }
                    }
                }
            }
            work.error?.let { SetupLine(it, error = true) }
            work.notice?.let { SetupLine(it, error = false) }
        }
        if (onErase != null) {
            if (!unsupported) Hairline()
            SetupRow("Erase this computer", "Deletes every file and sign-in. It’s in this computer’s settings.") { Pill("Open", "computerSetupErase", onClick = onErase) }
        }
    }
}
