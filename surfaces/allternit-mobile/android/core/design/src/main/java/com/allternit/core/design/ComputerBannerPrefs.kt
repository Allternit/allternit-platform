package com.allternit.core.design

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext

/** The signed-in account's id, provided by the workspace shell. Null keeps device-wide entries. */
val LocalBannerAccountId = staticCompositionLocalOf<String?> { null }

/**
 * The "No computer connected" card's dismissal, kept per account on this phone so it survives
 * a relaunch and a mode switch. It clears itself when a computer is reachable again, so the card
 * returns the next time the computer goes away.
 */
object ComputerBannerPrefs {
    private const val KEY = "noComputerDismissed"

    private fun prefs(context: Context, accountId: String?) =
        context.applicationContext.getSharedPreferences(
            "allternit.computer_banner" + (accountId?.filter { it.isLetterOrDigit() }?.take(40)?.let { ".$it" } ?: ""),
            Context.MODE_PRIVATE,
        )

    fun dismissed(context: Context, accountId: String?): Boolean = prefs(context, accountId).getBoolean(KEY, false)

    fun set(context: Context, accountId: String?, value: Boolean) {
        prefs(context, accountId).edit().putBoolean(KEY, value).apply()
    }
}

/** Persisted dismissal state: read from prefs, written on change, cleared once [noComputer] turns false. */
@Composable
fun rememberComputerBannerDismissed(noComputer: Boolean): ComputerBannerDismissal {
    val context = LocalContext.current
    val account = LocalBannerAccountId.current
    val state = remember(account) { mutableStateOf(ComputerBannerPrefs.dismissed(context, account)) }
    // Clear only on a seen true -> false change: the flag starts false before the first check lands.
    val wasNoComputer = remember(account) { mutableStateOf(false) }
    LaunchedEffect(noComputer, account) {
        if (noComputer) wasNoComputer.value = true
        else if (wasNoComputer.value) {
            wasNoComputer.value = false
            if (state.value) { state.value = false; ComputerBannerPrefs.set(context, account, false) }
        }
    }
    return remember(state, account) { ComputerBannerDismissal(state, context.applicationContext, account) }
}

class ComputerBannerDismissal internal constructor(
    private val state: MutableState<Boolean>,
    private val context: Context,
    private val account: String?,
) {
    val dismissed: Boolean get() = state.value
    fun dismiss() { state.value = true; ComputerBannerPrefs.set(context, account, true) }
}

/**
 * Item 57 (11-30): tapping anywhere outside the no-computer card dismisses it (the same dismiss and prefs as its ✕).
 * The shell reports every touch-down in window coordinates with [reportTapOff] without consuming it, so the tap
 * still does what it would have done; a card with [dismissOnTapOff] closes when a newer touch lands outside it.
 */
class TapOffSignal {
    /** (count, window position) of the latest touch-down; the count tells a new touch from one already seen. */
    var tap: Pair<Int, androidx.compose.ui.geometry.Offset>? by mutableStateOf(null)
        private set
    private var count = 0
    fun report(windowPosition: androidx.compose.ui.geometry.Offset) {
        count++
        tap = count to windowPosition
    }
}

/** Provided by the workspace shell; null (no tap-off) elsewhere. */
val LocalTapOffSignal = staticCompositionLocalOf<TapOffSignal?> { null }

/** On the shell's root: report each touch-down to [signal] in the Initial pass, never consuming it. */
fun androidx.compose.ui.Modifier.reportTapOff(signal: TapOffSignal): androidx.compose.ui.Modifier {
    var origin = androidx.compose.ui.geometry.Offset.Zero
    return this
        .then(androidx.compose.ui.Modifier.onGloballyPositioned { origin = it.positionInWindow() })
        .pointerInput(signal) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                signal.report(origin + down.position)
            }
        }
}

/** Calls [onDismiss] when a touch that started after this card appeared lands outside it, while [enabled]. */
@Composable
fun androidx.compose.ui.Modifier.dismissOnTapOff(enabled: Boolean, onDismiss: () -> Unit): androidx.compose.ui.Modifier {
    val signal = LocalTapOffSignal.current ?: return this
    val bounds = remember { mutableStateOf<androidx.compose.ui.geometry.Rect?>(null) }
    val latestDismiss = rememberUpdatedState(onDismiss)
    // Read the signal in a flow, not in composition, so a touch never recomposes the composer.
    LaunchedEffect(signal, enabled) {
        if (!enabled) return@LaunchedEffect
        val seen = signal.tap?.first ?: 0
        androidx.compose.runtime.snapshotFlow { signal.tap }.collect { t ->
            val b = bounds.value
            if (t != null && t.first > seen && b != null && !b.contains(t.second)) latestDismiss.value()
        }
    }
    return this.onGloballyPositioned { bounds.value = it.boundsInWindow() }
}
