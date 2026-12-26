package com.allternit.feature.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.*
import java.net.URLEncoder

/** No permissive enum coercion or defaults on required V1 fields. */
data class GuidanceStateV1(
    val requested: String, val effective: String, val status: String, val revision: Long,
    val reason: String, val context: String, val pending: String?, val nextAction: String?, val actualHarness: String?,
) {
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
    /** Full is the runtime's default, so it needs no confirmation before the first prompt. */
    fun choose(context: android.content.Context, value: String) = if (value == "full") useDefault(context) else select(context, value)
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
    /** The last choice did not go through. Stays until the next choice or retry. */
    var failed by mutableStateOf(false); private set
    private var target: GuidanceTarget? = null
    val currentTarget: GuidanceTarget? get() = target
    private var generation = 0L
    private val mutex = Mutex()
    private val initialized = mutableSetOf<GuidanceTarget>()

    fun reset() { generation++; target = null; state = null; error = null; busy = false; failed = false }
    fun unavailable(message: String) { reset(); error = message }

    /** "Try again": the failed choice is dropped, so the next read says what is really set. */
    fun clearFailure() { failed = false; error = null }

    suspend fun refresh(value: GuidanceTarget) {
        if (busy) return
        if (target != value) { reset(); target = value }
        request(null)
    }
    /** Waits for the status read in flight (the mutex) instead of dropping the choice. */
    suspend fun select(mode: String) = request(mode)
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
                    state = result
                    if (mode != null || !failed) { error = null; failed = false }
                }
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { if (token == generation && (mode != null || !failed)) { error = e.message; failed = mode != null } }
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

/**
 * What the composer says about Guidance (web twin: allternit-ai `guidanceView`).
 * The tag never names a mode as running before the computer confirms it.
 */
data class GuidanceDisplay(
    val mode: String? = null,
    val value: String,
    /** Null on Full, so the composer stays clean. */
    val tag: String? = null,
    /** The tag's short form, for the narrow Code prompt. */
    val shortTag: String? = tag,
    val note: String? = null,
    val disabled: Boolean = false,
    val action: Action? = null,
) {
    enum class Action(val label: String) { NewChat("Start new chat"), Retry("Try again") }

    companion object {
        fun label(mode: String) = mode.replaceFirstChar { it.uppercase() }
        fun summary(mode: String) = when (mode) {
            "full" -> "Detailed instructions and every tool"
            "lean" -> "Short instructions, for top models"
            else -> "Chooses for you. Uses Full for now"
        }
        fun draft(mode: String) = GuidanceDisplay(mode, label(mode), if (mode == "full") null else label(mode))

        fun live(state: GuidanceStateV1?, error: String?, failed: Boolean): GuidanceDisplay {
            if (state == null) return if (error == null) GuidanceDisplay(value = "…", disabled = true)
                else GuidanceDisplay(value = "Unavailable", tag = if (failed) "Guidance not changed" else null, shortTag = if (failed) "Not changed" else null,
                    note = if (failed) error else "Can't check right now", disabled = true, action = Action.Retry)
            if (state.status == "unsupported") return GuidanceDisplay(value = "Off", note = "${state.actualHarness ?: "This agent"} uses its own instructions", disabled = true)
            val wanted = state.pending ?: state.requested
            var display = draft(wanted)
            if (state.status == "pending" || state.pending != null || (wanted != "auto" && state.effective != wanted)) {
                val newChat = state.nextAction != "wait"
                display = display.copy(
                    tag = if (newChat) "${label(wanted)} in a new chat" else "${label(wanted)} after this reply",
                    shortTag = "${label(wanted)} next",
                    note = if (newChat) "${label(wanted)} starts in a new chat" else "Changes after this reply",
                    action = if (newChat) Action.NewChat else null,
                )
            } else if (state.effective == "lean" && state.context == "retained") display = display.copy(note = "Earlier instructions stay in this chat")
            return when {
                failed -> display.copy(tag = "Guidance not changed", shortTag = "Not changed", note = error)
                error != null && display.action == null -> display.copy(note = "Can't check right now", action = Action.Retry)
                else -> display
            }
        }
    }
}

