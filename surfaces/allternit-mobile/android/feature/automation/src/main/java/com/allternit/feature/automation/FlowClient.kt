package com.allternit.feature.automation

import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.RuntimeEvent
import kotlinx.coroutines.flow.Flow
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** Why a call did not work, in the words the screen shows. */
sealed interface FlowResult<out T> {
    data class Ok<T>(val value: T) : FlowResult<T>
    data class Fail(val why: Why, val message: String, val code: String? = null) : FlowResult<Nothing>
}

enum class Why {
    /** 404 or 405 with no `error.code`: no Automation Tasks routes there yet (section 14). */
    OldVersion,
    /** No computer is connected, or it is off. Nothing was sent. */
    NoComputer,
    SignedOut,
    /** The answer was lost, so the call may have gone through. */
    LostAnswer,
    Refused,
}

internal fun <T> FlowResult<T>.orNull(): T? = (this as? FlowResult.Ok)?.value
internal inline fun <T, R> FlowResult<T>.map(f: (T) -> R?): FlowResult<R> = when (this) {
    is FlowResult.Ok -> f(value)?.let { FlowResult.Ok(it) } ?: FlowResult.Fail(Why.Refused, "Allternit sent something this app can't read. Update the app and try again.")
    is FlowResult.Fail -> this
}

/** What an error answer means. [message] is the server's own sentence. */
internal fun flowFailure(status: Int, code: String?, message: String?): FlowResult.Fail {
    val word = code.orEmpty().lowercase()
    val text = message?.takeIf { it.isNotBlank() && it != code } ?: "Something went wrong. Try again."
    return when {
        word == "computer_offline" || word.startsWith("runtime_") || word == "compute_required" -> FlowResult.Fail(Why.NoComputer, "Your computer is off. Turn it on and try again.", code)
        status == 401 -> FlowResult.Fail(Why.SignedOut, "Sign in again to continue.", code)
        code == null && (status == 404 || status == 405) -> FlowResult.Fail(Why.OldVersion, UPDATE_COMPUTER)
        // Both mean "it may have started": the same key is safe to send again.
        word == "computer_timeout" || word == "internal" || (code == null && status >= 500) -> FlowResult.Fail(Why.LostAnswer, text, code)
        else -> FlowResult.Fail(Why.Refused, text, code)
    }
}

/** The contract's routes: [Place.Computer] rides the relay to the person's computer, [Place.Account] is cloud-api's copy. */
class FlowClient(private val backend: ChatBackend) {
    enum class Place { Computer, Account }

    private fun root(p: Place) = if (p == Place.Computer) "automation/flows" else "account-automations"
    private fun approvals(p: Place) = if (p == Place.Computer) "automation/approvals" else "account-automations/approvals"

    // Lists

    suspend fun items(): FlowResult<List<FlowItem>> {
        val out = ArrayList<FlowItem>()
        var cursor: String? = null
        for (page in 0 until 10) {
            when (val r = call(Place.Computer, "GET", "automation/items" + (cursor?.let { "?cursor=" + esc(it) } ?: ""))) {
                is FlowResult.Fail -> return r
                is FlowResult.Ok -> {
                    val o = r.value.obj
                    out += o.list("items").mapNotNull { FlowItem.parse(it) }
                    val next = o.str("nextCursor")
                    if (next.isNullOrEmpty() || next == cursor) return FlowResult.Ok(out)
                    cursor = next
                }
            }
        }
        return FlowResult.Ok(out)
    }

    suspend fun flows(p: Place): FlowResult<List<FlowDef>> = call(p, "GET", root(p)).map { v -> v.obj.list("automations").mapNotNull { it.child("definition") }.map { FlowDef(it) } }
    suspend fun flow(id: String, p: Place): FlowResult<FlowDef> = call(p, "GET", "${root(p)}/${esc(id)}").map(::asDef)
    suspend fun runs(): FlowResult<List<FlowRun>> = call(Place.Computer, "GET", "automation/runs").map(::asRuns)
    suspend fun runsOf(id: String, p: Place): FlowResult<List<FlowRun>> = call(p, "GET", "${root(p)}/${esc(id)}/runs").map(::asRuns)

