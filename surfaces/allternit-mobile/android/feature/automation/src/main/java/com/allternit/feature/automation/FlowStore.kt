package com.allternit.feature.automation

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiJson
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.RuntimeEvent
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.onStart
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import java.util.UUID

/** Where the list came from: this computer, a computer with no Automation Tasks yet, the account's copy, or signed out. */
enum class FlowPlace { Loading, Computer, OldComputer, Account, SignedOut, Failed }

/** The contract's list as rows, plus the older routes' own rows for what they know better (runs, instructions). */
internal fun mergeRows(items: List<FlowItem>, older: List<AutoTask>, place: FlowPlace): List<AutoTask> {
    val beats = older.filter { it.type == TaskType.Heartbeat }
    if (place != FlowPlace.Computer && place != FlowPlace.Account) return older
    val byId = older.associateBy { it.type.name.lowercase() + ":" + it.id }
    val rows = items.mapNotNull { i ->
        if (i.source == "flow") return@mapNotNull i.asTask(TaskType.Flow)
        val known = byId[i.id]
        if (known != null) return@mapNotNull known.copy(item = i, zone = i.start.child("schedule").str("timezone"))
        when (i.source) { "routine" -> i.asTask(TaskType.Routine); "loop" -> i.asTask(TaskType.Loop); "goal" -> i.asTask(TaskType.Goal); else -> null }
    }
    // The items list leaves out a routine that became a task, so an older row it doesn't name stays out too.
    // The account's copy holds only tasks: the older rows still show there.
    return if (place == FlowPlace.Account) rows + older else rows + beats
}

private fun FlowItem.asTask(type: TaskType): AutoTask {
    val s = start.child("schedule")
    val time = start.str("kind") == "time"
    return AutoTask(
        type, refId, name, summary, if (enabled) "active" else "paused",
        if (time) s.str("type") ?: "cron" else "manual", if (time) s.str("expression").orEmpty() else "",
        null, null, nextRunAt ?: s.str("expression").takeIf { time && s.str("type") == "once" }, lastRun?.at, null,
        listOfNotNull(lastRun?.let { RunTick(it.id.orEmpty(), it.state, it.at, null, null) }), "",
        progress = progress, targetDate = dueDate, item = this, zone = if (time) s.str("timezone") else null,
    )
}

/**
 * Tasks, their runs and live updates. With a computer: `GET /automation/items` and the event stream, read again after
 * every reconnect. With no computer: the account's copy, with no live view (contract sections 7, 10 and 14).
 */
class FlowStore(val client: FlowClient) {
    var place by mutableStateOf(FlowPlace.Loading)
        private set
    var items by mutableStateOf<List<FlowItem>>(emptyList())
        private set
    var defs by mutableStateOf<Map<String, FlowDef>>(emptyMap())
        private set
    var runs by mutableStateOf<Map<String, FlowRun>>(emptyMap())
        private set
    /** Tasks and runs with a call in flight. */
    var busy by mutableStateOf<Set<String>>(emptySet())
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    /** What the last action couldn't do. */
    var notice by mutableStateOf<String?>(null)

    /** One key per Run now tap, kept while its answer is unknown, so trying again can't start a second run. */
    private val openTaps = HashMap<String, String>()
    /** When an event last changed a run: a read that began before it is older. */
    private val heardAt = HashMap<String, Int>()
    private var clock = 0
    private val watched = HashSet<String>()

    val api: FlowClient.Place get() = if (place == FlowPlace.Account) FlowClient.Place.Account else FlowClient.Place.Computer
    /** New tasks and workflows can be saved here. */
    val canEdit: Boolean get() = place == FlowPlace.Computer || place == FlowPlace.Account

