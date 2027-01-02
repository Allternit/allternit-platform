package com.allternit.feature.projects

import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.arr
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/*
 * Projects gaps G1-G6, G8 (CONTRACT.md; G7 effort dropped, so no effort field anywhere).
 * Android twin of iOS BotProjectClient / ThreadsClient / AccountProjectsClient additions.
 * Models parse tolerantly from JSON (like the rest of this module): every new field is
 * nullable or defaulted so older servers decode, and an unknown message kind is plain text.
 */

// MARK: - Typed errors

/** The coded refusals the new routes send (iOS `ProjectsGapError`). [Failed] is any other failure. */
sealed class ProjectsGapError(message: String) : Exception(message) {
    data object PersonRequired : ProjectsGapError("Approve this in the Allternit app, signed in as yourself.")
    data object Stale : ProjectsGapError("This changed since you looked. Refresh and try again.")
    data object GithubNotConnected : ProjectsGapError("Connect GitHub to do this.")
    data object NoBranch : ProjectsGapError("This thread has no branch yet.")
    data object TurnRunning : ProjectsGapError("The worker is busy. Try again when it finishes.")
    data object NoOrg : ProjectsGapError("Your account is not in an organization.")
    data object NoPrs : ProjectsGapError("No pull requests are linked to this project.")
    data object Expired : ProjectsGapError("This request expired. Ask again.")
    data object NotOwner : ProjectsGapError("Only the owner can change this.")
    data object NotInOrg : ProjectsGapError("This project belongs to another organization.")
    /** Anything uncoded: [status] is 0 when offline or the body did not decode. */
    class Failed(val status: Int, detail: String?) : ProjectsGapError(detail ?: "Something went wrong. Try again.")

    companion object {
        fun fromCode(code: String?): ProjectsGapError? = when (code?.lowercase()) {
            "person_required" -> PersonRequired
            "stale" -> Stale
            "github_not_connected" -> GithubNotConnected
            "no_branch" -> NoBranch
            "turn_running" -> TurnRunning
            "no_org" -> NoOrg
            "no_prs" -> NoPrs
            "expired" -> Expired
            "not_owner" -> NotOwner
            "not_in_org" -> NotInOrg
            else -> null
        }

        fun from(r: ApiResult<*>): ProjectsGapError = when (r) {
            is ApiResult.HttpError -> fromCode(r.code) ?: fromCode(r.message) ?: Failed(r.status, r.message)
            is ApiResult.Network -> Failed(0, "You're offline. Check your connection and try again.")
            is ApiResult.Decode -> Failed(r.status, "This app needs an update to do that.")
            is ApiResult.Ok -> Failed(0, null)
        }
    }
}

// MARK: - Models (CONTRACT section 1)

private fun JsonObject?.int(key: String): Int? = (this?.get(key) as? JsonPrimitive)?.intOrNull
private fun JsonObject?.strList(key: String): List<String>? =
    (this?.get(key) as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p !is JsonNull }?.content }
private fun JsonObject?.intList(key: String): List<Int> =
    (this?.get(key) as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.intOrNull }.orEmpty()

/** A PR linked to a thread (`BotThread.prs`, synthesis `threadRefs`). state: open|closed|merged|draft; checks: passing|failing|running|none. */
data class ThreadPrRef(val repo: String, val number: Int, val url: String?, val state: String?, val checks: String?, val headSha: String?) {
    companion object {
        fun from(o: JsonObject): ThreadPrRef? {
            val repo = o.str("repo") ?: return null
            val n = o.int("number") ?: return null
            return ThreadPrRef(repo, n, o.str("url"), o.str("state"), o.str("checks"), o.str("headSha"))
        }
    }
}

