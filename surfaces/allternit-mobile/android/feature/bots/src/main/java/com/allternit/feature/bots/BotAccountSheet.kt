package com.allternit.feature.bots

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.billing.AccountPlan
import com.allternit.feature.chat.AccountInfo
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ThreadAccounts
import com.allternit.feature.chat.ThreadAccountsState
import com.allternit.feature.chat.rememberThreadAccounts
import java.time.Duration
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

/** The bot card as a sheet, opened from the bot's avatar in a thread: brain, plan usage, this thread's account. */
@Composable
internal fun BotAccountSheet(
    bot: BotRecord,
    brain: String,
    backend: ChatBackend,
    sessionId: String?,
    busy: Boolean,
    onCall: () -> Unit,
    signIn: (@Composable (provider: String, vendor: String, accountId: String?, onDone: () -> Unit, onDismiss: () -> Unit) -> Unit)?,
    onOpenAccountSettings: () -> Unit,
    onDismiss: () -> Unit,
) {
    // The thread's view, and the account to sign in again (null = add one).
    var signing by remember { mutableStateOf<Pair<ThreadAccounts, String?>?>(null) }
    val c = AllternitTheme.colors
    val state = rememberThreadAccounts(backend, sessionId, busy)
    LibrarySheet(title = bot.displayName, testTag = "botAccountSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                BotAvatar(bot, 44.dp)
                Text(brain, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                Button(onClick = onCall, modifier = Modifier.heightIn(min = 48.dp).testTag("botAccountCall")) { Text("Call") }
            }
            if (state != null) AccountSection(
                state, busy, inApp = signIn != null,
                onSignIn = { view, id -> signing = view to id },
                onAddAccount = { view ->
                    if (signIn != null && view.signsInHere) signing = view to null else onOpenAccountSettings()
                    Unit
                },
            )
        }
    }
    val (target, account) = signing ?: (null to null)
    val provider = target?.provider
    if (signIn != null && target != null && provider != null) {
        // A new login never moves the thread; the person picks it in the reloaded list.
        signIn(provider, target.toolName, account, { state?.reload() }, { signing = null })
    }
}

@Composable
private fun AccountSection(
    state: ThreadAccountsState,
    busy: Boolean,
    inApp: Boolean,
    onSignIn: (ThreadAccounts, String) -> Unit,
    onAddAccount: (ThreadAccounts) -> Unit,
) {
    val view = state.view
    if (view == null) {
        if (state.loading) Muted("Loading account…")
        else Retry(state.loadError ?: "Couldn't load the account.", state::reload)
        return
    }
    if (state.failed && !state.loading) Retry(state.loadError ?: "Couldn't refresh. This may be out of date.", state::reload)
    if (view.kind == "none") {
        // API-key and local brains have no section; the Cloud brain has the plan's month.
        if (view.provider == "allternit") CloudUsage()
        return
    }
    val current = view.currentAccount
    Caption(listOfNotNull("Plan usage", current?.plan).joinToString(" · "))
    when {
        current == null -> Muted("Usage not available")
        !current.authenticated -> Muted("Needs sign-in")
        current.usageState == "error" -> Retry("Couldn't load usage.", state::reload)
        current.usageState != "ok" || current.windows.isEmpty() -> Muted("Usage not available")
        else -> {
            current.windows.forEach { w -> Meter(w.label, w.usedRatio, w.resetAt?.let { "Resets " + clock(it) }) }
            asOf(current)?.let { Muted(it) }
        }
    }

    if (view.accounts.isEmpty() && !view.canAdd) return
    Caption("Account for this thread")
    val remote = state.forbidden || view.blocked == "remote_runtime"
    val working = busy || view.blocked == "busy"
    val off = remote || working || view.blocked != null || !view.canSwitch || state.switching
    view.accounts.forEach { account ->
        // On a computer that isn't theirs, only the configured account is shown.
        if (!remote || account.id == view.current) {
            AccountRow(account, account.id == view.current, !off && account.authenticated) { state.pick(account.id) }
            if (!account.authenticated && !remote && inApp && view.signsInHere) {
                TextButton(
                    onClick = { onSignIn(view, account.id) },
                    modifier = Modifier.padding(start = 22.dp).heightIn(min = 48.dp).testTag("botAccountSignIn_${account.id}")
                        .semantics { contentDescription = "Sign in to ${account.name}" },
                ) { Text("Sign in") }
            }
        }
    }
    when {
        remote -> Muted("Change accounts on the computer that runs ${view.toolName}")
        working -> Muted("Wait for the reply to finish")
        view.blocked == "child_thread" -> Muted("This side thread uses its main thread's account")
        state.switching -> Muted("Switching…")
        view.canSwitch && view.accounts.size > 1 -> Muted("Only this thread changes. Shares recent messages with that account.")
    }
    state.switchError?.let { Muted(it, AllternitStatic.StatusError) }
    PausedOffer(view, !off, state::pick)
    if (view.canAdd && !remote) AddRow(view, inApp && view.signsInHere) { onAddAccount(view) }
}

