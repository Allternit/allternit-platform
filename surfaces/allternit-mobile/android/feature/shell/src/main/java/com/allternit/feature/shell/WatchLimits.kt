package com.allternit.feature.shell

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

/**
 * The daily wake limit on a watch row (MCP Events C4/C5; web WatchingStrip + connector-watches-api, ai #1640).
 * Same steps and caps as web: watch +20, user +60 (both max 1000), spend +$1 (max $100).
 */
internal const val WAKE_LIMIT_STEP = 20
internal const val USER_LIMIT_STEP = 60
internal const val WAKE_LIMIT_MAX = 1000
internal const val SPEND_LIMIT_STEP_USD = 1.0
internal const val SPEND_LIMIT_MAX_USD = 100.0

/** Defaults the server uses when `GET mcp/wake-limits` has not answered (web: 20, 60, $1). */
internal const val DEFAULT_WATCH_LIMIT = 20
internal const val DEFAULT_USER_LIMIT = 60
internal const val DEFAULT_SPEND_LIMIT_USD = 1.0

internal fun nextWakeLimit(current: Int) = minOf(WAKE_LIMIT_MAX, current + WAKE_LIMIT_STEP)
internal fun nextUserLimit(current: Int) = minOf(WAKE_LIMIT_MAX, current + USER_LIMIT_STEP)
internal fun nextSpendLimit(current: Double) = minOf(SPEND_LIMIT_MAX_USD, Math.round((current + SPEND_LIMIT_STEP_USD) * 100) / 100.0)

/** The user's limits from `GET mcp/wake-limits`; a missing field keeps the default. */
internal data class WakeLimits(
    val perWatchPerDay: Int = DEFAULT_WATCH_LIMIT,
    val perUserPerDay: Int = DEFAULT_USER_LIMIT,
    val spendPerDayUsd: Double = DEFAULT_SPEND_LIMIT_USD,
)

internal fun parseWakeLimits(o: JsonObject?): WakeLimits {
    if (o == null) return WakeLimits()
    fun i(k: String) = (o[k] as? JsonPrimitive)?.intOrNull
    return WakeLimits(
        perWatchPerDay = i("perWatchPerDay") ?: DEFAULT_WATCH_LIMIT,
        perUserPerDay = i("perUserPerDay") ?: DEFAULT_USER_LIMIT,
        spendPerDayUsd = (o["spendPerDayUsd"] as? JsonPrimitive)?.doubleOrNull ?: DEFAULT_SPEND_LIMIT_USD,
    )
}

/** One Raise limit request: [method] [path] (relative to /api/v1) with [body]. */
internal data class RaiseRequest(val method: String, val path: String, val body: JsonObject)

/** Which limit Raise limit lifts, and the request for it. [budgetReached] is "watch", "user" or "spend" (null reads as "watch", as on web). */
internal fun raiseRequest(budgetReached: String?, watchId: String, watchLimit: Int?, limits: WakeLimits?): RaiseRequest = when (budgetReached) {
    "spend" -> RaiseRequest("PUT", "mcp/wake-limits", buildJsonObject { put("spendPerDayUsd", nextSpendLimit(limits?.spendPerDayUsd ?: DEFAULT_SPEND_LIMIT_USD)) })
    "user" -> RaiseRequest("PUT", "mcp/wake-limits", buildJsonObject { put("perUserPerDay", nextUserLimit(limits?.perUserPerDay ?: DEFAULT_USER_LIMIT)) })
    else -> RaiseRequest(
        "PUT", "mcp/watches/${java.net.URLEncoder.encode(watchId, "UTF-8").replace("+", "%20")}/wake-limit",
        buildJsonObject { put("perDay", nextWakeLimit(watchLimit ?: limits?.perWatchPerDay ?: DEFAULT_WATCH_LIMIT)) },
    )
}

/** True when the limit is already at its cap, so Raise limit is disabled (web `atMax`). */
internal fun raiseAtMax(budgetReached: String?, watchLimit: Int?, limits: WakeLimits?): Boolean = when (budgetReached) {
    "spend" -> (limits?.spendPerDayUsd ?: DEFAULT_SPEND_LIMIT_USD) >= SPEND_LIMIT_MAX_USD
    "user" -> (limits?.perUserPerDay ?: DEFAULT_USER_LIMIT) >= WAKE_LIMIT_MAX
    else -> (watchLimit ?: limits?.perWatchPerDay ?: DEFAULT_WATCH_LIMIT) >= WAKE_LIMIT_MAX
}

/** Plain words for the limit that stopped wakes today (same wording as web limitNote). */
internal fun limitNote(budgetReached: String?, wakeLimit: Int?, wakesToday: Int?): String = when {
    budgetReached == "user" -> "Your daily wake limit across all watches is reached. Events wait until tomorrow."
    budgetReached == "spend" -> "Today’s event spend limit is reached. Events wait until tomorrow."
    wakeLimit != null && wakeLimit > 0 -> "Daily limit reached: ${wakesToday ?: wakeLimit} of $wakeLimit wakes today. Events wait until tomorrow."
    else -> "Daily limit reached. Events wait until tomorrow."
}

/** " · N events in one wake" when the last wake carried more than one event (empty otherwise). */
internal fun batchSuffix(lastWakeCount: Int?): String = if ((lastWakeCount ?: 0) > 1) " · $lastWakeCount events in one wake" else ""