/** Who gave an order (iOS OrderedBy). Set by the server; older ones send none, and any other kind means it was not recorded. */
data class OrderedBy(val kind: String?, val name: String?, val via: String?) {
    /** "Ann · chat", or "Not recorded" (web `orderText`). Never a raw id, and never a guess. */
    val text: String get() {
        val who = name?.trim()?.ifEmpty { null } ?: when (kind) { "person" -> "A person"; "bot" -> "A bot"; else -> null }
        if (who == null || (kind != "person" && kind != "bot")) return "Not recorded"
        val how = when (via) {
            "chat" -> "chat"; "routine" -> "a routine"; "mention" -> "a mention"; "coordinator" -> "the project lead"
            "phone" -> "phone"; "outside_app" -> "an outside app"; "terminal" -> "the terminal"; else -> null
        }
        return listOfNotNull(who, how).joinToString(" · ")
    }
}

/** The additions a thread view gains (older servers omit them): worktree branch, linked PRs, artifact count, who ordered it. */
data class ThreadGapAdds(val branch: String? = null, val prs: List<ThreadPrRef>? = null, val artifactCount: Int? = null, val orderedBy: OrderedBy? = null) {
    companion object {
        fun from(thread: JsonObject?): ThreadGapAdds = ThreadGapAdds(
            branch = thread.str("branch"),
            prs = (thread?.get("prs") as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let(ThreadPrRef::from) },
            artifactCount = thread.int("artifactCount"),
            orderedBy = (thread?.get("orderedBy") as? JsonObject)?.let { OrderedBy(it.str("kind"), it.str("name"), it.str("via")) },
        )
    }
}

/** One planned task of a batch (`working.tasks`, `fanout.tasks`); `fromMessages` are 1-based positions in the batch. */
data class ProjectPlanTask(val title: String, val fromMessages: List<Int>, val worker: String?, val kept: Boolean,
    val existing: Boolean = false, val reopened: Boolean = false) {
    companion object {
        fun from(o: JsonObject) = ProjectPlanTask(o.str("title") ?: "", o.intList("fromMessages"), o.str("worker"), o.bool("kept") ?: false,
            o.bool("existing") ?: false, o.bool("reopened") ?: false)
    }
}

/** kind "working": phase reading|planned|starting. */
data class ProjectWorkingPayload(val batchId: String?, val phase: String?, val messageCount: Int?, val tasks: List<ProjectPlanTask>?) {
    companion object {
        fun from(o: JsonObject) = ProjectWorkingPayload(o.str("batchId"), o.str("phase"), o.int("messageCount"),
            (o["tasks"] as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let(ProjectPlanTask::from) })
    }
}

/** kind "greeting": starter ids add_repo | start_thread | weekly_update. */
data class ProjectGreetingPayload(val starters: List<Starter>) {
    data class Starter(val id: String, val title: String, val hint: String?)
    companion object {
        fun from(o: JsonObject) = ProjectGreetingPayload(o.list("starters").mapNotNull { s ->
            val id = s.str("id") ?: return@mapNotNull null
            Starter(id, s.str("title") ?: id, s.str("hint"))
        })
    }
}

/** A thread with its PRs inside a synthesis (`threadRefs`). */
data class ProjectThreadRef(val id: String, val title: String?, val botId: String?, val status: String?, val prs: List<ThreadPrRef>?) {
    companion object {
        fun from(o: JsonObject): ProjectThreadRef? {
            val id = o.str("id") ?: return null
            return ProjectThreadRef(id, o.str("title"), o.str("botId"), o.str("status"),
                (o["prs"] as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let(ThreadPrRef::from) })
        }
    }
}

/** fanout / synthesis additions plus the batch marker (`batch == "pending"` on a user message sent batched). */
data class ProjectMessageGapPayload(
    val tasks: List<ProjectPlanTask>?, val kept: List<String>?, val threadRefs: List<ProjectThreadRef>?,
    val readyForReview: List<String>?, val batch: String?,
) {
    companion object {
        fun from(o: JsonObject?) = ProjectMessageGapPayload(
            (o?.get("tasks") as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let(ProjectPlanTask::from) },
            o.strList("kept"),
            (o?.get("threadRefs") as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let(ProjectThreadRef::from) },
            o.strList("readyForReview"),
            o.str("batch"),
        )
    }
}

