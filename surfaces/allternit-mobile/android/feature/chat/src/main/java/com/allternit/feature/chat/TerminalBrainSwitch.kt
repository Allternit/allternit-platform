package com.allternit.feature.chat

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.stream.AgentChatFrames
import com.allternit.core.stream.ChatStreamEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

/**
 * A Code session that runs Gizzi in a terminal: picking a brain in the runtime sheet switches the
 * terminal's model (platform #3470). `GET/POST /v1/session/:id/terminal/model` and the
 * `model_switch` frame. Only an explicit pick switches. Claude Code and Codex panes report
 * `canSwitch = false`, so their brain rows stay read-only.
 */
class TerminalBrainSwitch(
    private val backend: ChatBackend,
    private val scope: CoroutineScope,
    val sessionId: String,
) {
    /** The brain rows are editable only when the terminal can switch. */
    var canSwitch by mutableStateOf(false); private set
    /** The terminal's model as `providerID/modelID`, from the last state or confirmed frame. */
    var currentKey by mutableStateOf<String?>(null); private set
    /** True from a pick until the matching `confirmed` frame (or the re-GET) settles it. */
    var switching by mutableStateOf(false); private set
    /** The last `unsupported` / `failed` reason; the old model stays. */
    var error by mutableStateOf<String?>(null); private set

    private var pendingId: String? = null
    private var wanted: String? = null
    private var timeout: Job? = null
    private var lastRefresh = 0L

    /** Called when the sheet opens, and after 20 s without a frame. */
    fun refresh() {
        // Debounce: the screen appearing, a resume and the sheet opening can land together.
        val now = System.currentTimeMillis()
        if (now - lastRefresh < 1_500) return
        lastRefresh = now
        scope.launch { readState(backend.runtimeJson("GET", path())) }
    }

    fun pick(providerId: String, modelId: String) {
        val key = "$providerId/$modelId"
        error = null; switching = true; pendingId = null; wanted = key
        armTimeout()
        scope.launch {
            val body = buildJsonObject { put("providerID", providerId); put("modelID", modelId) }.toString()
            when (val r = backend.runtimeJson("POST", path(), body)) {
                is RuntimeCall.Ok -> readState(r)
                is RuntimeCall.Http -> fail(r.message ?: r.code ?: "The terminal didn't switch.")
                is RuntimeCall.Failed -> fail(r.message)
                RuntimeCall.NoComputer -> fail("No computer is connected.")
            }
        }
    }

    /** One `model_switch` frame from the agent-chat stream. */
    fun onEvent(e: ChatStreamEvent.ModelSwitch) {
        if (e.sessionId != null && e.sessionId != sessionId) return
        // Someone ran /model in the terminal: follow it.
        if (e.origin == "terminal") {
            if (e.status == "confirmed") e.to?.let { currentKey = it }
            if (pendingId == null) return
        }
        val mine = pendingId?.let { it == e.switchId } ?: (switching && e.origin != "terminal")
        if (!mine) return
        when (e.status) {
            "confirmed" -> { e.to?.let { currentKey = it }; settle() }
            "unsupported", "failed" -> fail(e.error ?: "The terminal can't switch to that model.")
            else -> e.switchId?.let { pendingId = it }
        }
    }

    private fun path() = "/v1/session/${LibraryNetEscape.segment(sessionId)}/terminal/model"

    private fun readState(r: RuntimeCall) {
        when (r) {
            is RuntimeCall.Ok -> {
                val o = r.body as? JsonObject ?: return
                canSwitch = (o["canSwitch"] as? JsonPrimitive)?.contentOrNull == "true"
                AgentChatFrames.modelKey(o["current"])?.let { currentKey = it }
                val pending = o["pending"]
                val id = (pending as? JsonObject)?.let { (it["switchID"] as? JsonPrimitive)?.contentOrNull }
                if (pending == null || pending is kotlinx.serialization.json.JsonNull) {
                    // Nothing pending: what the state says is the answer.
                    if (switching && wanted != null && currentKey != wanted) fail("The terminal kept its model.")
                    else settle()
                } else { id?.let { pendingId = it }; switching = true; armTimeout() }
            }
            is RuntimeCall.Failed -> if (switching) fail(r.message)
            else -> if (switching) settle()
        }
    }

    private fun settle() { switching = false; pendingId = null; wanted = null; timeout?.cancel() }
    private fun fail(msg: String) { error = msg; settle() }

    private fun armTimeout() {
        timeout?.cancel()
        timeout = scope.launch { delay(20_000); if (switching) refresh() }
    }
}

private object LibraryNetEscape {
    fun segment(s: String): String = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20")
}
