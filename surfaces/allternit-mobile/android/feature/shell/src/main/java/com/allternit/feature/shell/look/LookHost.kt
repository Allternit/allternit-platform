package com.allternit.feature.shell.look

import android.app.UiModeManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LocalAllternitColors
import com.allternit.core.design.LocalLookChrome
import com.allternit.core.design.LookChrome
import com.allternit.core.design.LookLogo
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.ThemeMode
import com.allternit.feature.settings.AppearancePrefs
import com.allternit.feature.shell.backdrop.parseHexInt

/**
 * What the shell draws now. [visible]: something of the wallpaper can be seen; when every veil is
 * solid (or the phone asks for more contrast) nothing is drawn behind them.
 */
internal data class LookFrame(
    val resolved: ResolvedLook, val screen: LookScreen, val tone: LookTone,
    val dark: Boolean, val visible: Boolean, val frost: Frost, val device: LookDevice,
)

/** Null while the Look is off for the screen on show. */
internal val LocalLookFrame = compositionLocalOf<LookFrame?> { null }

/** [resumed]: the app is in front. [still]: animations are off, or the battery saver is on. [solidOnly]: more contrast is asked for. */
internal data class LookDevice(val resumed: Boolean, val still: Boolean, val solidOnly: Boolean)

/** The frame of a screen, or null when the Look is off there. [savedDark] is the person's own theme. */
internal fun lookFrame(resolved: ResolvedLook, screen: LookScreen, savedDark: Boolean, device: LookDevice): LookFrame? {
    if (!resolved.show) return null
    val look = resolved.look
    val themeDark = if (look.text == LookText.Auto) savedDark else look.text == LookText.Light
    val tone = resolved.photo?.tone ?: LookTones.ofLook(look.wallpaper.variant, look.wallpaper.baseColor, themeDark)
    val wallDark = LookTones.usesDarkTheme(look.text, tone)
    val frost = frost(look, tone, wallDark)
    val visible = !device.solidOnly && listOf(LookPart.Rail, LookPart.Main, LookPart.Side).any { (frost.alpha[it] ?: 1f) < 0.995f }
    return LookFrame(resolved, screen, tone, if (visible) wallDark else themeDark, visible, if (visible) frost else Frost.Solid, device)
}

/**
 * Wraps the shell with the Look: the theme the wallpaper calls for, [LocalLookChrome] for every
 * screen below, and [LocalLookFrame] for [LookWallpaper]. While the Look is off, all three are
 * what they were without it.
 */
@Composable
internal fun LookHost(content: @Composable () -> Unit) {
    val context = LocalContext.current
    val runtime = remember { LookRuntime.get(context) }
    LaunchedEffect(runtime) { runtime.start() }
    val device = rememberLookDevice(runtime)

    val saved = AppearancePrefs.mode
    val savedDark = when (saved) {
        ThemeMode.Light -> false
        ThemeMode.Dark -> true
        ThemeMode.System -> isSystemInDarkTheme()
    }
    val screen by remember(runtime) { derivedStateOf { runtime.screens.current } }
    val resolved by remember(runtime) { derivedStateOf { runtime.store.resolve(runtime.screens.current) } }
    val frame = remember(resolved, screen, savedDark, device) { lookFrame(resolved, screen, savedDark, device) }
    val chrome = remember(runtime, frame) {
        if (frame == null) return@remember LookChrome(openCustomize = runtime.openCustomize, publish = runtime.publish)
        val logo = frame.resolved.look.logo
        LookChrome(
            active = true,
            glass = frame.frost.alpha,
            logo = LookLogo(logo.style, logo.color?.let { Color(parseHexInt(it)) }, logo.opacity / 100f),
            greeting = frame.resolved.look.greeting,
            openCustomize = runtime.openCustomize,
            publish = runtime.publish,
        )
    }
    SystemBars(override = frame?.dark, saved = saved)

    AllternitTheme(themeMode = if (frame == null) saved else if (frame.dark) ThemeMode.Dark else ThemeMode.Light) {
        val theme = AllternitTheme.colors
        // The contrast floor is worked out for muted text at this share of the text colour, so that is what glass gets.
        val colors = remember(theme, frame?.visible) {
            val muted = theme.textPrimary.copy(alpha = MUTED_TEXT.toFloat())
            if (frame?.visible == true) theme.copy(textSecondary = muted, textTertiary = muted) else theme
        }
        CompositionLocalProvider(
            LocalAllternitColors provides colors,
            LocalLookChrome provides chrome,
            LocalLookFrame provides frame,
            content = content,
        )
    }
}