data class ProjectMergePr(
    val repo: String, val number: Int, val title: String?, val threadId: String?, val headSha: String?,
    val state: String?, val mergeable: Boolean?, val passed: Int?, val failed: Int?, val running: Int?, val total: Int?,
) {
    companion object {
        fun from(o: JsonObject): ProjectMergePr? {
            val repo = o.str("repo") ?: return null
            val n = o.int("number") ?: return null
            val c = o.child("checks")
            return ProjectMergePr(repo, n, o.str("title"), o.str("threadId"), o.str("headSha"), o.str("state"), o.bool("mergeable"),
                c.int("passed"), c.int("failed"), c.int("running"), c.int("total"))
        }
    }
}

/** kind "action" (also the answer of the action routes). type merge|watch; state pending|approved|denied|done|failed|expired. */
data class ProjectActionPayload(
    val actionId: String, val type: String?, val state: String?,
    val mergePrs: List<ProjectMergePr>?, val watchName: String?, val watchPrompt: String?, val watchEvery: String?,
    val merged: List<PrNumber>?, val skipped: List<Skipped>?, val routineId: String?, val error: String?,
) {
    data class PrNumber(val repo: String, val number: Int)
    /** reason: stale | checks | closed. */
    data class Skipped(val repo: String, val number: Int, val reason: String?)

    companion object {
        fun from(o: JsonObject): ProjectActionPayload? {
            val id = o.str("actionId") ?: return null
            val r = o.child("result")
            val w = o.child("watch")
            return ProjectActionPayload(
                id, o.str("type"), o.str("state"),
                o.child("merge")?.let { m -> m.list("prs").mapNotNull(ProjectMergePr::from) },
                w.str("name"), w.str("prompt"), w.str("every"),
                r?.let { x -> x.list("merged").mapNotNull { p -> p.str("repo")?.let { repo -> p.int("number")?.let { PrNumber(repo, it) } } } },
                r?.let { x -> x.list("skipped").mapNotNull { p -> p.str("repo")?.let { repo -> p.int("number")?.let { Skipped(repo, it, p.str("reason")) } } } },
                r.str("routineId"), r.str("error"),
            )
        }
    }
}

data class ProjectWatchPayload(val routineId: String, val runId: String?) {
    companion object {
        fun from(o: JsonObject): ProjectWatchPayload? = o.str("routineId")?.let { ProjectWatchPayload(it, o.str("runId")) }
    }
}

/**
 * A coordinator message with the new kinds. [role] is "user" | "coordinator" ("al" from newer servers);
 * [kind] is text | fanout | synthesis | working | greeting | action | watch, or a later kind (shown as [text]).
 */
data class ProjectGapMessage(
    val id: String, val role: String, val text: String, val createdAt: String, val kind: String?,
    val gap: ProjectMessageGapPayload, val working: ProjectWorkingPayload? = null, val greeting: ProjectGreetingPayload? = null,
    val action: ProjectActionPayload? = null, val watch: ProjectWatchPayload? = null,
) {
    companion object {
        fun from(o: JsonObject): ProjectGapMessage? {
            val id = o.str("id") ?: return null
            val kind = o.child("payload")?.str("kind") ?: o.str("kind")
            val payload = o.child("payload")
            return ProjectGapMessage(
                id, o.str("role") ?: "coordinator", o.str("text") ?: "", o.str("createdAt") ?: "", kind,
                ProjectMessageGapPayload.from(payload),
                working = if (kind == "working") payload?.let(ProjectWorkingPayload::from) else null,
                greeting = if (kind == "greeting") payload?.let(ProjectGreetingPayload::from) else null,
                action = if (kind == "action") payload?.let(ProjectActionPayload::from) else null,
                watch = if (kind == "watch") payload?.let(ProjectWatchPayload::from) else null,
            )
        }
    }
}

/** 202 answer of a batched send. */
data class ProjectBatchAck(val userMessage: ProjectGapMessage, val batchId: String)

