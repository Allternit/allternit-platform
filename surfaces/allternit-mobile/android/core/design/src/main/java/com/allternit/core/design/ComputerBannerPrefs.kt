package com.allternit.core.design

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
