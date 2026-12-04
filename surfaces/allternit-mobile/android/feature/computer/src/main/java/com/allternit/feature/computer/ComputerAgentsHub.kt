package com.allternit.feature.computer

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ComputerSubagentInfo
import com.allternit.feature.chat.ComputerSubagentSource

/**
 * The chat's computer subagent line reads live status here (Agents wall A3; iOS `ComputerAgentsStore.shared` with retain/release).
 * One shared [ComputerAgentsStore], connected while at least one line is on screen. feature:chat cannot see this module, so the
 * shell hands this object to `ComputerSubagents.source`.
 */
object ComputerAgentsHub : ComputerSubagentSource {
    // The single store, keyed on who and where it talks to: backend instance, signed-in user, organization, selected computer.
    // A different key (account switch, sign-out then sign-in, another computer) closes the old store, so one account's agents,
    // events and stop calls never reach another's.
    private var store: ComputerAgentsStore? = null
    private var storeKey: Any? = null
    private var storeBackend: ChatBackend? = null
    private var refs = 0
    private var hooked = false
    // Compose state bumped on retain/reset, so lines and the pane that read before a swap recompose onto the new store.
    private var tick by mutableIntStateOf(0)

    private fun keyFor(backend: ChatBackend): Any {
        val acct = (AllternitAuth.state.value as? AuthState.SignedIn)?.account
        return listOf(System.identityHashCode(backend), acct?.userId.orEmpty(), acct?.organizationId.orEmpty(), backend.relay.selectedRuntimeId.orEmpty())
    }

    /** Drops the store and everything it held. Called on sign-out and whenever the key changes. */
    fun reset() {
        store?.clear()
        store = null
        storeKey = null
        storeBackend = null
        tick++
    }

    /** The shared store, for the Computers pane to read and act on. Pair [retain]/[release] with its visibility. */
    fun store(backend: ChatBackend): ComputerAgentsStore {
        tick // observe: a reset elsewhere recomposes the pane onto the new store
        val key = keyFor(backend)
        if (store != null && storeKey != key) reset()
        val had = store != null
        val s = store ?: ComputerAgentsStore(backend).also { store = it; storeKey = key; storeBackend = backend }
        // Holders still on screen when the account changed carry on with the new store, if someone is signed in.
        if (!had && refs > 0 && (AllternitAuth.state.value is AuthState.SignedIn)) s.start()
        return s
    }

    override fun retain(backend: ChatBackend) {
        if (!hooked) {
            hooked = true
            AllternitAuth.addSignOutHook { reset() }
        }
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
        val s = run {
            // A store built for another account or computer is never read.
            val b = storeBackend ?: return null
            if (storeKey != keyFor(b)) return null
            store?.state
        } ?: return null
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