/** `GET projects/:id/activity` (oldest first, zero days included). */
data class ProjectActivity(val days: List<Day>) {
    data class Day(val date: String, val count: Int)
}

/** `PUT projects/:id/visibility`: [listed] is false when the push to the cloud list failed. */
data class ProjectVisibilityResult(val visibility: String, val listed: Boolean?)

/** "private" | "org". */
enum class ProjectVisibility(val raw: String) { Private("private"), Org("org") }

/** `GET thread environment`; fields the server cannot establish are null (hide the row). kind: local|cloud|terminal|vendor. */
data class ThreadEnvironment(
    val runsOn: RunsOn?, val skills: List<Skill>?, val memory: Memory?, val connectors: List<Connector>?, val sandboxMode: String?,
) {
    data class RunsOn(val kind: String, val label: String, val computerId: String?, val online: Boolean?)
    data class Skill(val id: String, val name: String)
    data class Memory(val scope: String, val count: Int?)
    data class Connector(val id: String, val name: String, val connected: Boolean)

    companion object {
        fun from(o: JsonObject): ThreadEnvironment {
            val t = o.child("tools")
            return ThreadEnvironment(
                o.child("runsOn")?.let { r -> r.str("kind")?.let { RunsOn(it, r.str("label") ?: it, r.str("computerId"), r.bool("online")) } },
                (t?.get("skills") as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let { s -> s.str("id")?.let { id -> Skill(id, s.str("name") ?: id) } } },
                t.child("memory")?.let { m -> m.str("scope")?.let { Memory(it, m.int("count")) } },
                (t?.get("connectors") as? JsonArray)?.mapNotNull { (it as? JsonObject)?.let { c -> c.str("id")?.let { id -> Connector(id, c.str("name") ?: id, c.bool("connected") ?: false) } } },
                t.child("sandbox").str("mode"),
            )
        }
    }
}

/** One org-list row. source cloud|computer; visibility private|org. */
data class SharedProjectSummary(
    val id: String, val source: String?, val title: String, val description: String?, val instructions: String?,
    val cover: String?, val ownerName: String?, val orgId: String?, val visibility: String?, val updatedAt: String?,
) {
    companion object {
        fun from(o: JsonObject): SharedProjectSummary? {
            val id = o.str("id") ?: o.str("projectId") ?: return null
            return SharedProjectSummary(id, o.str("source"), o.str("title") ?: "", o.str("description"), o.str("instructions"),
                o.str("cover"), o.str("ownerName"), o.str("orgId"), o.str("visibility"), o.str("updatedAt"))
        }
    }
}

/** `{projects, noOrg?}`. */
data class OrgProjectList(val projects: List<SharedProjectSummary>, val noOrg: Boolean)

/** What a computer listing gives to copy from. */
data class ProjectCopySummary(val title: String, val description: String?, val instructions: String?, val cover: String?)

sealed interface ProjectCopyResult {
    /** A new private cloud row owned by the caller (its raw JSON; the owner's rows are snake_case plus `visibility`). */
    data class Cloud(val project: JsonObject) : ProjectCopyResult
    /** Create the copy on the user's own computer from this summary. */
    data class Computer(val summary: ProjectCopySummary) : ProjectCopyResult
}

/** One PR the person approved to merge, with the head SHA they saw. */
data class ActionApproval(val repo: String, val number: Int, val headSha: String)

// MARK: - Transport

private object GapNet {
    suspend fun api(method: String, path: String, body: JsonElement? = null): JsonElement =
        ProjectRuntime.send(method, path, body).unwrap()

    /** cloud-api `/api/v1/account-projects...` (camelCase org summaries, snake_case own rows). */
    suspend fun cloud(method: String, path: String, body: JsonElement? = null): JsonElement {
        val url = (LibraryNet.config.cloudBaseUrl.toString().trimEnd('/') + "/api/v1/account-projects" + path).toHttpUrlOrNull()
            ?: throw ProjectsGapError.Failed(0, "Bad address.")
        val request = ApiCall.request(method, url, if (method == "GET") null else (body?.toString() ?: "{}"))
        val r = when (val x = ApiCall.execute(LibraryNet.okHttp, ApiJson.default, request, JsonElement.serializer())) {
            is ApiResult.Decode -> ApiResult.Ok(JsonNull)
            else -> x
        }
        return r.unwrap()
    }