/** The chat whose Guidance the composer below shows; a null [viewModel] edits the next chat's draft. */
class GuidanceHost(val viewModel: ChatViewModel?)

/** Null where a composer has no Guidance (the Bots home). */
val LocalGuidance = compositionLocalOf<GuidanceHost?> { null }

class GuidanceActions(val display: GuidanceDisplay, val choose: (String) -> Unit, val runAction: () -> Unit)

@Composable
fun rememberGuidance(host: GuidanceHost): GuidanceActions {
    val context = LocalContext.current
    val viewModel = host.viewModel
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) { GuidanceDraft.load(context) }
    val id = viewModel?.currentSessionId
    if (viewModel == null || id == null) {
        return GuidanceActions(GuidanceDisplay.draft(GuidanceDraft.mode), { GuidanceDraft.choose(context, it) }, {})
    }
    val store = viewModel.guidance
    val live = GuidanceDisplay.live(store.state, store.error, store.failed)
    // A new chat can't start during a reply, so the button isn't offered then.
    val canStart = !viewModel.isStreaming && !viewModel.isCreatingSession
    val display = if (live.action == GuidanceDisplay.Action.NewChat && !canStart) live.copy(action = null) else live
    return GuidanceActions(
        display,
        choose = { mode -> viewModel.chooseGuidance(mode) },
        runAction = {
            when (display.action) {
                GuidanceDisplay.Action.NewChat -> display.mode?.let {
                    GuidanceDraft.choose(context, it)
                    viewModel.startNewGuidanceSession()
                }
                GuidanceDisplay.Action.Retry -> {
                    store.clearFailure()
                    scope.launch { viewModel.refreshGuidance() }
                }
                null -> Unit
            }
        },
    )
}

/** Full · Lean · Auto, the one-line note, and its action. [onDone] gets true after "Start new chat". */
@Composable
fun GuidanceOptions(guidance: GuidanceActions, onDone: (startedNewChat: Boolean) -> Unit) {
    val display = guidance.display
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Column(Modifier.alpha(if (display.disabled) 0.5f else 1f)) {
            PickGroup {
                GuidanceDraft.modes.forEachIndexed { index, mode ->
                    if (index > 0) PickDivider()
                    PickRow(GuidanceDisplay.label(mode), sub = GuidanceDisplay.summary(mode), checked = mode == display.mode, testTag = "guidance-$mode") {
                        if (!display.disabled) { guidance.choose(mode); onDone(false) }
                    }
                }
            }
        }
        display.note?.let { PickFoot(it) }
        display.action?.let { action ->
            TextButton(onClick = { guidance.runAction(); if (action == GuidanceDisplay.Action.NewChat) onDone(true) }, modifier = Modifier.fillMaxWidth()) {
                Text(action.label, color = AllternitTheme.colors.textPrimary, fontSize = 14.sp)
            }
        }
    }
}

/**
 * The composer's small tag. Hidden on Full; [always] keeps the icon where the
 * composer's + has no Guidance row (Code).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun GuidanceTag(host: GuidanceHost, always: Boolean = false, short: Boolean = false) {
    val guidance = rememberGuidance(host)
    val c = AllternitTheme.colors
    var open by remember { mutableStateOf(false) }
    val tag = if (short) guidance.display.shortTag else guidance.display.tag
    if (tag != null || always) Row(
        Modifier.heightIn(min = 44.dp).widthIn(min = 40.dp, max = 180.dp).testTag("composerGuidance")
            .clickable(role = Role.Button, onClickLabel = "Guidance") { open = true }
            .semantics(mergeDescendants = true) { contentDescription = "Guidance: ${guidance.display.tag ?: guidance.display.value}" }
            .padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally),
    ) {
        Icon(painterResource(com.allternit.core.design.R.drawable.ph_gauge), null, tint = c.textSecondary, modifier = Modifier.size(17.dp))
        if (tag != null) Text(tag, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    if (open) ModalBottomSheet(onDismissRequest = { open = false }, containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text("Guidance", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.align(Alignment.CenterHorizontally).semantics { heading() })
            GuidanceOptions(guidance) { open = false }
        }
    }
}
