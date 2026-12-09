package com.allternit.core.design

/** A ten-second pre-commit cancellation window, never a server deletion/restore receipt. */
class LocalDeleteGate {
    private var generation = 0L
    private var deadline = 0L
    private var pending = false
    @Synchronized fun schedule(now: Long): Long { generation++; deadline = now + 10_000; pending = true; return generation }
    @Synchronized fun cancel() { generation++; pending = false }
    @Synchronized fun complete(ticket: Long, now: Long): Boolean {
        if (!pending || ticket != generation || now < deadline) return false
        pending = false
        return true
    }
}