    private fun ApiResult<JsonElement>.unwrap(): JsonElement =
        if (this is ApiResult.Ok) value else throw ProjectsGapError.from(this)

    fun esc(s: String) = LibraryNet.escape(s)
}

// MARK: - Projects (BotProjectClient additions)

object ProjectGapsClient {
    private fun project(id: String) = "projects/${GapNet.esc(id)}"

    /** Batched send: `POST projects/:id/messages` with `batch: true`; 202 `{userMessage, batchId}`. A `working` message then appears. */
    suspend fun sendBatched(projectId: String, text: String, workdir: String? = null): ProjectBatchAck {
        val o = GapNet.api("POST", "${project(projectId)}/messages", buildJsonObject {
            put("text", text); put("batch", true); put("workdir", workdir)
        }).obj
        val msg = o.child("userMessage")?.let(ProjectGapMessage::from)
        val batchId = o.str("batchId")
        if (msg == null || batchId == null) throw ProjectsGapError.Failed(0, "The server's answer was not understood.")
        return ProjectBatchAck(msg, batchId)
    }

    /** The conversation decoded with the new kinds (unknown kinds keep their text). */
    suspend fun messages(projectId: String): List<ProjectGapMessage> =
        GapNet.api("GET", "${project(projectId)}/messages").let { e ->
            (e.obj?.get("messages") as? JsonArray ?: e.arr).orEmpty().mapNotNull { (it as? JsonObject)?.let(ProjectGapMessage::from) }
        }

    /** `GET .../actions/:actionId`: the card with fresh PR snapshots. */
    suspend fun action(projectId: String, actionId: String): ProjectActionPayload =
        parseAction(GapNet.api("GET", "${project(projectId)}/actions/${GapNet.esc(actionId)}"))

    /** `POST .../approve` (person only). A merge sends the PRs; a watch sends none (`{}`). */
    suspend fun approveAction(projectId: String, actionId: String, prs: List<ActionApproval>? = null): ProjectActionPayload =
        parseAction(GapNet.api("POST", "${project(projectId)}/actions/${GapNet.esc(actionId)}/approve", buildJsonObject {
            if (prs != null) put("prs", buildJsonArray {
                prs.forEach { add(buildJsonObject { put("repo", it.repo); put("number", it.number); put("headSha", it.headSha) }) }
            })
        }))

    /** `POST .../deny` (person only). */
    suspend fun denyAction(projectId: String, actionId: String): ProjectActionPayload =
        parseAction(GapNet.api("POST", "${project(projectId)}/actions/${GapNet.esc(actionId)}/deny", buildJsonObject { }))

    /** `POST projects/:id/merge-requests` (person only): a pending merge card. */
    suspend fun requestMerge(projectId: String, threadIds: List<String>? = null): ProjectGapMessage {
        val e = GapNet.api("POST", "${project(projectId)}/merge-requests", buildJsonObject {
            if (threadIds != null) put("threadIds", buildJsonArray { threadIds.forEach { add(JsonPrimitive(it)) } })
        })
        return e.obj.child("message")?.let(ProjectGapMessage::from) ?: throw ProjectsGapError.Failed(0, "The server's answer was not understood.")
    }

    /** `GET projects/:id/activity?days=` (default 14, max 90). */
    suspend fun activity(projectId: String, days: Int = 14): ProjectActivity {
        val o = GapNet.api("GET", "${project(projectId)}/activity?days=${days.coerceIn(1, 90)}").obj
        return ProjectActivity(o.list("days").mapNotNull { d -> d.str("date")?.let { ProjectActivity.Day(it, d.int("count") ?: 0) } })
    }

