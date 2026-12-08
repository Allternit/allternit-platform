package com.allternit.feature.chat

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.*
import java.net.URLEncoder

/** No permissive enum coercion or defaults on required V1 fields. */
data class GuidanceStateV1(
    val requested: String, val effective: String, val status: String, val revision: Long,
    val reason: String, val context: String, val pending: String?, val nextAction: String?, val actualHarness: String?,
) {
    val detail: String get() = listOfNotNull("Requested: $requested", "Effective: $effective", "Status: $status",
        pending?.let { "Pending: $it" }, "Context: $context", "Reason: $reason",
        nextAction?.let { "Next action: $it" }, actualHarness?.let { "Harness: $it" }).joinToString(" · ")
    companion object {
        fun decode(value: JsonElement): GuidanceStateV1 {
            val o = value as? JsonObject ?: error("Unsupported Guidance response")
            fun required(k: String) = (o[k] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: error("Missing Guidance $k")
            fun optional(k: String): String? = when (val v = o[k]) {
                null, JsonNull -> null
                is JsonPrimitive -> v.takeIf { it.isString }?.content ?: error("Invalid Guidance $k")
                else -> error("Invalid Guidance $k")
            }
            require((o["version"] as? JsonPrimitive)?.let { !it.isString && it.intOrNull == 1 } == true) { "Unsupported Guidance version" }
            val requested = required("requested"); require(requested in GuidanceDraft.modes)
            val effective = required("effective"); require(effective in listOf("full", "lean"))
            val status = required("status"); require(status in listOf("active", "pending", "unsupported"))
            val context = required("context"); require(context in listOf("fresh", "retained", "external"))
            val revision = (o["revision"] as? JsonPrimitive)?.takeUnless { it.isString }?.longOrNull ?: error("Missing Guidance revision")
            require(revision >= 0)
            val reason = required("reason"); require(reason.isNotBlank())
            val pending = optional("pending"); require(pending == null || pending in GuidanceDraft.modes)
            return GuidanceStateV1(requested, effective, status, revision, reason, context, pending, optional("nextAction"), optional("actualHarness"))
        }
    }
}

/** Explicit draft only. Server-returned state remains separate. */
object GuidanceDraft {
    val modes = listOf("full", "lean", "auto")
    var mode by mutableStateOf("full")
    var isExplicit = false; private set
    private var loaded = false
    fun load(context: android.content.Context) {
        if (loaded) return
        isExplicit = context.getSharedPreferences("guidance", 0).contains("next-session")
        mode = context.getSharedPreferences("guidance", 0).getString("next-session", "full")?.takeIf { it in modes } ?: "full"
        loaded = true
    }
    fun useDefault(context: android.content.Context) {
        mode = "full"; isExplicit = false
        context.getSharedPreferences("guidance", 0).edit().remove("next-session").apply()
    }
    fun select(context: android.content.Context, value: String) {
        require(value in modes); mode = value; isExplicit = true
        context.getSharedPreferences("guidance", 0).edit().putString("next-session", value).apply()
    }
}

private fun escapeGuidance(value: String) = URLEncoder.encode(value, "UTF-8").replace("+", "%20")

data class GuidanceTarget(val runtimeId: String, val sessionId: String, val directory: String) {
    suspend fun state(backend: ChatBackend, mode: String? = null, revision: Long? = null): GuidanceStateV1 {
        val path = "/v1/session/${escapeGuidance(sessionId)}/guidance?directory=${escapeGuidance(directory)}"
        val body = mode?.let { buildJsonObject { put("mode", it); revision?.let { r -> put("expectedRevision", r) } }.toString() }
        return when (val r = backend.runtimeJson(if (mode == null) "GET" else "PATCH", path, body, runtimeId)) {
            is RuntimeCall.Ok -> GuidanceStateV1.decode(r.body)
            is RuntimeCall.Http -> error(if (r.status == 409) "Guidance changed elsewhere. Refresh and retry." else r.message ?: "Guidance unavailable (HTTP ${r.status})")
            is RuntimeCall.Failed -> error(r.message)
            RuntimeCall.NoComputer -> error("Connect a computer to use Guidance")
        }
    }
}

/** Resolve canonical native identity through the same selected runtime as the turn. */
suspend fun ChatBackend.guidanceTarget(sessionId: String, binding: StartBinding? = null, runtimeId: String? = null): GuidanceTarget {
    if (binding != null) {
        check(!binding.isTerminal && binding.sessionId != null) { "External terminal session: Guidance unsupported (${binding.runtime})" }
        return GuidanceTarget(binding.runtimeId, binding.sessionId!!, binding.folder)
    }
    val runtime = runtimeId ?: when (val r = relay.resolve()) {
        is RelayPick.Computer -> r.runtimeId
        else -> error("Connect a computer to use Guidance")
    }
    val record = (runtimeJson("GET", "/api/v1/agent-sessions/${escapeGuidance(sessionId)}", targetRuntimeId = runtime) as? RuntimeCall.Ok)?.body as? JsonObject
        ?: error("Guidance unavailable: cannot resolve native session")
    val metadata = record["metadata"] as? JsonObject
    StartBinding.read(metadata)?.let { return guidanceTarget(sessionId, it) }
    val directory = metadata?.str("directory")?.takeIf { it.isNotBlank() } ?: error("Native session directory is missing")
    val native = metadata?.str("gizziSessionId") ?: record.str("id") ?: error("Native session ID is missing")
    return GuidanceTarget(runtime, native, directory)
}

class GuidanceStore(private val backend: ChatBackend) {
    var state by mutableStateOf<GuidanceStateV1?>(null); private set
    var error by mutableStateOf<String?>(null); private set
    var busy by mutableStateOf(false); private set
    private var target: GuidanceTarget? = null
    val currentTarget: GuidanceTarget? get() = target
    private var generation = 0L
    private val mutex = Mutex()
    private val initialized = mutableSetOf<GuidanceTarget>()

    fun reset() { generation++; target = null; state = null; error = null; busy = false }
    fun unavailable(message: String) { reset(); error = message }

    suspend fun refresh(value: GuidanceTarget) {
        if (busy) return
        if (target != value) { reset(); target = value }
        request(null)
    }
    suspend fun select(mode: String) { if (!busy) request(mode) }
    private suspend fun request(mode: String?) {
        val token = generation
        val expected = target
        mutex.withLock {
            if (token != generation || target != expected) return@withLock
            val value = target ?: return@withLock
            busy = true
            try {
                val result = value.state(backend, mode, if (mode == null) null else state?.revision)
                currentCoroutineContext().ensureActive()
                if (token == generation) {
                    check(result.revision >= (state?.revision ?: 0)) { "Stale Guidance response" }
                    state = result; error = null
                }
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { if (token == generation) error = "Guidance unavailable. ${e.message}" }
            finally { if (token == generation) busy = false }
        }
    }

    /** This suspension completes before a new session can receive its first message. */
    suspend fun initialize(value: GuidanceTarget, mode: String) = mutex.withLock {
        if (value in initialized) return@withLock
        if (target != value) { reset(); target = value }
        val token = generation
        busy = true
        try {
            val before = value.state(backend)
            val result = if (before.status == "active" && before.requested == mode && before.pending == null) before
                else value.state(backend, mode, before.revision)
            currentCoroutineContext().ensureActive()
            check(token == generation) { "Session changed while applying Guidance. Retry." }
            state = result
            check(result.status == "active" && result.requested == mode && result.pending == null && result.context != "external" && (mode == "auto" || result.effective == mode)) { "Guidance is not active yet. Resolve the pending change or start a new session." }
            state = result; error = null; initialized += value
        } catch (e: CancellationException) { throw e }
        catch (e: Exception) { if (token == generation) error = "Guidance unavailable. ${e.message}"; throw e }
        finally { if (token == generation) busy = false }
    }
}

@Composable
fun GuidanceInitialPicker() {
    val context = LocalContext.current
    LaunchedEffect(Unit) { GuidanceDraft.load(context) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp)) {
        Text("Next session Guidance", color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
        Row {
            GuidanceDraft.modes.forEach { mode ->
                TextButton(onClick = { GuidanceDraft.select(context, mode) }, modifier = Modifier.semantics { contentDescription = "Next session Guidance $mode" }) {
                    Text((if (GuidanceDraft.mode == mode) "✓ " else "") + mode.replaceFirstChar { it.uppercase() })
                }
            }
        }
        TextButton(onClick = { GuidanceDraft.useDefault(context) }) { Text("Use runtime default (Full)") }
    }
}

@Composable
fun GuidanceControl(viewModel: ChatViewModel) {
    var open by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val store = viewModel.guidance
    val id = viewModel.currentSessionId
    val context = LocalContext.current
    LaunchedEffect(Unit) { GuidanceDraft.load(context) }
    LaunchedEffect(id, viewModel.binding) {
        while (true) { viewModel.refreshGuidance(); delay(3000) }
    }
    TextButton(onClick = { open = true }, modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Session Guidance" }) {
        Text("Guidance · " + if (id == null) "Next session: ${GuidanceDraft.mode}" else if (store.error != null) "Unavailable" else store.state?.let { "${it.requested} · ${it.status}" } ?: "Unavailable")
    }
    if (open) AlertDialog(
        onDismissRequest = { open = false },
        title = { Text("Guidance") },
        text = {
            Column {
                if (id == null) GuidanceInitialPicker() else GuidanceDraft.modes.forEach { mode ->
                    TextButton(onClick = { scope.launch { if (viewModel.currentSessionId == id) viewModel.selectGuidance(mode) } }, enabled = !store.busy && store.state != null && store.state?.status != "unsupported") {
                        Text(mode.replaceFirstChar { it.uppercase() })
                    }
                }
                if (store.busy) CircularProgressIndicator()
                store.state?.let { Text(it.detail, fontSize = 13.sp) }
                store.state?.takeIf { it.pending != null || it.nextAction == "new_session" }?.let { state ->
                    TextButton(onClick = {
                        val mode = state.pending ?: state.requested
                        GuidanceDraft.select(context, mode)
                        viewModel.startNewGuidanceSession()
                        open = false
                    }, enabled = !store.busy && !viewModel.isStreaming && !viewModel.isCreatingSession) {
                        Text("New session with ${state.pending ?: state.requested} Guidance")
                    }
                    Text("Opens a fresh session in this folder. This conversation stays in history.", fontSize = 13.sp)
                }
                store.error?.let { Text(it, color = AllternitTheme.colors.textSecondary) }
                Text("Auto uses Full until evaluation evidence permits Lean. Guidance does not change permissions. Retained context keeps earlier instructions. Pending changes may require a new session.", fontSize = 13.sp)
                TextButton(onClick = { scope.launch { viewModel.refreshGuidance() } }, enabled = !store.busy) { Text("Refresh / Retry") }
            }
        },
        confirmButton = { TextButton(onClick = { open = false }) { Text("Done") } },
    )
}