@Composable
private fun PausedOffer(view: ThreadAccounts, enabled: Boolean, pick: (String) -> Unit) {
    if (!view.paused) return
    val reset = view.resetAt?.let { " · resets " + clock(Instant.ofEpochMilli(it)) }.orEmpty()
    Muted("Paused at the usage limit$reset")
    view.others.forEach { other ->
        Button(enabled = enabled, onClick = { pick(other.id) }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
            Text("Continue on ${other.label}", maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun AccountRow(account: AccountInfo, selected: Boolean, enabled: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val window = account.windows.firstOrNull()?.takeIf { account.usageState == "ok" }
    val detail = listOfNotNull(
        account.plan,
        when {
            !account.authenticated -> "Needs sign-in"
            window != null -> listOfNotNull("${window.label} ${percent(window.usedRatio)}%", asOf(account)).joinToString(" · ")
            else -> "Usage not available"
        },
    ).joinToString(" · ")
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(10.dp))
            .background(if (selected) c.fillNeutral else Color.Transparent)
            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp).testTag("botAccount_${account.id}"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(if (selected) "✓" else "", color = c.textPrimary, modifier = Modifier.width(22.dp))
        Column(Modifier.weight(1f)) {
            Text(account.name, color = c.textPrimary, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(detail, color = c.textSecondary, fontSize = 12.sp)
        }
    }
}

@Composable
private val ThreadAccounts.signsInHere: Boolean get() = kind == "cli" && provider != null

@Composable
private fun AddRow(view: ThreadAccounts, here: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = if (here) "Sign in to another account" else "Open Connections", onClick = onClick)
            .padding(start = 32.dp, end = 10.dp, top = 6.dp, bottom = 6.dp).testTag("botAccountAdd"),
        verticalArrangement = Arrangement.Center,
    ) {
        Text("Add account", color = c.textPrimary, fontSize = 14.sp)
        if (!here) Text("Open Connections", color = c.textSecondary, fontSize = 12.sp)
    }
}

@Composable
private fun CloudUsage() {
    LaunchedEffect(Unit) { AccountPlan.load() }
    Caption(listOfNotNull("Plan usage", AccountPlan.planName).joinToString(" · "))
    val usage = AccountPlan.usage?.takeIf { it.weeklyLimit > 0 && it.weeklyUsed.isFinite() }
    if (usage == null) {
        Muted(if (AccountPlan.isLoading) "Loading usage…" else "Usage not available")
        return
    }
    val reset = usage.resetsAt?.let { text -> runCatching { "Resets " + clock(Instant.parse(text)) }.getOrNull() }
    Meter("This month", (usage.weeklyUsed / usage.weeklyLimit).coerceIn(0.0, 1.0), reset)
}

@Composable
private fun Meter(label: String, ratio: Double, reset: String?) {
    val c = AllternitTheme.colors
    val tone = when { ratio >= 0.95 -> AllternitStatic.StatusError; ratio >= 0.8 -> AllternitStatic.StatusWarning; else -> c.textPrimary }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp).semantics(mergeDescendants = true) {}) {
        Row {
            Text(label, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
            Text("${percent(ratio)}% used", color = c.textSecondary, fontSize = 14.sp)
        }
        Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(4.dp).clip(CircleShape).background(c.fillNeutral)) {
            Box(Modifier.fillMaxWidth(ratio.toFloat()).fillMaxHeight().background(tone))
        }
        reset?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(top = 4.dp)) }
    }
}

@Composable
private fun Caption(text: String) =
    Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 14.dp, bottom = 4.dp))

@Composable
private fun Muted(text: String, color: Color = AllternitTheme.colors.textSecondary) =
    Text(text, color = color, fontSize = 12.sp, modifier = Modifier.padding(vertical = 6.dp))

@Composable
private fun Retry(text: String, onRetry: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
        TextButton(onClick = onRetry, modifier = Modifier.heightIn(min = 48.dp)) { Text("Retry") }
    }
}

private fun percent(ratio: Double) = (ratio * 100).toInt()

private fun clock(at: Instant): String {
    val zoned = at.atZone(ZoneId.systemDefault())
    val today = zoned.toLocalDate() == java.time.LocalDate.now()
    return zoned.format(DateTimeFormatter.ofPattern(if (today) "h:mm a" else "MMM d, h:mm a"))
}

/** A reading from the last run, or older than 10 minutes, says when it was taken. */
private fun asOf(account: AccountInfo): String? {
    val at = account.observedAt ?: return if (account.source == "last_run") "as of the last run" else null
    val stale = account.source == "last_run" || Duration.between(at, Instant.now()).toMinutes() >= 10
    return if (stale) "as of " + clock(at) else null
}
