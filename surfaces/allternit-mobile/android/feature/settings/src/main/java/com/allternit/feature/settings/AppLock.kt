package com.allternit.feature.settings

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import com.allternit.core.auth.AppLock
import com.allternit.core.auth.DeviceAuth

/*
 * Privacy > "Lock Allternit" (Shell IA D2-13g; iOS twin D2-13f, PrivacySettingsView). The lock itself lives in
 * com.allternit.core.auth.AppLock and the cover in the shell's AppLockScreen. On by default; turning it off (or back on)
 * needs the phone's fingerprint, face or screen lock first. A phone with no screen lock cannot have it on: the row says
 * why and opens the phone's security settings.
 */

/** The Privacy row. */
@Composable
internal fun AppLockRow() {
    val context = LocalContext.current
    // Settings can sit in a sheet whose context wraps the activity.
    val activity = context.findActivity()
    var on by remember { mutableStateOf(AppLock.preference(context)) }
    var secure by remember { mutableStateOf(DeviceAuth.isDeviceSecure(context)) }
    var busy by remember { mutableStateOf(false) }
    // Back from the phone's security settings (or anywhere): read the screen lock again.
    val owner = activity as? ComponentActivity
    DisposableEffect(owner) {
        val observer = object : DefaultLifecycleObserver {
            override fun onResume(owner: LifecycleOwner) {
                secure = DeviceAuth.isDeviceSecure(context)
                on = AppLock.preference(context)
            }
        }
        owner?.lifecycle?.addObserver(observer)
        onDispose { owner?.lifecycle?.removeObserver(observer) }
    }
    SCard {
        SToggleRow(
            "Lock Allternit", "privacy_appLock", on && secure,
            detail = when {
                !secure -> "Needs a screen lock on this phone. Set a PIN, pattern or password first."
                else -> "Ask for your fingerprint, face or screen lock when you open Allternit or come back after ${AppLock.GRACE_MS / 1000} seconds away."
            },
            enabled = secure && !busy && activity != null,
            onChange = { want ->
                activity?.let { a ->
                    busy = true
                    AppLock.setEnabled(a, want) { now -> on = now; busy = false }
                }
            },
        )
        if (!secure) {
            SRow(
                "Open security settings", "privacy_appLockSecurity",
                onClick = { runCatching { context.startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS)) } },
            )
        }
    }
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
