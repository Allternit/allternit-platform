package com.allternit.core.auth

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal

/**
 * Fingerprint, face or the screen lock before an agent approval is sent (iOS `ACIDeviceAuth`, LAPolicy
 * deviceOwnerAuthentication). A phone with no screen lock cannot prove anything, so it answers false and the
 * approval is not sent. [onResult] runs on the main thread.
 *
 * Android 11+: BiometricPrompt with BIOMETRIC_STRONG or DEVICE_CREDENTIAL. Android 10: device credential allowed.
 * Android 8-9 (API 26-28): the screen-lock confirmation intent, answered through [DeviceAuth.onActivityResult].
 */
object DeviceAuth {
    const val REQUEST_CONFIRM = 7391

    private var pending: ((Boolean) -> Unit)? = null

    /**
     * True while a prompt is up. The system prompt can stop the activity (the screen-lock screen on Android 8-9, the PIN
     * screen on newer phones); [AppLock] reads this so that stop does not count as leaving the app.
     */
    @Volatile
    var inProgress: Boolean = false
        private set

    /** True when the phone has a screen lock (PIN, pattern or password). Without one nothing can be proved. */
    fun isDeviceSecure(context: Context): Boolean =
        context.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

    fun confirm(activity: Activity, title: String, subtitle: String?, onResult: (Boolean) -> Unit) {
        inProgress = true
        val done: (Boolean) -> Unit = { ok -> inProgress = false; onResult(ok) }
        // Android 9 (API 28) goes to the screen-lock intent too: its BiometricPrompt cannot fall back to the PIN, so a
        // phone with only a PIN answered false every time.
        if (Build.VERSION.SDK_INT >= 29) {
            val b = BiometricPrompt.Builder(activity).setTitle(title)
            subtitle?.let { b.setSubtitle(it) }
            if (Build.VERSION.SDK_INT >= 30) {
                b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
            } else {
                @Suppress("DEPRECATION") b.setDeviceCredentialAllowed(true)
            }
            b.build().authenticate(CancellationSignal(), activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) = done(true)
                override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) = done(false)
            })
        } else {
            val km = activity.getSystemService(KeyguardManager::class.java)
            @Suppress("DEPRECATION")
            val i: Intent? = if (km?.isDeviceSecure == true) km.createConfirmDeviceCredentialIntent(title, subtitle) else null
            if (i == null) { done(false); return }
            pending = done
            @Suppress("DEPRECATION")
            activity.startActivityForResult(i, REQUEST_CONFIRM)
        }
    }

    /** Call from the host Activity's onActivityResult (Android 8-9 only). Returns true when it was ours. */
    fun onActivityResult(requestCode: Int, resultCode: Int): Boolean {
        if (requestCode != REQUEST_CONFIRM) return false
        val cb = pending
        pending = null
        cb?.invoke(resultCode == Activity.RESULT_OK)
        return true
    }
}
