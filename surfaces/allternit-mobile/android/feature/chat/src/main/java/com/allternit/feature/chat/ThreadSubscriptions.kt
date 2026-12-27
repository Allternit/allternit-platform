package com.allternit.feature.chat

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

internal data class SubscriptionState(
    val tool: String,
    val current: String,
    val others: List<AccountInfo>,
    val paused: Boolean,
    val approaching: Boolean,
    val reset: String?,
    val saving: Boolean,
    val error: String?,
    val pick: (String) -> Unit,
)

internal val LocalThreadSubscriptions = compositionLocalOf<SubscriptionState?> { null }

/** The composer's view of [rememberThreadAccounts]: only when this thread can move to another account. */
@Composable
internal fun rememberSubscriptions(backend: ChatBackend, id: String?, busy: Boolean): SubscriptionState? {
    if (busy) return null
    val state = rememberThreadAccounts(backend, id, false) ?: return null
    val view = state.view ?: return null
    if (!view.canSwitch || view.blocked != null || state.forbidden || view.others.isEmpty()) return null
    val reset = view.resetAt?.let {
        java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(it))
    }
    return SubscriptionState(view.toolName, view.currentAccount?.label ?: "Account", view.others,
        view.paused, view.approaching, reset, state.switching, state.switchError, state::pick)
}

@Composable
fun SubscriptionChip() = SubscriptionChip(LocalThreadSubscriptions.current)

@Composable
internal fun SubscriptionChip(state: SubscriptionState?, notice: Boolean = false) {
    state ?: return
    var open by remember { mutableStateOf(false) }
    androidx.compose.foundation.layout.Box {
        TextButton(enabled = !state.saving, onClick = { open = true },
            contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 6.dp)) {
            Text(when {
                state.saving -> "Switching…"
                notice -> "Switch account ▾"
                else -> state.current.take(10) + (if (state.current.length > 10) "…" else "") + " ▾"
            }, style = MaterialTheme.typography.labelSmall, maxLines = 1)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            Text(state.tool + " · This thread", modifier = Modifier.padding(12.dp), style = MaterialTheme.typography.labelSmall)
            Text("✓ " + state.current, modifier = Modifier.padding(horizontal = 12.dp))
            state.others.forEach { account ->
                DropdownMenuItem(text = { Text(account.label) }, onClick = { open = false; state.pick(account.id) })
            }
            Text("Shares recent messages with that account.", modifier = Modifier.padding(12.dp), style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
internal fun SubscriptionNotice(state: SubscriptionState?) {
    state ?: return
    state.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
    if (!state.paused && !state.approaching) return
    Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceVariant) {
        Column(Modifier.padding(horizontal = 12.dp)) {
            Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(if (state.paused) "Usage limit reached" else "Nearing usage limit", style = MaterialTheme.typography.labelMedium)
                    state.reset?.let { Text("Resets at " + it, style = MaterialTheme.typography.bodySmall) }
                }
                if (state.paused && state.others.size == 1) {
                    val other = state.others.first()
                    Button(enabled = !state.saving, onClick = { state.pick(other.id) }) {
                        Text("Continue on " + other.label, maxLines = 1)
                    }
                } else SubscriptionChip(state, notice = true)
            }
            if (state.paused) Text("Shares recent messages with that account.", style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(bottom = 8.dp))
        }
    }
}
