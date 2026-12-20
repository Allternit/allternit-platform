package com.allternit.feature.computer

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * The app's end of the helper bridge ("Live on this phone"). Binds the signed helper service; the helper requires a
 * signature-level permission, so only our own build can. [bind] returns false when the helper is not installed or the
 * bind is refused, and the remote then shows the "needs the Allternit helper" line. Strings match LivePhoneBridgeService.
 */
class LivePhoneBridge(private val context: Context) : LivePhoneControl {
    private val _level = MutableStateFlow(LivePhoneLevel.Off)
    override val level: StateFlow<LivePhoneLevel> = _level
    private var service: Messenger? = null
    private val inbox = Messenger(Handler(Looper.getMainLooper()) { m ->
        if (m.what == 10) _level.value = when (m.arg1) { 2 -> LivePhoneLevel.Tap; 1 -> LivePhoneLevel.Watch; else -> LivePhoneLevel.Off }
        true
    })
    private val conn = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            service = Messenger(binder)
            send(1)
        }
        override fun onServiceDisconnected(name: ComponentName) { service = null; _level.value = LivePhoneLevel.Off }
    }

    fun bind(): Boolean = try {
        val i = Intent("com.allternit.phonelink.LIVE_PHONE")
        // The helper has its own app id, so it installs next to this app; only our signing key may bind it.
        // The package is generated per build type (live_helper_package): release .helper, debug .helper.ondevice.
        val id = context.resources.getIdentifier("live_helper_package", "string", context.packageName)
        if (id == 0) false else context.bindService(i.setPackage(context.getString(id)), conn, Context.BIND_AUTO_CREATE)
    } catch (_: SecurityException) { false }

    fun unbind() { runCatching { context.unbindService(conn) }; service = null }

    private fun send(what: Int, runId: String? = null) {
        val m = Message.obtain(null, what)
        m.replyTo = inbox
        if (runId != null) m.data = Bundle().apply { putString("runId", runId) }
        try { service?.send(m) } catch (_: Exception) { }
    }

    override fun isThisPhone(computerId: String?): Boolean = computerId?.startsWith("app:") == true
    override fun begin(runId: String) = send(2, runId)
    override fun end() = send(3)
    override fun stop() = send(4)
}