/** The page the shell itself is on; whatever a page publishes goes over it. */
@Composable
internal fun LookBaseScreen(screen: LookScreen, title: String, settings: Boolean) {
    val context = LocalContext.current
    val screens = remember { LookRuntime.get(context).screens }
    // Read while Settings is first composed: the page it covers has not taken its own screen back yet.
    val behind = remember(settings) { if (settings) Snapshot.withoutReadObservation { screens.front } else null }
    SideEffect {
        if (screens.base != screen) screens.base = screen
        if (screens.baseTitle != title) screens.baseTitle = title
        if (screens.behind != behind) screens.behind = behind
    }
}

/** Says [screen] is on show while this is composed. */
@Composable
internal fun PublishLookScreen(screen: LookScreen) {
    val publish = LocalLookChrome.current.publish
    DisposableEffect(screen, publish) {
        val undo = publish(screen)
        onDispose { undo() }
    }
}

/** Light status bar icons over a dark wallpaper and the other way round; the app's own choice comes back after. */
@Composable
private fun SystemBars(override: Boolean?, saved: ThemeMode) {
    val activity = LocalContext.current as? ComponentActivity ?: return
    DisposableEffect(activity, override, saved) {
        // The same rule as MainActivity.applySystemBars.
        fun apply(dark: Boolean) {
            val clear = android.graphics.Color.TRANSPARENT
            val style = if (dark) SystemBarStyle.dark(clear) else SystemBarStyle.light(clear, clear)
            activity.enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) activity.window.isNavigationBarContrastEnforced = false
        }
        if (override != null) apply(override)
        onDispose { if (override != null) apply(AppearancePrefs.mode == ThemeMode.Dark) }
    }
}

@Composable
private fun rememberLookDevice(runtime: LookRuntime): LookDevice {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var device by remember { mutableStateOf(readDevice(context, lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED))) }
    DisposableEffect(context, lifecycle, runtime) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                // Animation and contrast settings can only have changed while the app was away.
                Lifecycle.Event.ON_RESUME -> { device = readDevice(context, resumed = true); runtime.sync.recheck(force = false) }
                Lifecycle.Event.ON_PAUSE -> { device = device.copy(resumed = false); runtime.sync.flush() }
                else -> Unit
            }
        }
        val saver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) { device = readDevice(context, device.resumed) }
        }
        val main = Handler(Looper.getMainLooper())
        val network = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) { main.post { runtime.sync.connected() } }
        }
        val connectivity = context.applicationContext.getSystemService(ConnectivityManager::class.java)
        lifecycle.addObserver(observer)
        // Sent by the system only, so it needs no exported flag.
        context.registerReceiver(saver, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED))
        val watching = runCatching { connectivity?.registerDefaultNetworkCallback(network); connectivity != null }.getOrDefault(false)
        onDispose {
            lifecycle.removeObserver(observer)
            context.unregisterReceiver(saver)
            if (watching) runCatching { connectivity?.unregisterNetworkCallback(network) }
        }
    }
    return device
}

private fun readDevice(context: Context, resumed: Boolean): LookDevice {
    val noAnimations = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    val saving = context.getSystemService(PowerManager::class.java)?.isPowerSaveMode == true
    val contrast = Build.VERSION.SDK_INT >= 34 && (context.getSystemService(UiModeManager::class.java)?.contrast ?: 0f) >= 0.5f
    // High contrast text has no public name before Android 16; a phone that hides it reads as off.
    val highText = runCatching { Settings.Secure.getInt(context.contentResolver, "high_text_contrast_enabled", 0) == 1 }.getOrDefault(false)
    return LookDevice(resumed, still = noAnimations || saving, solidOnly = contrast || highText)
}
