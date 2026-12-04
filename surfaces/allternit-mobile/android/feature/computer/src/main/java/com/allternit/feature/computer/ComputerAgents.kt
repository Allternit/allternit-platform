package com.allternit.feature.computer

import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiJson
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.NoComputerException
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

/*
 * The Agents wall client (agents-wall-2026-12-04 step A1; iOS ComputerAgent / ComputerAgentsClient /
 * ComputerAgentsStore). Every route is allternit-api's `/api/v1/computer-agents` on the picked computer,
 * through the relay, like AciAgentClient. Models parse by hand from JSON (this module's way) and ignore
 * fields and event types they don't know. No UI here.
 */

/** One computer-use run (the `ComputerAgent` schema). */
data class ComputerAgent(
    val runId: String,
    val computerId: String?,
    val computerName: String?,
    /** this_device | cloud | sandbox | browser | phone */
    val target: String,
    val botId: String?,
    val agentName: String?,
    val sessionId: String?,
    val threadId: String?,
    val projectId: String?,
    val parentRunId: String?,
    val app: String?,
    /** working | needs_you | paused | stopped | done | failed (unknown values are kept as sent). */
    val status: String,
    val stopReason: String?,
    val stepCount: Int,
    val step: String?,
    /** A change means a new frame is available at [ComputerAgentsClient.frame]. */
    val frameStepId: String?,
    val startedAt: String,
    val updatedAt: String,
    val endedAt: String?,
    /** The merged cloud list tags each row with its runtime; null on a single computer's list. */
    val runtimeId: String? = null,
) {
    val isActive: Boolean get() = status in ACTIVE
    val needsYou: Boolean get() = status == "needs_you"

    companion object {
        val ACTIVE = setOf("working", "needs_you", "paused")

        fun parse(o: JsonObject?): ComputerAgent? {
            o ?: return null
            return ComputerAgent(
                runId = o.str("run_id") ?: return null,
                computerId = o.str("computer_id"),
                computerName = o.str("computer_name"),
                target = o.str("target") ?: "this_device",
                botId = o.str("bot_id"),
                agentName = o.str("agent_name"),
                sessionId = o.str("session_id"),
                threadId = o.str("thread_id"),
                projectId = o.str("project_id"),
                parentRunId = o.str("parent_run_id"),
                app = o.str("app"),
                status = o.str("status") ?: "working",
                stopReason = o.str("stop_reason"),
                stepCount = o.int("step_count") ?: 0,
                step = o.str("step"),
                frameStepId = o.str("frame_step_id"),
                startedAt = o.str("started_at").orEmpty(),
                updatedAt = o.str("updated_at").orEmpty(),
                endedAt = o.str("ended_at"),
                runtimeId = o.str("runtime_id"),
            )
        }
    }
}

/** One scope of the breaker: `{scope, kind, id, state, reason, since}` (B2 contract). */
data class BreakerScope(val scope: String, val kind: String?, val id: String?, val state: String, val reason: String?, val since: String?)

/** `{state: closed|paused|tripped, scopes[], reason, since, epoch, settings}`. [settings] stays raw JSON. */
data class ComputerBreaker(
    val state: String,
    val scopes: List<BreakerScope>,
    val reason: String?,
    val since: String?,
    val settings: JsonObject?,
    val epoch: Long? = null,
) {
    val isClosed: Boolean get() = state == "closed"
    val isStopped: Boolean get() = state == "paused" || state == "tripped"

    companion object {
        val CLOSED = ComputerBreaker("closed", emptyList(), null, null, null)

        fun parse(o: JsonObject?): ComputerBreaker {
            o ?: return CLOSED
            val scopes = o.list("scopes").map { e ->
                BreakerScope(e.str("scope").orEmpty(), e.str("kind"), e.str("id"), e.str("state") ?: "paused", e.str("reason"), e.str("since"))
            }
            return ComputerBreaker(
                o.str("state") ?: "closed", scopes, o.str("reason"), o.str("since"), o.child("settings"),
                (o["epoch"] as? JsonPrimitive)?.contentOrNull?.toLongOrNull(),
            )
        }
    }
}

