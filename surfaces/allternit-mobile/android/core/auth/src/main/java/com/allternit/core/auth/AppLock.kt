package com.allternit.core.auth

import android.app.Activity
import android.content.Context
import android.os.SystemClock
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * App lock (Shell IA D2-13g; iOS twin D2-13f, AppLockStore). On by default: the app locks at launch and when it comes
 * back after more than [GRACE_MS] in the background, and only [DeviceAuth.confirm] (fingerprint, face or the phone's
 * screen lock) opens it. No passcode of our own is stored (D2 decision 4: unlock proof per surface, never a silent
 * pass). A phone with no screen lock cannot prove anything, so the lock cannot be on there: Settings says why.
 *
 * The state is per process, so rotating the phone or a theme change never locks again. MainActivity reports
 * [onForeground] / [onBackground]; the lock screen calls [unlockOnce] and [unlock].
 */
object AppLock {
    /** A quick switch to another app and back (copying a code, a call) does not ask again. */
    const val GRACE_MS = 30_000L

    /** The same file and key the earlier opt-in Privacy toggle used, so a phone where the owner turned it off keeps it off. */
    private const val FILE = "allternit_settings"
    private const val KEY = "allternit.appLock"

    private val _locked = MutableStateFlow(false)
    /** True while the lock screen covers the app. */
    val locked: StateFlow<Boolean> = _locked.asStateFlow()

    private val _active = MutableStateFlow(false)
    /** The lock is on and the phone has a screen lock: the recents thumbnail is hidden and the app locks after the grace. */
    val active: StateFlow<Boolean> = _active.asStateFlow()

    private val _message = MutableStateFlow<String?>(null)
    /** One line under the Unlock button after a cancelled or failed try. */
    val message: StateFlow<String?> = _message.asStateFlow()

    private var started = false
    private var backgroundedAt: Long? = null
    private var asking = false
    private var askedThisLock = false

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** The owner's choice (on unless they turned it off). It only works with a screen lock: see [isOn]. */
    fun preference(context: Context): Boolean = prefs(context).getBoolean(KEY, true)

    fun isOn(context: Context): Boolean = preference(context) && DeviceAuth.isDeviceSecure(context)

    /** Process start (MainActivity.onCreate): locked when the lock is on. Later calls (activity recreated) do nothing. */
    fun start(context: Context) {
        if (started) return
        started = true
        val on = isOn(context)
        _active.value = on
        if (on) lock()
    }

    /** MainActivity.onStop. A stop caused by our own unlock prompt is not leaving the app. */
    fun onBackground() {
        if (asking || DeviceAuth.inProgress) return
        backgroundedAt = SystemClock.elapsedRealtime()
    }

    /** MainActivity.onStart: lock again when the app was away for [GRACE_MS] or longer. */
    fun onForeground(context: Context) {
        val on = isOn(context)
        _active.value = on
        if (!on) { clear(); return }
        val since = backgroundedAt ?: return
        backgroundedAt = null
        if (SystemClock.elapsedRealtime() - since >= GRACE_MS) lock()
        // Back from the background while still locked: ask again, like iOS does on .active.
        if (_locked.value) askedThisLock = false
    }

    /** The lock screen's first appearance (and each return while locked) asks once; after a cancel the owner taps Unlock. */
    fun unlockOnce(activity: Activity) {
        if (askedThisLock) return
        askedThisLock = true
        unlock(activity)
    }

    /** The Unlock button. Only a passed [DeviceAuth.confirm] opens the app. */
    fun unlock(activity: Activity) {
        if (!_locked.value || asking) return
        if (!isOn(activity)) {
            // The screen lock was removed in the phone's settings (that itself needs the old screen lock): nothing is
            // left to unlock with, so the lock is off and the owner is never trapped (iOS AppLockStore .unavailable).
            _active.value = false
            clear()
            return
        }
        asking = true
        _message.value = null
        DeviceAuth.confirm(activity, "Unlock Allternit", null) { ok ->
            asking = false
            if (ok) clear() else _message.value = "Still locked. Tap Unlock to try again."
        }
    }

    /**
     * The Settings switch. Turning the lock on or off both need a passed [DeviceAuth.confirm] (iOS setEnabled), so
     * someone holding an unlocked phone cannot switch it off. [onDone] gets the value now in force.
     */
    fun setEnabled(activity: Activity, on: Boolean, onDone: (Boolean) -> Unit) {
        val current = preference(activity)
        if (on == current) { onDone(current); return }
        if (!DeviceAuth.isDeviceSecure(activity)) { onDone(current); return }
        asking = true
        DeviceAuth.confirm(activity, if (on) "Turn on the Allternit lock" else "Turn off the Allternit lock", null) { ok ->
            asking = false
            if (ok) {
                prefs(activity).edit().putBoolean(KEY, on).apply()
                _active.value = on
                clear()
            }
            onDone(if (ok) on else current)
        }
    }

    /**
     * Signed out (AuthState.SignedOut, never Starting): there is no app content to cover, and signing in is its own
     * proof, so the launch lock is dropped instead of asking again right after sign-in. It locks again after the grace.
     */
    fun signedOut() {
        clear()
    }

    private fun lock() {
        _locked.value = true
        askedThisLock = false
    }

    private fun clear() {
        _locked.value = false
        _message.value = null
        backgroundedAt = null
    }
}
