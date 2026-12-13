package com.allternit.core.design

/** A completed, cancelled or superseded gesture cannot commit again, even after a delayed coroutine resumes. */
class HoldGate {
    private var generation = 0L
    private var started = 0L
    private var active = false
    @Synchronized fun begin(now: Long): Long { generation++; started = now; active = true; return generation }
    @Synchronized fun cancel(token: Long) { if (token == generation) active = false }
    @Synchronized fun complete(token: Long, now: Long): Boolean {
        if (!active || token != generation || now - started < 1000) return false
        active = false
        return true
    }
}
