package com.allternit.feature.computer

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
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
    // Compose state, so reading [info] inside a composable recomposes it when an event lands.
    private var store by mutableStateOf<ComputerAgentsStore?>(null)
    private var refs = 0

    override fun retain(backend: ChatBackend) {
        refs++
        val s = store ?: ComputerAgentsStore(backend).also { store = it }
        s.start()
    }

    override fun release() {
        refs = (refs - 1).coerceAtLeast(0)
        // Stop the stream; the last state stays so a line that returns shows it at once.
        if (refs == 0) store?.stop()
    }

    override fun info(runId: String): ComputerSubagentInfo? {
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