    // One task

    /** A new task has no id or version: the server gives both. */
    suspend fun create(d: FlowDef, p: Place): FlowResult<FlowDef> =
        call(p, "POST", root(p), buildJsonObject { put("definition", d.json.without("id").without("version")) }).map(::asDef)

    /** Sends the version it read; a newer one on the server is `stale_version`. */
    suspend fun save(d: FlowDef, p: Place): FlowResult<FlowDef> =
        call(p, "PUT", "${root(p)}/${esc(d.id)}", buildJsonObject { put("definition", d.json) }).map(::asDef)

    suspend fun delete(id: String, version: Long, p: Place): FlowResult<Unit> = call(p, "DELETE", "${root(p)}/${esc(id)}?version=$version").map { }
    suspend fun fromRoutine(routineId: String): FlowResult<FlowDef> = call(Place.Computer, "POST", "automation/flows/from-routine/${esc(routineId)}", buildJsonObject { }).map(::asDef)

    /** What stops it from being saved, one plain line each. */
    suspend fun problems(d: FlowDef): List<FlowProblem> =
        call(Place.Computer, "POST", "automation/flows/validate", buildJsonObject { put("definition", d.json) }).orNull()?.obj.list("problems")
            .map { FlowProblem(it.str("stepId"), it.str("field"), it.str("message") ?: "This step needs fixing.") }

    /** Words to steps. Never saves. */
    suspend fun draft(words: String, current: FlowDef?): FlowResult<Pair<FlowDef, List<String>>> =
        call(Place.Computer, "POST", "automation/flows/draft", buildJsonObject { put("words", words); current?.let { put("current", it.json) } })
            .map { v -> v.obj.child("definition")?.let { FlowDef(it) to v.obj.words("changes") } }

    // Runs

    /** [key] is the tap's own key: sending it again returns the same run. */
    suspend fun run(id: String, key: String, p: Place): FlowResult<FlowRun> = call(p, "POST", "${root(p)}/${esc(id)}/run", buildJsonObject { put("source", "hand") }, key).map(::asRun)
    suspend fun runDetail(runId: String): FlowResult<FlowRun> = call(Place.Computer, "GET", "automation/runs/${esc(runId)}").map(::asRun)
    suspend fun stop(runId: String): FlowResult<FlowRun> = call(Place.Computer, "POST", "automation/runs/${esc(runId)}/stop").map(::asRun)
    suspend fun retry(runId: String, step: String): FlowResult<FlowRun> = onStep(runId, step, "retry", null)
    suspend fun answer(runId: String, step: String, yes: Boolean, note: String?): FlowResult<FlowRun> =
        onStep(runId, step, "answer", buildJsonObject { put("answer", if (yes) "yes" else "no"); note?.takeIf { it.isNotBlank() }?.let { put("note", it) } })
    suspend fun settle(runId: String, step: String, wentOut: Boolean): FlowResult<FlowRun> = onStep(runId, step, "resolve-unknown", buildJsonObject { put("wentOut", wentOut) })

    private suspend fun onStep(runId: String, step: String, verb: String, body: JsonElement?) =
        call(Place.Computer, "POST", "automation/runs/${esc(runId)}/steps/${esc(step)}/$verb", body).map(::asRun)

    // Approvals (section 6)

    /** Opening the review: the computer makes ready any text that goes out from the person's own phone. */
    suspend fun openApproval(id: String, p: Place): FlowResult<Approval> =
        (if (p == Place.Computer) call(p, "POST", "${approvals(p)}/${esc(id)}/prepare") else call(p, "GET", "${approvals(p)}/${esc(id)}")).map(::asApproval)

    suspend fun readApproval(id: String, p: Place): FlowResult<Approval> = call(p, "GET", "${approvals(p)}/${esc(id)}").map(::asApproval)