data class ComputerAgentCounts(val active: Int = 0, val working: Int = 0, val needsYou: Int = 0, val paused: Int = 0, val endedRecent: Int = 0) {
    companion object {
        fun parse(o: JsonObject?) = ComputerAgentCounts(
            o.int("active") ?: 0, o.int("working") ?: 0, o.int("needs_you") ?: 0, o.int("paused") ?: 0, o.int("ended_recent") ?: 0,
        )

        /** Counts the rows the same way the server does, for local updates between lists. */
        fun of(agents: List<ComputerAgent>) = ComputerAgentCounts(
            active = agents.count { it.isActive },
            working = agents.count { it.status == "working" },
            needsYou = agents.count { it.needsYou },
            paused = agents.count { it.status == "paused" },
            endedRecent = agents.count { !it.isActive },
        )
    }
}

data class ComputerAgentList(
    val agents: List<ComputerAgent>,
    val breaker: ComputerBreaker,
    val counts: ComputerAgentCounts,
    /** Cloud merged list only: runtimes that did not answer. */
    val unreachable: List<String> = emptyList(),
)

/** One history step (Replay): `thumbnail` is a 192 px PNG data URL; [snapshot] says a full frame exists. */
data class ComputerAgentStep(val id: String, val runId: String, val at: String, val label: String, val ok: Boolean, val thumbnail: String?, val snapshot: Boolean)

data class ComputerAgentSteps(val runId: String, val computerId: String?, val steps: List<ComputerAgentStep>)

/** `{run_id, status, agent}` from stop. */
data class StopResult(val status: String, val agent: ComputerAgent?)

/** A pointer position as a fraction of the screen (0..1 each way), from the last `agent.step`. */
data class ComputerAgentCursor(val x: Float, val y: Float)

/** `{stopped, run_ids, epoch}` from stop-all. */
data class StopAllResult(val stopped: Int, val runIds: List<String>, val epoch: Long?)

/** What the filters of `GET /computer-agents` take. `status`: active | recent | all. */
data class ComputerAgentsFilter(val status: String = "recent", val sessionId: String? = null, val botId: String? = null, val computerId: String? = null)

/** One frame of the owner-wide stream. Unknown types are dropped before they reach a collector. */
sealed interface ComputerAgentEvent {
    data class Upserted(val agent: ComputerAgent) : ComputerAgentEvent
    data class Step(
        val runId: String, val stepCount: Int?, val step: String?, val ok: Boolean,
        val x: Int?, val y: Int?, val screenW: Int?, val screenH: Int?, val frameStepId: String?, val at: String?,
    ) : ComputerAgentEvent
    data class Ended(val runId: String, val status: String, val stopReason: String?, val agent: ComputerAgent?) : ComputerAgentEvent
    data class BreakerChanged(val breaker: ComputerBreaker) : ComputerAgentEvent
    /** `computer.subtask`: phase is started | step | finished (the chat line). */
    data class Subtask(val phase: String, val runId: String?, val parentRunId: String?, val goal: String?, val message: String?) : ComputerAgentEvent

    companion object {
        fun parse(raw: String): ComputerAgentEvent? {
            val o = runCatching { ApiJson.default.parseToJsonElement(raw) }.getOrNull() as? JsonObject ?: return null
            val d = o.child("data")
            return when (o.str("type")) {
                "agent.upserted" -> ComputerAgent.parse(d.child("agent"))?.let(::Upserted)
                "agent.step" -> d?.let {
                    Step(it.str("run_id") ?: return null, it.int("step_count"), it.str("step"), it.bool("ok") ?: true,
                        it.int("x"), it.int("y"), it.int("screen_w"), it.int("screen_h"), it.str("frame_step_id"), it.str("at"))
                }
                "agent.ended" -> d?.let {
                    Ended(it.str("run_id") ?: return null, it.str("status") ?: "done", it.str("stop_reason"), ComputerAgent.parse(it.child("agent")))
                }
                "breaker.changed" -> BreakerChanged(ComputerBreaker.parse(d.child("breaker") ?: d))
                "computer.subtask" -> d?.let { Subtask(it.str("phase") ?: return null, it.str("run_id"), it.str("parent_run_id"), it.str("goal"), it.str("message")) }
                else -> null
            }
        }
    }
}