    suspend fun load() {
        val began = clock
        when (val list = client.items()) {
            is FlowResult.Ok -> coroutineScope {
                val d = async { client.flows(FlowClient.Place.Computer).orNull() }
                val r = async { client.runs().orNull() }
                d.await()?.let { all -> defs = all.associateBy { it.id } }
                keep(r.await().orEmpty(), began)
                items = list.value
                place = FlowPlace.Computer
                failure = null
            }
            is FlowResult.Fail -> when (list.why) {
                Why.OldVersion -> { items = emptyList(); defs = emptyMap(); failure = null; place = FlowPlace.OldComputer }
                Why.NoComputer -> loadAccount()
                Why.SignedOut -> place = FlowPlace.SignedOut
                else -> fail(list.message)
            }
        }
    }

    private suspend fun loadAccount() {
        when (val r = client.flows(FlowClient.Place.Account)) {
            is FlowResult.Ok -> showAccount(r.value)
            is FlowResult.Fail -> when (r.why) {
                // An older cloud-api: nothing is kept in the account yet, so nothing can be made there either.
                Why.OldVersion -> { items = emptyList(); defs = emptyMap(); failure = null; place = FlowPlace.OldComputer }
                Why.SignedOut -> place = FlowPlace.SignedOut
                else -> fail(r.message)
            }
        }
    }

    private fun showAccount(all: List<FlowDef>) {
        defs = all.associateBy { it.id }
        items = all.map { FlowItem.of(it) }
        failure = null
        place = FlowPlace.Account
    }

    /** A list already on screen stays; the line above it says what happened. */
    private fun fail(message: String) {
        failure = message
        if (place == FlowPlace.Loading) place = FlowPlace.Failed
    }

    private fun hear(id: String) { clock++; heardAt[id] = clock }
    private fun put(r: FlowRun) { runs = runs + (r.id to (runs[r.id]?.updatedWith(r) ?: r)) }
    private fun keep(list: List<FlowRun>, began: Int) = list.forEach { if ((heardAt[it.id] ?: 0) <= began) put(it) }

    fun runsOf(flowId: String): List<FlowRun> = runs.values.filter { it.automationId == flowId }.sortedByDescending { it.createdAt.orEmpty() }

    suspend fun loadRuns(flowId: String) {
        val began = clock
        when (val r = client.runsOf(flowId, api)) { is FlowResult.Ok -> keep(r.value, began); is FlowResult.Fail -> notice = r.message }
    }

    /** Reads one run in full. Null when it worked, else what to show. The account keeps summaries only. */
    suspend fun loadRun(id: String): String? {
        if (place == FlowPlace.Account) return null
        repeat(3) { n ->
            val began = clock
            when (val r = client.runDetail(id)) {
                is FlowResult.Fail -> return r.message
                is FlowResult.Ok -> if (n == 2 || (heardAt[id] ?: 0) <= began) { put(r.value); return null }
            }
        }
        return null
    }

    /** A run on screen: read again when the connection comes back. */
    fun watch(id: String, on: Boolean) { if (on) watched += id else watched -= id }

