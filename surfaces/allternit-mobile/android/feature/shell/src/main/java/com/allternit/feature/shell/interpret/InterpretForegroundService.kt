package com.allternit.feature.shell.interpret

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat

/**
 * Keeps one translation session alive with the screen off (foreground service types
 * microphone | mediaPlayback). Started only from the person's own tap in InterpretScreen
 * (Android 14 while-in-use microphone rule), never restarted by the system
 * (START_NOT_STICKY). Stops on the notification's Stop, a headset Stop key, when the
 * session ends, and when the task is swiped away. A headset button toggles Talk/Pause.
 * The service holds no audio itself; it only keeps the process alive and shows the controls.
 */
class InterpretForegroundService : Service() {
    companion object {
        fun available(context: Context): Boolean =
            context.packageManager.resolveService(Intent(context, InterpretForegroundService::class.java), 0) != null

        private const val TAG = "InterpretFgs"
        private const val CHANNEL = "interpret_listening"
        private const val ID = 7421
        private const val ACTION_START = "com.allternit.feature.shell.interpret.START"
        private const val ACTION_TOGGLE = "com.allternit.feature.shell.interpret.TOGGLE"
        private const val ACTION_STOP = "com.allternit.feature.shell.interpret.STOP"

        @Volatile private var current: InterpretForegroundService? = null
        private val main = Handler(Looper.getMainLooper())

        /** Set by InterpretScreen while it is composed; both run on the main thread. */
        @Volatile internal var onToggleTalk: (() -> Unit)? = null
        @Volatile internal var onStopSession: (() -> Unit)? = null
        @Volatile private var talking = false
        @Volatile private var headsetLost = false

        val running: Boolean get() = current != null

        /** Observed by the Quick Settings tile. */
        val isRunning: kotlinx.coroutines.flow.StateFlow<Boolean> get() = runningFlow
        private val runningFlow get() = com.allternit.feature.system.InterpretTileState.running

        /** Call only from a visible user action (the Talk tap after microphone permission). */
        fun start(context: Context) {
            if (current != null) return
            try {
                context.applicationContext.startForegroundService(
                    Intent(context.applicationContext, InterpretForegroundService::class.java).setAction(ACTION_START))
            } catch (e: Exception) {
                Log.w(TAG, "could not start: ${e.javaClass.simpleName}: ${e.message}")
            }
        }

        fun stop(context: Context) {
            val service = current ?: return
            service.shutdown()
        }

        /** Talk/Pause label follows the real recording state. */
        internal fun setTalking(value: Boolean) {
            talking = value
            if (value) headsetLost = false
            main.post { current?.refresh() }
        }

        /** The active headset was unplugged or disconnected: capture is paused, the session stays. */
        internal fun headsetRemoved() {
            headsetLost = true; talking = false
            main.post { current?.refresh() }
        }
    }

    private var session: MediaSession? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_START -> begin()
            ACTION_TOGGLE -> if (current != null) main.post { onToggleTalk?.invoke() }
            ACTION_STOP -> shutdown()
            // A null or unknown intent means the system tried to restart us: do not hold the mic.
            else -> if (current == null) stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun begin() {
        if (current != null) { refresh(); return }
        val channels = getSystemService(NotificationManager::class.java)
        channels.createNotificationChannel(
            NotificationChannel(CHANNEL, "translation session", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) })
        val n = build()
        try {
            if (Build.VERSION.SDK_INT >= 30) {
                startForeground(ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            } else startForeground(ID, n)
        } catch (e: Exception) {
            Log.w(TAG, "startForeground refused: ${e.javaClass.simpleName}: ${e.message}")
            stopSelf(); return
        }
        current = this; runningFlow.value = true
        session = MediaSession(this, "InterpretSession").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() { main.post { onToggleTalk?.invoke() } }
                override fun onPause() { main.post { onToggleTalk?.invoke() } }
                override fun onStop() { shutdown() }
            })
            setPlaybackState(PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP)
                .setState(PlaybackState.STATE_PLAYING, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f).build())
            isActive = true
        }
    }

    private fun refresh() {
        if (current == null) return
        getSystemService(NotificationManager::class.java).notify(ID, build())
    }

    private fun build(): Notification {
        // Deep link allternit://interpret (handled by InterpretInbox.accept), not the launcher intent.
        val open = Intent(Intent.ACTION_VIEW, android.net.Uri.parse("allternit://interpret"))
            .setPackage(packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val openPending = PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val toggle = PendingIntent.getService(this, 1, Intent(this, InterpretForegroundService::class.java).setAction(ACTION_TOGGLE), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 2, Intent(this, InterpretForegroundService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE)
        val title = if (headsetLost) "Speech is paused" else if (talking) "Speech is listening" else "Speech is paused"
        val text = when {
            headsetLost -> "Headset disconnected — tap to resume"
            talking -> "Tap to open. Pause or stop below."
            else -> "Tap Talk to resume."
        }
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_btn_speak_now)
            .setContentTitle(title).setContentText(text)
            .setOngoing(true).setOnlyAlertOnce(true).setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentIntent(openPending)
            .addAction(0, if (talking) "Pause" else "Talk", toggle)
            .addAction(0, "Stop", stop)
            .build()
    }

    /** Stop button, headset Stop key, session end: also ends the session in the screen. */
    private fun shutdown() {
        val wasRunning = current === this
        end()
        if (wasRunning) main.post { onStopSession?.invoke() }
    }

    private fun end() {
        current = null; runningFlow.value = false; talking = false; headsetLost = false
        session?.run { isActive = false; release() }; session = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onTaskRemoved(rootIntent: Intent?) { shutdown(); super.onTaskRemoved(rootIntent) }

    override fun onDestroy() {
        if (current === this) { current = null; runningFlow.value = false; session?.run { isActive = false; release() }; session = null }
        super.onDestroy()
    }
}
