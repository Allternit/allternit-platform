package com.allternit.phonelink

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
import com.allternit.phonelink.core.DeviceTexts
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * Passes the computer's `device.messages.*` calls to the Allternit app on this phone (OwnTextService). This helper has
 * the link to the computer but may not text; the app may, once the person turned Messages on there. The app checks
 * every call itself and answers only an app signed with the same key. The computer puts its account into each call
 * (`account_id`) and this passes it on as it came: the app refuses a call for another account than its own.
 */
object TextsBridge : DeviceTexts {
    private const val SERVICE = "com.allternit.feature.delivery.OwnTextService"
    private const val MSG_CALL = 1
    private const val MSG_ANSWER = 2
    /** The app waits up to 10 s for its sign-in and 30 s for Android, the computer 65 s for us. */
    private const val WAIT_S = 50L

    private lateinit var app: Context
    @Volatile private var on = false

    fun init(context: Context) { app = context.applicationContext }

    override fun on(): Boolean = on

    /** Ask the app whether Messages is on, and tell the computer when that changed. */
    fun refresh() {
        OkHttpLink.runtime.background {
            val next = call("device.messages.describe", JSONObject()).optJSONObject("result")?.optBoolean("available") == true
            if (next != on) { on = next; AppLink.shareStateChanged() }
        }
    }

    /** Blocks; never on the main thread, where Android reports the connection. */
    override fun call(method: String, params: JSONObject): JSONObject {
        val done = CountDownLatch(1)
        val answer = AtomicReference<String?>(null)
        val handed = AtomicBoolean(false)
        val inbox = Messenger(Handler(Looper.getMainLooper()) { m ->
            if (m.what == MSG_ANSWER) { answer.set(m.data.getString("answer")); done.countDown() }
            true
        })
        val conn = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                // After a crash Android connects again by itself: the call is not repeated.
                if (!handed.compareAndSet(false, true)) return
                try {
                    Messenger(binder).send(Message.obtain(null, MSG_CALL).apply {
                        data = Bundle().apply { putString("method", method); putString("params", params.toString()) }
                        replyTo = inbox
                    })
                } catch (_: Exception) { done.countDown() }
            }
            override fun onServiceDisconnected(name: ComponentName) { done.countDown() }
        }
        // com.allternit.app.helper(.ondevice) sits next to com.allternit.app(.ondevice).
        val intent = Intent().setComponent(ComponentName(app.packageName.replace(".helper", ""), SERVICE))
        val bound = try { app.bindService(intent, conn, Context.BIND_AUTO_CREATE) } catch (_: SecurityException) { false }
        try {
            if (bound) done.await(WAIT_S, TimeUnit.SECONDS)
        } finally {
            try { app.unbindService(conn) } catch (_: IllegalArgumentException) {}
        }
        answer.get()?.let { text -> try { return JSONObject(text) } catch (_: Exception) {} }
        // An error says nothing went out. Claiming the hand-over here also stops a connection that comes too late.
        if (handed.compareAndSet(false, true)) return error("device_access_off", "Open Allternit on this phone and turn on Messages.")
        if (method != "device.messages.send.execute") return error("stale_data", "The Allternit app on this phone didn't answer.")
        return JSONObject().put("result", JSONObject().put("outcome", "unknown").put("evidence", JSONObject().put("found_outgoing", false)))
    }

    private fun error(code: String, message: String) =
        JSONObject().put("error", JSONObject().put("code", code).put("message", message))
}
