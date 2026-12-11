package com.allternit.feature.delivery

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Build
import android.os.IBinder
import android.os.Looper
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Foreground service (type location) that shares the crew's position with customers whose stop is `en_route`
 * (contract 16, step S14). One notification, in plain words, for as long as it runs. Samples at most every
 * [SAMPLE_MS] and posts a batch (`POST /api/v2/delivery/pings`, 1 to 20 points) every [FLUSH_MS]. Stops itself when
 * the server refuses a ping (409 not_en_route, 403), at sign-out, or when it loses the location permission.
 * iOS counterpart: `DeliveryLocationService.swift` (S16), same cadence and same stop rules.
 */
class DeliveryLocationService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var flushJob: Job? = null
    private var manager: LocationManager? = null
    private var workspaceId: String? = null
    private var routeId: String? = null
    private var stopId: String? = null
    private val buffer = ArrayList<Ping>()
    private var failures = 0

    private val listener = LocationListener { loc -> record(loc) }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP_SHARING) {
            DeliveryTracking.stop(this)
            return START_NOT_STICKY
        }
        val workspace = intent?.getStringExtra(EXTRA_WORKSPACE)
        val route = intent?.getStringExtra(EXTRA_ROUTE)
        val stop = intent?.getStringExtra(EXTRA_STOP)
        if (workspace == null || route == null || stop == null || !DeliveryTracking.hasLocationPermission(this)) {
            stopSelf()
            return START_NOT_STICKY
        }
        startInForeground()
        if (stop != stopId) buffer.clear() // a new stop: points from the last one are not sent to this one
        workspaceId = workspace
        routeId = route
        stopId = stop
        beginUpdates()
        if (flushJob?.isActive != true) flushJob = scope.launch { flushLoop() }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        manager?.removeUpdates(listener)
        scope.cancel()
        buffer.clear()
        super.onDestroy()
    }

    @SuppressLint("MissingPermission") // checked in onStartCommand and before each registration
    private fun beginUpdates() {
        val lm = manager ?: (getSystemService(Context.LOCATION_SERVICE) as LocationManager).also { manager = it }
        lm.removeUpdates(listener)
        if (!DeliveryTracking.hasLocationPermission(this)) return stopSelf()
        for (provider in listOf(LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER)) {
            if (runCatching { lm.isProviderEnabled(provider) }.getOrDefault(false)) {
                runCatching { lm.requestLocationUpdates(provider, SAMPLE_MS, 0f, listener, Looper.getMainLooper()) }
            }
        }
    }

    private fun record(loc: Location) {
        if (!loc.hasAccuracy() || loc.accuracy > MAX_ACCURACY_M) return // the server drops these anyway
        val last = buffer.lastOrNull()
        if (last != null && loc.time - last.atMillis < SAMPLE_MS - 500) return
        buffer += Ping(loc.latitude, loc.longitude, loc.accuracy.toDouble(), loc.time)
        if (buffer.size > MAX_BATCH) buffer.removeAt(0)
    }

    private suspend fun flushLoop() {
        while (true) {
            delay(FLUSH_MS)
            if (AllternitAuth.state.value !is AuthState.SignedIn || !DeliveryTracking.hasLocationPermission(this)) {
                DeliveryTracking.stop(this)
                return
            }
            val route = routeId ?: continue
            val stop = stopId ?: continue
            // The server ignores a point older than 60 s; do not send what it will drop.
            val cutoff = System.currentTimeMillis() - MAX_AGE_MS
            buffer.removeAll { it.atMillis < cutoff }
            if (buffer.isEmpty()) continue
            val batch = buffer.toList()
            when (DeliveryApi.pings(workspaceId ?: return, route, stop, batch)) {
                PingOutcome.Accepted -> { buffer.removeAll(batch.toSet()); failures = 0 }
                PingOutcome.Stop -> { DeliveryTracking.stop(this); return }
                PingOutcome.Retry -> if (++failures >= MAX_FAILURES) { DeliveryTracking.stop(this); return }
            }
        }
    }

    private fun startInForeground() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "Delivery location sharing", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Shown while customers on the way can see where the truck is."
                setShowBadge(false)
            },
        )
        val open = packageManager.getLaunchIntentForPackage(packageName)?.let {
            PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
        val stop = PendingIntent.getService(
            this, 1, Intent(this, DeliveryLocationService::class.java).setAction(ACTION_STOP_SHARING),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        @Suppress("DEPRECATION")
        val n: Notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(com.allternit.core.design.R.drawable.ph_bell)
            .setContentTitle("Sharing location with customers on the way")
            .setContentText("Only customers whose delivery is on the way see it. It stops when you finish the stop.")
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setContentIntent(open)
            .addAction(Notification.Action.Builder(0, "Stop sharing", stop).build())
            .build()
        if (Build.VERSION.SDK_INT >= 29) startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION)
        else startForeground(NOTIFICATION_ID, n)
    }

    companion object {
        const val ACTION_START = "com.allternit.feature.delivery.START"
        internal const val ACTION_STOP_SHARING = "com.allternit.feature.delivery.STOP_SHARING"
        const val EXTRA_WORKSPACE = "workspace_id"
        const val EXTRA_ROUTE = "route_id"
        const val EXTRA_STOP = "stop_id"
        private const val CHANNEL = "delivery_location"
        private const val NOTIFICATION_ID = 7114
        /** Contract 16: at most one ping per 5 s. */
        private const val SAMPLE_MS = 5_000L
        /** About every 20 s (the lane brief says 15 to 30), so a batch is 1 to 4 points. */
        private const val FLUSH_MS = 20_000L
        private const val MAX_BATCH = 20
        private const val MAX_AGE_MS = 55_000L
        private const val MAX_ACCURACY_M = 200f
        private const val MAX_FAILURES = 6
    }
}
