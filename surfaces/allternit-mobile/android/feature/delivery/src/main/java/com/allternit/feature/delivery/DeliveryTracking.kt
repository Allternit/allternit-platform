package com.allternit.feature.delivery

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.content.ContextCompat
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * Starts and stops the crew's location sharing (contract 16). Sharing runs only while one stop is `en_route`:
 * [DeliveryLocationService] starts only after explicit native consent for an assigned en-route stop, and stops on `done`, `arrived`, `skipped`, `pending`,
 * a finished route, a 409/403 from the server, or sign-out. The server is the gate (a ping outside `en_route` is
 * refused), so a bug here cannot leak location.
 */
object DeliveryTracking {
    /** The first-party delivery app (contract 9). Only this app is handed geolocation (McpAppHost). */
    const val APP_RESOURCE_URI = "ui://allternit/delivery"

    internal sealed interface Decision {
        data class Start(val routeId: String, val stopId: String) : Decision
        data class Stop(val stopId: String?) : Decision
        data object None : Decision
    }

    /**
     * Reads a first-party delivery tool result and says what the location service should do. `delivery_stop_action`
     * answers `{stop, order, ...}` (contract 7.5); `delivery_optimize` with `op: "finish"` ends the route.
     */
    internal fun decide(tool: String, args: JsonObject?, result: JsonElement): Decision {
        val root = result as? JsonObject ?: return Decision.None
        val body = (root["structuredContent"] as? JsonObject) ?: root
        if (tool == "delivery_optimize") {
            val op = (args?.get("op") as? JsonPrimitive)?.content
            return if (op == "finish") Decision.Stop(null) else Decision.None
        }
        if (tool != "delivery_stop_action") return Decision.None
        val stop = body["stop"] as? JsonObject ?: return Decision.None
        val id = stop.str("id") ?: return Decision.None
        return if (stop.str("status") == "en_route") {
            val route = stop.str("route_id") ?: return Decision.None
            Decision.Start(route, id)
        } else Decision.Stop(id)
    }

    /** Called by McpAppHost after a first-party delivery tool call succeeds. */
    fun onToolResult(context: Context, tool: String, args: JsonObject?, result: JsonElement, workspaceId: String?) {
        when (val d = decide(tool, args, result)) {
            is Decision.Start -> Unit // Only the explicit native consent control may start tracking.
            is Decision.Stop -> if (d.stopId == null || d.stopId == currentStop(context)) stop(context)
            Decision.None -> Unit
        }
    }

    fun available(context: Context): Boolean =
        context.packageManager.resolveService(Intent(context, DeliveryLocationService::class.java), 0) != null

    fun hasLocationPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED

    /** Needs the while-in-use location permission; without it nothing starts (the app asks first, in McpAppHost). */
    fun start(context: Context, workspaceId: String, routeId: String, stopId: String) {
        if (!available(context) || !hasLocationPermission(context)) return
        val app = context.applicationContext
        prefs(app).edit().putString(KEY_STOP, stopId).apply()
        ContextCompat.startForegroundService(
            app,
            Intent(app, DeliveryLocationService::class.java)
                .setAction(DeliveryLocationService.ACTION_START)
                .putExtra(DeliveryLocationService.EXTRA_WORKSPACE, workspaceId)
                .putExtra(DeliveryLocationService.EXTRA_ROUTE, routeId)
                .putExtra(DeliveryLocationService.EXTRA_STOP, stopId),
        )
    }

    fun stop(context: Context) {
        val app = context.applicationContext
        prefs(app).edit().remove(KEY_STOP).apply()
        app.stopService(Intent(app, DeliveryLocationService::class.java))
    }

    internal fun currentStop(context: Context): String? = prefs(context).getString(KEY_STOP, null)

    private fun prefs(context: Context) = context.getSharedPreferences("allternit_delivery", Context.MODE_PRIVATE)
    private const val KEY_STOP = "sharing-stop"
}
