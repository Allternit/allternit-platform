package com.allternit.feature.delivery

import android.app.*
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.content.ContextCompat
import kotlinx.coroutines.*
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue

/** User-started remoteMessaging FGS. No boot receiver, restart or standing text approval.
 * Separate from location: dispatch remains available between routes and with the screen locked. */
class DeliveryBusinessSenderService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    override fun onBind(intent: Intent?): IBinder? = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action != ENABLE) { enabled = false; DeliverySender.stop(); stopSelf(); return START_NOT_STICKY }
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Business sender", NotificationManager.IMPORTANCE_LOW).apply {
            description = "Shown while this phone can submit individually approved delivery texts."
            setShowBadge(false)
        })
        val stop = PendingIntent.getService(this, 7152, Intent(this, DeliveryBusinessSenderService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val open = packageManager.getLaunchIntentForPackage(packageName)?.setData(android.net.Uri.parse("allternit://delivery"))?.setAction(Intent.ACTION_VIEW)?.let {
            PendingIntent.getActivity(this, 7151, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        if (!canNotify(this)) { stopSelf(); return START_NOT_STICKY }
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(com.allternit.core.design.R.drawable.ph_bell)
            .setContentTitle("Delivery business sender enabled")
            .setContentText("Only reviewed and approved texts can be submitted. Tap Stop to pause.")
            .setContentIntent(open).setOngoing(true).setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .addAction(Notification.Action.Builder(0, "Stop", stop).build()).build()
        try {
            if (Build.VERSION.SDK_INT >= 34) startForeground(ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING)
            else startForeground(ID, notification)
            enabled = true
            DeliverySender.start(applicationContext, scope) { stopSelf() }
        } catch (_: Exception) { stopSelf() }
        return START_NOT_STICKY
    }
    override fun onDestroy() { enabled = false; DeliverySender.stop(); scope.cancel(); super.onDestroy() }
    companion object {
        fun available(context: Context): Boolean =
            context.packageManager.resolveService(Intent(context, DeliveryBusinessSenderService::class.java), 0) != null

        var enabled by androidx.compose.runtime.mutableStateOf(false)
            private set
        internal fun canNotify(context: Context): Boolean {
            val nm = context.getSystemService(NotificationManager::class.java)
            if (!nm.areNotificationsEnabled()) return false
            if (Build.VERSION.SDK_INT >= 33 && !DeliverySender.permitted(context, android.Manifest.permission.POST_NOTIFICATIONS)) return false
            return nm.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
        }
        private const val ENABLE = "com.allternit.delivery.ENABLE_SENDER"
        private const val STOP = "com.allternit.delivery.STOP_SENDER"
        private const val CHANNEL = "delivery_business_sender"
        private const val ID = 7150
        fun enable(context: Context) {
            check(available(context)) { "Business messaging is unavailable in this build." }
            // Must be called from the owner's visible setup/enable button only.
            val saved = DeliverySenderStore(context).read()
            val user = (com.allternit.core.auth.AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account?.userId
            require(user != null && saved.optString("user") == user && saved.optString("token").isNotEmpty()) { "Enroll this phone first." }
            require(DeliverySender.permitted(context, android.Manifest.permission.SEND_SMS) && DeliverySender.permitted(context, android.Manifest.permission.READ_PHONE_STATE)) { "Grant phone and SMS permissions first." }
            require(canNotify(context)) { "Enable the business sender notification first." }
            require(selectedSimExists(saved.optInt("sim", -1), DeliverySender.sims(context).map { it.first })) { "Select an available business SIM first." }
            ContextCompat.startForegroundService(context, Intent(context, DeliveryBusinessSenderService::class.java).setAction(ENABLE))
        }
        fun disable(context: Context) { enabled = false; DeliverySender.stop(); context.stopService(Intent(context, DeliveryBusinessSenderService::class.java)) }
    }
}