    /** The only call in this app that can approve a task's texts, calls and app actions. [hash] is what the screen showed. */
    suspend fun decide(id: String, decision: String, hash: String, note: String?, p: Place): FlowResult<Approval> =
        call(p, "POST", "${approvals(p)}/${esc(id)}/decision", buildJsonObject {
            put("decision", decision); put("hash", hash); note?.takeIf { it.isNotBlank() }?.let { put("note", it) }
        }).map(::asApproval)

    // Plans (section 7)

    suspend fun consents(): FlowResult<Set<String>> = call(Place.Account, "GET", "account-automations/plan-consents").map { v -> v.obj.list("consents").mapNotNull { it.str("vendor") }.toSet() }
    suspend fun accept(vendor: String): FlowResult<Unit> =
        call(Place.Account, "PUT", "account-automations/plan-consents", buildJsonObject { put("vendor", vendor); put("accepted", true) }).map { }

    /** The computer's live events; the caller keeps the ones named `automation.*`. */
    fun events(): Flow<RuntimeEvent> = backend.runtimeEvents("/api/v1/events/stream")

    // Plumbing

    private fun asDef(v: JsonElement): FlowDef? = v.obj.child("definition")?.let { FlowDef(it) }
    private fun asRun(v: JsonElement): FlowRun? = (v.obj.child("run") ?: v.obj)?.let { FlowRun.parse(it) }
    private fun asRuns(v: JsonElement): List<FlowRun> = v.obj.list("runs").mapNotNull { FlowRun.parse(it) }
    private fun asApproval(v: JsonElement): Approval? = v.obj.child("approval")?.let { Approval.parse(it) }

    private suspend fun call(p: Place, method: String, path: String, body: JsonElement? = null, key: String? = null): FlowResult<JsonElement> {
        val sent = body?.toString() ?: if (method == "GET" || method == "DELETE") null else "{}"
        return if (p == Place.Computer) computer(method, path, sent, key) else account(method, path, sent, key)
    }

    private suspend fun computer(method: String, path: String, body: String?, key: String?): FlowResult<JsonElement> =
        when (val r = backend.runtimeJson(method, "/api/v1/$path", body, headers = key?.let { mapOf("Idempotency-Key" to it) } ?: emptyMap())) {
            is RuntimeCall.Ok -> FlowResult.Ok(r.body)
            RuntimeCall.NoComputer -> FlowResult.Fail(Why.NoComputer, "Connect a computer to do that.")
            is RuntimeCall.Http -> flowFailure(r.status, r.code, r.message)
            // The relay's "isn't responding" answer comes before anything is sent. Any other failure may have lost the answer.
            is RuntimeCall.Failed -> if (method == "GET" || r.message.startsWith("Your computer isn't responding")) FlowResult.Fail(Why.NoComputer, r.message)
            else FlowResult.Fail(Why.LostAnswer, "Your computer didn't answer. Check before you try again.")
        }

    private suspend fun account(method: String, path: String, body: String?, key: String?): FlowResult<JsonElement> {
        val base = LibraryNet.config.cloudBaseUrl
        val port = if (base.port != HttpUrl.defaultPort(base.scheme)) ":${base.port}" else ""
        val url = (base.scheme + "://" + base.host + port + "/api/v1/" + path).toHttpUrlOrNull() ?: return FlowResult.Fail(Why.Refused, "Something went wrong. Try again.")
        var request = ApiCall.request(method, url, body)
        if (key != null) request = request.newBuilder().header("Idempotency-Key", key).build()
        return when (val r = ApiCall.executeJson(LibraryNet.okHttp, request)) {
            is ApiResult.Ok -> FlowResult.Ok(r.value)
            is ApiResult.HttpError -> flowFailure(r.status, r.code, r.message)
            is ApiResult.Network -> FlowResult.Fail(Why.LostAnswer, "You're offline. Check your connection and try again.", "offline")
            is ApiResult.Decode -> FlowResult.Fail(Why.LostAnswer, "Allternit sent something this app can't read. Update the app and try again.")
        }
    }
}
