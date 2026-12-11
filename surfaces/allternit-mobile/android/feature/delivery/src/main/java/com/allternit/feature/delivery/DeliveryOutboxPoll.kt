package com.allternit.feature.delivery

import com.allternit.core.api.ApiResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * The foreground poll that stands in for push on Android (contract 19: no FCM, `GET /outbox` every 30 s). Owns only the
 * schedule. The executor that claims a job and sends the approved text (`POST /outbox/:id/claim`, SmsManager, `/result`)
 * is step S15's: it sets [onJobs] and calls [start] while the app is in the foreground and this phone is the workspace's
 * sender phone. Jobs carry no body and no number, so nothing here touches customer data.
 */
object DeliveryOutboxPoll {
    const val INTERVAL_MS = 30_000L

    /** Set by the S15 executor. Called with the queued jobs when there are any. */
    @Volatile
    var onJobs: (suspend (List<OutboxJobRef>) -> Unit)? = null

    private var job: Job? = null

    @Synchronized
    fun start(scope: CoroutineScope) {
        if (job?.isActive == true) return
        job = scope.launch {
            while (isActive) {
                val handler = onJobs
                if (handler != null) {
                    when (val r = DeliveryApi.outbox()) {
                        is ApiResult.Ok -> if (r.value.isNotEmpty()) handler(r.value)
                        // 403/404 means this user is not a sender phone: stop polling until the app asks again.
                        is ApiResult.HttpError -> if (r.status == 403 || r.status == 404) return@launch
                        else -> Unit
                    }
                }
                delay(INTERVAL_MS)
            }
        }
    }

    @Synchronized
    fun stop() {
        job?.cancel()
        job = null
    }
}
