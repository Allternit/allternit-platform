package com.allternit.core.design

import android.os.SystemClock
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.delay

/** Recoverable local edits commit only after ten seconds. Dismissal, backgrounding or target changes cancel them. */
@Composable
fun LocalDeleteAction(title: String, actionKey: String, modifier: Modifier = Modifier, enabled: Boolean = true, onCommit: () -> Unit) {
    key(actionKey, com.allternit.core.api.DeferredDeleteContext.current) { LocalDeleteContent(title, actionKey, modifier, enabled, localOnly = true, onCommit = onCommit) }
}

@Composable
private fun LocalDeleteContent(title: String, actionKey: String, modifier: Modifier, enabled: Boolean, localOnly: Boolean, onCommit: () -> Unit) {
    val owner = remember { com.allternit.core.api.DeferredDeleteContext.current }
    val gate = remember { LocalDeleteGate() }
    val commit = rememberUpdatedState(onCommit)
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var error by remember { mutableStateOf<String?>(null) }
    var ticket by remember { mutableStateOf<Long?>(null) }
    var deadline by remember { mutableLongStateOf(0L) }
    var now by remember { mutableLongStateOf(0L) }
    DisposableEffect(gate, lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) { gate.cancel(); ticket = null }
        }
        lifecycle.addObserver(observer)
        onDispose { gate.cancel(); lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(ticket, enabled) {
        val current = ticket ?: return@LaunchedEffect
        if (!enabled) { gate.cancel(); ticket = null; return@LaunchedEffect }
        while (true) {
            now = SystemClock.elapsedRealtime()
            val remaining = deadline - now
            if (remaining <= 0) break
            delay(minOf(remaining, 250L))
        }
        if (!com.allternit.core.api.DeferredDeleteContext.isCurrent(owner) || !lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) { gate.cancel(); ticket = null; return@LaunchedEffect }
        if (gate.complete(current, SystemClock.elapsedRealtime())) {
            ticket = null
            try { com.allternit.core.api.DeferredDeleteContext.commit(owner) { commit.value() } }
            catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (_: Exception) { error = "Couldn't apply this change. Check the item and retry." }
        }
    }
    Column(modifier) {
        error?.let { Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
        if (ticket == null) HoldButton("Hold to ${title.lowercase()}", "${actionKey}Hold", enabled = enabled, danger = true, deferDelete = false) {
            error = null; now = SystemClock.elapsedRealtime(); deadline = now + 10_000; ticket = gate.schedule(now)
        } else {
            Text("Deletion scheduled · ${((deadline - now).coerceAtLeast(0) + 999) / 1000}s", modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            Text(if (localOnly) "Cancel before the change is applied. It won't appear in Recently deleted. Leaving this control cancels it." else "Cancel before deletion. Thirty-day recovery is available only if the server returns a trash receipt. Leaving this control cancels it.")
            TextButton(onClick = { gate.cancel(); ticket = null }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Undo · cancel removal") }
        }
    }
}

/** Every recoverable record uses this one window, including older endpoints without receipts. */
@Composable
fun RecordDeleteAction(title: String, actionKey: String, modifier: Modifier = Modifier, enabled: Boolean = true, onCommit: () -> Unit) {
    key(actionKey, com.allternit.core.api.DeferredDeleteContext.current) { LocalDeleteContent(title.removePrefix("Hold to "), actionKey, modifier, enabled, localOnly = false, onCommit = onCommit) }
}
