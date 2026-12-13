package com.allternit.feature.projects

import android.net.ConnectivityManager
import android.net.Network
import android.view.ViewTreeObserver
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay

/** Refresh ownership on foreground/focus/reconnect and every 15s while visible. Stop immediately discards cloud summaries. */
@Composable
internal fun ProjectSpacesFreshness(state: ProjectSpacesState, enabled: Boolean) {
    val context = LocalContext.current
    val view = LocalView.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val refresh = remember(state) { Channel<Unit>(Channel.CONFLATED) }
    LaunchedEffect(state, enabled) {
        if (!enabled) { state.invalidate(); return@LaunchedEffect }
        refresh.trySend(Unit)
        for (ignored in refresh) {
            if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) state.load()
        }
    }
    LaunchedEffect(state, enabled, lifecycle) {
        if (!enabled) return@LaunchedEffect
        while (true) { delay(15_000); if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) refresh.trySend(Unit) }
    }
    DisposableEffect(state, enabled, lifecycle, view) {
        if (!enabled) return@DisposableEffect onDispose { }
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> refresh.trySend(Unit)
                Lifecycle.Event.ON_STOP -> state.invalidate()
                else -> Unit
            }
        }
        val focus = ViewTreeObserver.OnWindowFocusChangeListener { focused -> if (focused) refresh.trySend(Unit) }
        val manager = context.applicationContext.getSystemService(ConnectivityManager::class.java)
        val network = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) { refresh.trySend(Unit) }
            override fun onLost(network: Network) { refresh.trySend(Unit) }
        }
        lifecycle.addObserver(observer)
        view.viewTreeObserver.addOnWindowFocusChangeListener(focus)
        val registered = runCatching { manager?.registerDefaultNetworkCallback(network); manager != null }.getOrDefault(false)
        onDispose {
            lifecycle.removeObserver(observer)
            if (view.viewTreeObserver.isAlive) view.viewTreeObserver.removeOnWindowFocusChangeListener(focus)
            if (registered) runCatching { manager?.unregisterNetworkCallback(network) }
            state.invalidate()
        }
    }
}