    /** `PUT projects/:id/visibility` for a project on the user's computer. */
    suspend fun setVisibility(projectId: String, visibility: ProjectVisibility): ProjectVisibilityResult {
        val o = GapNet.api("PUT", "${project(projectId)}/visibility", buildJsonObject { put("visibility", visibility.raw) }).obj
        return ProjectVisibilityResult(o.str("visibility") ?: visibility.raw, o.bool("listed"))
    }

    // MARK: Threads (ThreadsClient additions)

    private fun thread(id: String) = "threads/${GapNet.esc(id)}"

    /** `POST threads/:id/pull-request`: asks the thread's worker to open a PR (202 `{turnId}`). Throws NoBranch / TurnRunning. */
    suspend fun createPullRequest(threadId: String, draft: Boolean = false): String =
        GapNet.api("POST", "${thread(threadId)}/pull-request", buildJsonObject { put("draft", draft) }).obj.str("turnId")
            ?: throw ProjectsGapError.Failed(0, "The server's answer was not understood.")

    /** `GET threads/:id/environment`. */
    suspend fun environment(threadId: String): ThreadEnvironment =
        ThreadEnvironment.from(GapNet.api("GET", "${thread(threadId)}/environment").obj ?: JsonObject(emptyMap()))

    // MARK: Sharing (AccountProjectsClient additions, cloud-api)

    /** `GET ?scope=org`. No org (200 `noOrg`, or 403/409 `no_org`) gives an empty list with `noOrg` set; 404 an empty list. */
    suspend fun listOrg(): OrgProjectList = try {
        val o = GapNet.cloud("GET", "?scope=org").obj
        OrgProjectList(o.list("projects").mapNotNull(SharedProjectSummary::from), o.bool("noOrg") ?: false)
    } catch (e: ProjectsGapError.Failed) {
        if (e.status == 404) OrgProjectList(emptyList(), false) else throw e
    } catch (e: ProjectsGapError.NoOrg) {
        OrgProjectList(emptyList(), true)
    }

    /** `PUT /:id/visibility` for a cloud-made project (owner only). Throws NoOrg / NotOwner. */
    suspend fun setCloudVisibility(id: String, visibility: ProjectVisibility): SharedProjectSummary =
        summary(GapNet.cloud("PUT", "/${GapNet.esc(id)}/visibility", buildJsonObject { put("visibility", visibility.raw) }))

    /** `PUT /listings/:projectId`: lists a computer-made project (allternit-api normally does this; exposed for completeness). */
    suspend fun upsertListing(
        projectId: String, visibility: ProjectVisibility, title: String,
        description: String? = null, instructions: String? = null, cover: String? = null,
    ): SharedProjectSummary =
        summary(GapNet.cloud("PUT", "/listings/${GapNet.esc(projectId)}", buildJsonObject {
            put("visibility", visibility.raw); put("title", title)
            description?.let { put("description", it) }; instructions?.let { put("instructions", it) }; cover?.let { put("cover", it) }
        }))

    /** `POST /:id/copy`: a cloud row is copied server side (201 `{project}`); a computer listing (200 `{summary}`) is copied by the caller on the user's computer. */
    suspend fun copy(id: String): ProjectCopyResult {
        val o = GapNet.cloud("POST", "/${GapNet.esc(id)}/copy").obj
        o.child("project")?.let { return ProjectCopyResult.Cloud(it) }
        o.child("summary")?.let { s ->
            return ProjectCopyResult.Computer(ProjectCopySummary(s.str("title") ?: "", s.str("description"), s.str("instructions"), s.str("cover")))
        }
        throw ProjectsGapError.Failed(0, "The server's answer was not understood.")
    }

    private fun parseAction(e: JsonElement): ProjectActionPayload =
        e.obj?.let(ProjectActionPayload::from) ?: throw ProjectsGapError.Failed(0, "The server's answer was not understood.")

    private fun summary(e: JsonElement): SharedProjectSummary =
        e.obj?.let(SharedProjectSummary::from) ?: throw ProjectsGapError.Failed(0, "The server's answer was not understood.")
}
