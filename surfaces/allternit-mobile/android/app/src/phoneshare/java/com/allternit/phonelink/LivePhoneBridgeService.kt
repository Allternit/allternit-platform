package com.allternit.phonelink

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import com.allternit.phonelink.core.LiveControl

/**
 * The bridge the Allternit app binds to for "Live on this phone". Only apps signed with the same key can bind
 * (the service requires the signature-level permission [PERMISSION]). It exposes beginLive, endLive, stopLive and
 * the control level; the level is pushed to the bound app whenever it changes. Stop works from both apps.
 */
class LivePhoneBridgeService : Service() {
    companion object {
        const val PERMISSION = "com.allternit.permission.LIVE_PHONE"
        const val ACTION = "com.allternit.phonelink.LIVE_PHONE"
        const val MSG_SUBSCRIBE = 1
        const val MSG_BEGIN = 2
        const val MSG_END = 3
        const val MSG_STOP = 4
        /** Messages was turned on or off in the app (OwnTexts). */
        const val MSG_TEXTS = 5
        /** Reply to the subscriber: arg1 = level (0 off, 1 watch, 2 tap). */
        const val MSG_LEVEL = 10
        const val KEY_RUN = "runId"
    }

    private val subscribers = java.util.concurrent.CopyOnWriteArraySet<Messenger>()
    private val main = Handler(Looper.getMainLooper())
    private val changed: () -> Unit = { main.post { push() } }

    private fun level(): Int = when (AppLink.session.liveControl(AppLink.report().canTap)) {
        LiveControl.OFF -> 0
        LiveControl.WATCH -> 1
        LiveControl.TAP -> 2
    }

    private fun push() {
        val l = level()
        subscribers.forEach { m ->
            try { m.send(Message.obtain(null, MSG_LEVEL, l, 0)) } catch (_: Exception) { subscribers.remove(m) }
        }
    }

    private val messenger = Messenger(Handler(Looper.getMainLooper()) { msg ->
        when (msg.what) {
            MSG_SUBSCRIBE -> { msg.replyTo?.let { subscribers.add(it) }; push() }
            MSG_BEGIN -> { (msg.data as Bundle).getString(KEY_RUN)?.let { AppLink.session.beginLive(it) }; push() }
            MSG_END -> { AppLink.session.endLive(System.currentTimeMillis()); push() }
            MSG_TEXTS -> { AppLink.ensureControl(); TextsBridge.refresh() }
            MSG_STOP -> { ProjectionService.stopShare(applicationContext, "live_stop"); AppLink.session.stopLive(); AppLink.shareStateChanged(); push() }
        }
        true
    })

    override fun onCreate() { super.onCreate(); AppLink.init(applicationContext); AppLink.addListener(changed) }
    override fun onDestroy() { AppLink.removeListener(changed); super.onDestroy() }
    override fun onBind(intent: Intent?): IBinder = messenger.binder
}