    /** Follows live events while the screen is up. Waits 1, 2, 4… up to 30 seconds between tries. */
    suspend fun follow(reload: suspend () -> Unit) {
        var wait = 1_000L
        var first = true
        while (true) {
            if (place == FlowPlace.Computer) {
                try {
                    coroutineScope {
                        val pending = java.util.concurrent.atomic.AtomicBoolean(false)
                        // Several events in a row read the list once.
                        val reader = async { while (true) { delay(700); if (pending.getAndSet(false)) reload() } }
                        client.events().onStart { if (!first) pending.set(true) }.collect { e ->
                            if (!first && wait > 1_000L) watched.toList().forEach { loadRun(it) }
                            first = false
                            wait = 1_000L
                            if (apply(e)) pending.set(true)
                        }
                        reader.cancel()
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // The stream dropped or never opened: try again after the wait.
                }
            }
            delay(wait)
            // No live view: look again now and then, so a computer that connects shows up.
            if (place != FlowPlace.SignedOut && wait >= 30_000L) reload()
            wait = (wait * 2).coerceAtMost(30_000L)
        }
    }

    /** True when the list should be read again. */
    private suspend fun apply(e: RuntimeEvent): Boolean {
        if (!e.event.startsWith("automation.")) return false
        val o = runCatching { ApiJson.default.parseToJsonElement(e.data) as? JsonObject }.getOrNull() ?: return true
        when (e.event) {
            "automation.run.changed" -> o.child("run")?.let { FlowRun.parse(it) }?.let { r ->
                hear(r.id); put(r)
                if (r.isFinal && r.id in watched) loadRun(r.id)
            }
            "automation.step.changed" -> {
                val id = o.str("runId") ?: return false
                val step = o.child("step")?.let { FlowStepState.parse(it) } ?: return false
                hear(id)
                val run = runs[id] ?: return false
                val steps = run.steps ?: return false
                val next = if (steps.any { it.stepId == step.stepId }) steps.map { if (it.stepId == step.stepId) step else it } else steps + step
                runs = runs + (id to run.copy(steps = next))
                return false
            }
            "automation.approval.requested", "automation.approval.resolved" -> o.str("runId")?.let { if (it in watched) loadRun(it) }
        }
        return true
    }

    // Actions

    private suspend fun <T> doing(key: String, f: suspend () -> T?): T? {
        if (key in busy) return null
        busy = busy + key
        notice = null
        try { return f() } finally { busy = busy - key }
    }

    /** Starts a run and returns it. */
    suspend fun run(flowId: String): FlowRun? = doing(flowId) {
        val key = openTaps.getOrPut(flowId) { UUID.randomUUID().toString() }
        when (val r = client.run(flowId, key, api)) {
            is FlowResult.Ok -> { openTaps.remove(flowId); put(r.value); r.value }
            is FlowResult.Fail -> { if (r.why != Why.LostAnswer) openTaps.remove(flowId); notice = r.message; null }
        }
    }

    suspend fun stop(runId: String) = change(runId) { client.stop(runId) }
    suspend fun retry(runId: String, step: String) = change(runId) { client.retry(runId, step) }
    suspend fun answer(runId: String, step: String, yes: Boolean, note: String?) = change(runId) { client.answer(runId, step, yes, note) }
    suspend fun settle(runId: String, step: String, wentOut: Boolean) = change(runId) { client.settle(runId, step, wentOut) }

    private suspend fun change(runId: String, call: suspend () -> FlowResult<FlowRun>) {
        doing<Unit>(runId) {
            val r = call()
            if (r is FlowResult.Fail) { loadRun(runId); notice = r.message } else r.orNull()?.let { put(it) }
            Unit
        }
    }

    /** Deleting stops future starts and cancels what a run has not sent yet. */
    suspend fun delete(flowId: String): Boolean = doing(flowId) {
        val gone = when (val now = client.flow(flowId, api)) { is FlowResult.Ok -> client.delete(flowId, now.value.version, api); is FlowResult.Fail -> now }
        // Already deleted somewhere else counts as deleted.
        if (gone is FlowResult.Fail && gone.code != "not_found") { notice = gone.message; false }
        else { defs = defs - flowId; items = items.filter { it.id != "flow:$flowId" }; true }
    } ?: false

    /** After the editor saved: the list shows it before the next read. */
    fun saved(d: FlowDef) { defs = defs + (d.id to d) }

    suspend fun setEnabled(flowId: String, on: Boolean): Boolean = edit(flowId) { it.with("enabled" to JsonPrimitive(on)) }

    suspend fun move(flowId: String, cron: String, zone: String): Boolean = edit(flowId) { d ->
        d.with("start" to (d.start ?: JsonObject(emptyMap())).with("schedule" to FlowEdit.timeStart("cron", cron, zone).getValue("schedule")))
    }

    /** Changes the version the server has now, so only this one field moves. */
    private suspend fun edit(flowId: String, f: (FlowDef) -> FlowDef): Boolean = doing(flowId) {
        val saved = when (val now = client.flow(flowId, api)) { is FlowResult.Ok -> client.save(f(now.value), api); is FlowResult.Fail -> now }
        when (saved) {
            is FlowResult.Ok -> { defs = defs + (flowId to saved.value); true }
            is FlowResult.Fail -> { notice = saved.message; false }
        }
    } ?: false
}