/** A friendly failure; [noComputer] is the empty state (no computer on the account), not an error. */
class ComputerAgentsException(message: String, val noComputer: Boolean = false, val status: Int? = null, val code: String? = null) : Exception(message)

/**
 * The Agents routes of the user's own allternit-api through the relay (iOS ComputerAgentsClient).
 * Every call throws [ComputerAgentsException] with a sentence that is safe to show.
 */
class ComputerAgentsClient(private val backend: ChatBackend) {

    suspend fun list(filter: ComputerAgentsFilter = ComputerAgentsFilter()): ComputerAgentList {
        val query = buildList {
            add("status=" + Uri.encode(filter.status))
            filter.sessionId?.let { add("session_id=" + Uri.encode(it)) }
            filter.botId?.let { add("bot_id=" + Uri.encode(it)) }
            filter.computerId?.let { add("computer_id=" + Uri.encode(it)) }
        }.joinToString("&")
        val o = call("GET", "$BASE?$query").obj
        return ComputerAgentList(
            agents = o.list("agents").mapNotNull { ComputerAgent.parse(it) },
            breaker = ComputerBreaker.parse(o.child("breaker")),
            counts = ComputerAgentCounts.parse(o.child("counts")),
            unreachable = (o?.get("unreachable") as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
        )
    }

    /** `POST /computer-agents/:run_id/stop` (owner only): `{run_id, status:"stopped", agent}`. */
    suspend fun stop(runId: String): StopResult {
        val o = call("POST", "$BASE/${Uri.encode(runId)}/stop", "{}").obj
        return StopResult(o.str("status") ?: "stopped", ComputerAgent.parse(o.child("agent")))
    }

    /** `POST /computer-agents/stop-all {reason}`. */
    suspend fun stopAll(reason: String = "Stopped from the phone"): StopAllResult {
        val o = call("POST", "$BASE/stop-all", buildJsonObject { put("reason", reason) }.toString()).obj
        return StopAllResult(
            o.int("stopped") ?: 0,
            (o?.get("run_ids") as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
            (o?.get("epoch") as? JsonPrimitive)?.contentOrNull?.toLongOrNull(),
        )
    }

    suspend fun breaker(): ComputerBreaker = ComputerBreaker.parse(call("GET", "$BASE/breaker").obj)

    /** `POST /computer-agents/breaker/resume {computer_id?, run_id?}`; the person's session only. Returns the breaker after. */
    suspend fun resumeBreaker(computerId: String? = null, runId: String? = null): ComputerBreaker {
        val body = buildJsonObject {
            computerId?.let { put("computer_id", it) }
            runId?.let { put("run_id", it) }
        }.toString()
        val o = call("POST", "$BASE/breaker/resume", body).obj
        return ComputerBreaker.parse(o.child("breaker") ?: o)
    }

    suspend fun steps(runId: String): ComputerAgentSteps {
        val o = call("GET", "$BASE/${Uri.encode(runId)}/steps").obj
        return ComputerAgentSteps(
            o.str("run_id") ?: runId, o.str("computer_id"),
            o.list("steps").mapNotNull { s ->
                ComputerAgentStep(s.str("id") ?: return@mapNotNull null, s.str("run_id") ?: runId, s.str("at").orEmpty(),
                    s.str("label").orEmpty(), s.bool("ok") ?: true, s.str("thumbnail"), s.bool("snapshot") ?: false)
            },
        )
    }

    /** The relay path of a run's tile frame (`w` is the long side, 64..1280); pair it with [frame]. */
    fun framePath(runId: String, width: Int = 480): String = "$BASE/${Uri.encode(runId)}/frame?w=${width.coerceIn(64, 1280)}"

    /** The newest redacted PNG of the run, or null before its first snapshot (404 `no_frame`) or when no computer answers. */
    suspend fun frame(runId: String, width: Int = 480): ByteArray? {
        val (status, bytes) = backend.runtimeBytes(framePath(runId, width), "image/png") ?: return null
        return if (status in 200..299 && bytes.isNotEmpty()) bytes else null
    }

    /** `POST /computer-agents/:run_id/end`: the driving client marks its own run finished (done | failed). */
    suspend fun end(runId: String, status: String = "done", reason: String? = null) {
        val body = buildJsonObject {
            put("status", status)
            reason?.let { put("reason", it.take(200)) }
        }.toString()
        call("POST", "$BASE/${Uri.encode(runId)}/end", body)
    }

    /** The owner-wide stream. Ends when the connection drops; throws [ComputerAgentsException] if it can't connect. */
    fun events(): kotlinx.coroutines.flow.Flow<ComputerAgentEvent> = kotlinx.coroutines.flow.flow {
        try {
            backend.runtimeEvents("$BASE/events").collect { e ->
                if (e.data.isEmpty()) return@collect
                ComputerAgentEvent.parse(e.data)?.let { emit(it) }
            }
        } catch (_: NoComputerException) {
            throw ComputerAgentsException(NO_COMPUTER, noComputer = true)
        } catch (e: IllegalStateException) {
            throw ComputerAgentsException(e.message ?: UNREACHABLE)
        }
    }

    private suspend fun call(method: String, path: String, body: String? = null): JsonElement =
        when (val r = backend.runtimeJson(method, path, body)) {
            is RuntimeCall.Ok -> r.body
            RuntimeCall.NoComputer -> throw ComputerAgentsException(NO_COMPUTER, noComputer = true)
            is RuntimeCall.Failed -> throw ComputerAgentsException(r.message)
            is RuntimeCall.Http -> throw ComputerAgentsException(
                when (r.code) {
                    "run_not_found" -> "That agent isn't running any more."
                    "forbidden_caller" -> "Only you can do that, from your own signed-in phone."
                    else -> r.message?.takeIf { it.isNotBlank() } ?: "The computer couldn't do that (HTTP ${r.status}). Try again."
                },
                status = r.status, code = r.code,
            )
        }

    private companion object {
        const val BASE = "/api/v1/computer-agents"
        const val NO_COMPUTER = "No computer is connected. Pair one in Computers, or wake your cloud computer."
        const val UNREACHABLE = "This computer isn't responding."
    }
}

/** The latest `computer.subtask` of a child run (B4): the chat line reads goal, phase and the report back from it. */
data class ComputerSubtask(val phase: String, val runId: String, val parentRunId: String?, val goal: String?, val message: String?) {
    val finished: Boolean get() = phase == "finished"
}

/** Everything a screen draws, in one immutable value (replace, never mutate). */
data class ComputerAgentsState(
    val agents: List<ComputerAgent> = emptyList(),
    val breaker: ComputerBreaker = ComputerBreaker.CLOSED,
    val counts: ComputerAgentCounts = ComputerAgentCounts(),
    val loaded: Boolean = false,
    /** No computer on the account: show the empty state, not an error. */
    val noComputer: Boolean = false,
    /** A sentence for the last failed load or action; cleared by the next success. */
    val error: String? = null,
    /** True while the live stream is connected; false means the list is being polled. */
    val live: Boolean = false,
    /** Run ids with a Stop in flight (disable their Stop button). */
    val stopping: Set<String> = emptySet(),
    val stoppingAll: Boolean = false,
    /** Last pointer position per run id, as fractions of the screen. */
    val cursors: Map<String, ComputerAgentCursor> = emptyMap(),
    /** Cloud merged list only: runtimes that did not answer. */
    val unreachable: List<String> = emptyList(),
    /** Latest `computer.subtask` per CHILD run id (the chat line's key; never the tool input's run_id, which is the parent). */
    val subtasks: Map<String, ComputerSubtask> = emptyMap(),
) {
    fun agent(runId: String): ComputerAgent? = agents.firstOrNull { it.runId == runId }
    val active: List<ComputerAgent> get() = agents.filter { it.isActive }
    val ended: List<ComputerAgent> get() = agents.filter { !it.isActive }
    val needsYouCount: Int get() = counts.needsYou
    val hasActive: Boolean get() = counts.active > 0
}

/**
 * The Agents wall's state holder (iOS ComputerAgentsStore; this module's way: Compose state plus a
 * [CoroutineScope], like [AciRunModel]). A screen calls [start] when it appears and [close] when it
 * goes; [state] is read in composition. Reads the stream and falls back to polling [POLL_MS] while the
 * stream is down; stop and stop-all update the rows at once and the next event or list settles them.
 */
class ComputerAgentsStore(
    private val client: ComputerAgentsClient,
    private val filter: ComputerAgentsFilter = ComputerAgentsFilter(),
) {
    constructor(backend: ChatBackend, filter: ComputerAgentsFilter = ComputerAgentsFilter()) : this(ComputerAgentsClient(backend), filter)

    var state by mutableStateOf(ComputerAgentsState())
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var job: Job? = null

    /** Connects (idempotent). Safe to call again after [stop]. */
    fun start() {
        if (job?.isActive == true) return
        job = scope.launch { loop() }
    }

    /** Pauses the stream and the polling; the last state stays. */
    fun stop() {
        job?.cancel()
        job = null
        state = state.copy(live = false)
    }

    /** Ends the holder for good (leaving the screen). */
    fun close() {
        stop()
        scope.cancel()
    }

    /** Ends the holder and drops everything it held (another account or computer takes over). */
    fun clear() {
        close()
        state = ComputerAgentsState()
    }

    /** Reloads the list now (pull to refresh). */
    suspend fun refresh() {
        load()
    }

    /** Stop one run. Marks it stopped at once; a failure puts the sentence in [ComputerAgentsState.error] and reloads. */
    fun stopRun(runId: String) {
        scope.launch {
            state = state.copy(stopping = state.stopping + runId)
            try {
                val r = client.stop(runId)
                state = withAgents(state.copy(stopping = state.stopping - runId, error = null)) { list ->
                    list.map { if (it.runId == runId && it.isActive) (r.agent ?: it).copy(status = r.status) else it }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ComputerAgentsException) {
                state = state.copy(stopping = state.stopping - runId, error = e.message)
                load()
            }
        }
    }

    /** Stop all (instant, no confirm: P5). [onResult] gets the server's `stopped` count, or null when it failed (the sentence is in [ComputerAgentsState.error]). */
    fun stopAll(reason: String = "Stopped from the phone", onResult: (Int?) -> Unit = {}) {
        scope.launch {
            state = state.copy(stoppingAll = true)
            try {
                val r = client.stopAll(reason)
                val ids = r.runIds.toSet()
                state = withAgents(state.copy(stoppingAll = false, error = null)) { list ->
                    list.map { if (it.isActive && (ids.isEmpty() || it.runId in ids)) it.copy(status = "stopped") else it }
                }
                onResult(r.stopped)
                load()
            } catch (e: CancellationException) {
                throw e
            } catch (e: ComputerAgentsException) {
                state = state.copy(stoppingAll = false, error = e.message)
                onResult(null)
                load()
            }
        }
    }

    /** Resume after a pause or trip (the person's own session only; the server refuses anything else). */
    fun resume(computerId: String? = null) {
        scope.launch {
            try {
                state = state.copy(breaker = client.resumeBreaker(computerId), error = null)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ComputerAgentsException) {
                state = state.copy(error = e.message)
            }
        }
    }

    /** Replay: the run's history steps. */
    suspend fun steps(runId: String): ComputerAgentSteps = client.steps(runId)

    /** The tile frame for a run (PNG bytes), null while it has none. Call again when the row's `frameStepId` changes. */
    suspend fun frame(runId: String, width: Int = 480): ByteArray? = client.frame(runId, width)

    fun dismissError() {
        state = state.copy(error = null)
    }

    private suspend fun loop() {
        var failures = 0
        while (true) {
            if (!load()) {
                // No stream without a list: no computer or unreachable. Poll, slower the longer it fails.
                delay((POLL_MS * (1 + failures.coerceAtMost(3))))
                failures++
                continue
            }
            try {
                state = state.copy(live = true)
                client.events().collect { apply(it) }
                failures = 0
            } catch (e: CancellationException) {
                throw e
            } catch (e: ComputerAgentsException) {
                failures++
            } finally {
                state = state.copy(live = false)
            }
            // The stream ended or failed: poll once after a pause, then reconnect.
            delay(POLL_MS)
        }
    }

    /** One list call. True when it worked. */
    private suspend fun load(): Boolean = try {
        val l = client.list(filter)
        state = state.copy(
            agents = l.agents, breaker = l.breaker, counts = l.counts, loaded = true,
            noComputer = false, error = null, unreachable = l.unreachable,
        )
        true
    } catch (e: CancellationException) {
        throw e
    } catch (e: ComputerAgentsException) {
        state = state.copy(loaded = true, noComputer = e.noComputer, error = if (e.noComputer) null else e.message)
        false
    }

    private fun apply(e: ComputerAgentEvent) {
        when (e) {
            is ComputerAgentEvent.Upserted -> state = withAgents(state) { list ->
                if (list.any { it.runId == e.agent.runId }) list.map { if (it.runId == e.agent.runId) e.agent else it }
                else listOf(e.agent) + list
            }
            is ComputerAgentEvent.Step -> state = withAgents(withCursor(state, e)) { list ->
                list.map {
                    if (it.runId != e.runId) it
                    else it.copy(
                        stepCount = e.stepCount ?: it.stepCount, step = e.step ?: it.step,
                        frameStepId = e.frameStepId ?: it.frameStepId, updatedAt = e.at ?: it.updatedAt,
                    )
                }
            }
            is ComputerAgentEvent.Ended -> state = withAgents(state) { list ->
                list.map {
                    if (it.runId != e.runId) it
                    else (e.agent ?: it).copy(status = e.status, stopReason = e.stopReason ?: it.stopReason)
                }
            }
            is ComputerAgentEvent.BreakerChanged -> state = state.copy(breaker = e.breaker)
            is ComputerAgentEvent.Subtask -> e.runId?.let { id ->
                val before = state.subtasks[id]
                // Later phases may omit the goal; keep what an earlier one said.
                state = state.copy(subtasks = state.subtasks + (id to ComputerSubtask(e.phase, id, e.parentRunId ?: before?.parentRunId, e.goal ?: before?.goal, e.message ?: before?.message)))
            }
        }
    }

    private fun withCursor(s: ComputerAgentsState, e: ComputerAgentEvent.Step): ComputerAgentsState {
        val x = e.x; val y = e.y; val w = e.screenW; val h = e.screenH
        if (x == null || y == null || w == null || h == null || w <= 0 || h <= 0) return s
        return s.copy(cursors = s.cursors + (e.runId to ComputerAgentCursor((x.toFloat() / w).coerceIn(0f, 1f), (y.toFloat() / h).coerceIn(0f, 1f))))
    }

    private fun withAgents(s: ComputerAgentsState, f: (List<ComputerAgent>) -> List<ComputerAgent>): ComputerAgentsState {
        val next = f(s.agents)
        return s.copy(agents = next, counts = ComputerAgentCounts.of(next))
    }

    companion object {
        const val POLL_MS = 5_000L
    }
}

private fun JsonObject?.int(key: String): Int? = (this?.get(key) as? JsonPrimitive)?.takeIf { it !is JsonNull }?.intOrNull
