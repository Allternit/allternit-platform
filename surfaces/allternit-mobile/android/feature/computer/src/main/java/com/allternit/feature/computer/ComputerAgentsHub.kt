package com.allternit.feature.computer

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ComputerSubagentInfo
import com.allternit.feature.chat.ComputerSubagentSource

/**
 * The chat's computer subagent line reads live status here (Agents wall A3; iOS `ComputerAgentsStore.shared` with retain/release).
 * One shared [ComputerAgentsStore], connected while at least one line is on screen. feature:chat cannot see this module, so the
 * shell hands this object to `ComputerSubagents.source`.
 */
object ComputerAgentsHub : ComputerSubagentSource {
    // The single store. Created lazily by [store] (the pane) or [retain] (a chat line); never in a second place.
    private var store: ComputerAgentsStore? = null
    private var refs = 0
    // Compose state bumped on every retain, so a line that read [info] before the store existed recomposes once it does.
    private var tick by mutableIntStateOf(0)

    /** The shared store, for the Computers pane to read and act on. Pair [retain]/[release] with its visibility. */
    fun store(backend: ChatBackend): ComputerAgentsStore = store ?: ComputerAgentsStore(backend).also { store = it }

    override fun retain(backend: ChatBackend) {
        refs++
        store(backend).start()
        tick++
    }

    override fun release() {
        refs = (refs - 1).coerceAtLeast(0)
        // Stop the stream; the last state stays so a line that returns shows it at once.
        if (refs == 0) store?.stop()
    }

    override fun info(runId: String): ComputerSubagentInfo? {
        tick // observe
        val s = store?.state ?: return null
        val a = s.agent(runId)
        val t = s.subtasks[runId]
        if (a == null && t == null) return null
        return ComputerSubagentInfo(
            agentName = a?.agentName, app = a?.app, status = a?.status, step = a?.step, stepCount = a?.stepCount ?: 0,
            stopReason = a?.stopReason, subtaskPhase = t?.phase, goal = t?.goal, message = t?.message,
        )
    }

    override fun open(runId: String) = AciNav.focusAgent(runId)
}
