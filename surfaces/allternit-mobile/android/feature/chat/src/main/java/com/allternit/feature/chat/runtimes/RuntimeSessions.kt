package com.allternit.feature.chat.runtimes

import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.feature.chat.ChatBackend
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

/*
 * Runtime sessions client (contract CONTRACT-mcp-runtimes.md section B, allternit-api `/api/v1/runtime-sessions`).
 * A runtime card in a chat is one session: start or resume it, send into it, stop a turn, read its events (long poll or
 * SSE), attach and close the terminal, change its look. Every field is read tolerantly (a new server field never breaks
 * the card), like the registry client. The calls go through [ChatBackend] so they carry the same bearer and base URL.
 */

/** Where a session is hosted: `kind` is chat, bot_thread, project_thread or code. */
data class RuntimeSessionHost(val sessionId: String, val kind: String)

/** Why a card shows Connect instead of a session (contract "Connect state"). */
data class RuntimeConnectAction(val kind: String, val url: String?)

data class RuntimeConnect(val reason: String, val message: String, val action: RuntimeConnectAction?)

data class RuntimeBanner(val version: String?, val model: String?, val plan: String?, val cwd: String?)

/** One runtime session (contract section B "Session"). [state] is idle, live, connect, ... as the server sends it. */
data class RuntimeSession(
    val id: String,
    val runtimeId: String,
    val name: String,
    val host: RuntimeSessionHost?,
    val sessionId: String?,
    val state: String,
    val connect: RuntimeConnect?,
    /** "headless" or "terminal". */
    val driver: String,
    val terminalId: String?,
    val resumable: Boolean,
    val vendorSessionId: String?,
    /** "terminal" or "desktop". */
    val look: String,
    val looks: List<String>,
    val banner: RuntimeBanner?,
    val seq: Long,
    val anchorSeq: Long,
    val createdAt: String?,
    val lastActiveAt: String?,
)

/** One recorded item of a session: kind user, step or text (a port of session-pack.ts items). */
data class RuntimeSessionItem(
    val seq: Long,
    val kind: String,
    val text: String?,
    val tool: String?,
    val arg: String?,
    val result: String?,
    val status: String?,
    val final: Boolean,
)

/** The pane engine's visible rows while a terminal is attached. */
data class RuntimeScreen(val rows: List<String>, val cols: Int, val cursorRow: Int?, val cursorCol: Int?)

/** One events payload (long poll and each SSE message). */
data class RuntimeSessionEvents(
    val seq: Long,
    val state: String,
    val driver: String,
    val items: List<RuntimeSessionItem>,
    val screen: RuntimeScreen?,
)

/** The send response: [userMessageId] is the user's message as stored in the host transcript (null on an older server). */
data class RuntimeSendResult(val userMessageId: String?)

/** A started session; [resumed] is true when the host's session on that runtime was brought back. */
data class RuntimeSessionStart(val session: RuntimeSession, val resumed: Boolean)

class RuntimeSessionsClient(private val backend: ChatBackend) {
    private val okHttp get() = backend.authedHttp
    private val json get() = backend.mcpJson

    /** Long polls wait up to 25 s on the server; this client waits a little longer. */
    private val pollHttp by lazy { okHttp.newBuilder().readTimeout(40, TimeUnit.SECONDS).build() }

    /** SSE stays open; no read timeout. */
    private val streamHttp by lazy { okHttp.newBuilder().readTimeout(0, TimeUnit.MILLISECONDS).build() }

    private fun url(vararg segments: String) = backend.v1("runtime-sessions", *segments)

    /** `POST /runtime-sessions`: start, or bring back the host's session on that runtime. */
    suspend fun start(
        runtimeId: String,
        host: RuntimeSessionHost,
        cwd: String? = null,
        driver: String? = null,
        terminalId: String? = null,
    ): ApiResult<RuntimeSessionStart> {
        val body = buildJsonObject {
            put("runtimeId", runtimeId)
            put("host", buildJsonObject { put("sessionId", host.sessionId); put("kind", host.kind) })
            cwd?.let { put("cwd", it) }
            driver?.let { put("driver", it) }
            terminalId?.let { put("terminalId", it) }
        }.toString()
        return callObj(ApiCall.request("POST", url(), body)) { o ->
            parseSession(o.obj("session"))?.let { RuntimeSessionStart(it, o.bool("resumed") ?: false) }
        }
    }

    /** `GET /runtime-sessions?host=<sessionId>`: every card of a chat, newest first. */
    suspend fun list(hostSessionId: String): ApiResult<List<RuntimeSession>> {
        val u = url().newBuilder().addQueryParameter("host", hostSessionId).build()
        return callObj(ApiCall.request("GET", u, null)) { o -> o.arr("sessions").mapNotNull { parseSession(it as? JsonObject) } }
    }

    /** `GET /runtime-sessions/:id`. */
    suspend fun get(id: String): ApiResult<RuntimeSession> =
        callObj(ApiCall.request("GET", url(id), null)) { o -> parseSession(o.obj("session")) }

    /** `PATCH /runtime-sessions/:id {look}`: "terminal" or "desktop". */
    suspend fun setLook(id: String, look: String): ApiResult<RuntimeSession> =
        callObj(ApiCall.request("PATCH", url(id), buildJsonObject { put("look", look) }.toString())) { o -> parseSession(o.obj("session")) }

    /** `POST /runtime-sessions/:id/send {text}` (202): to the attached terminal, else a headless turn. */
    suspend fun send(id: String, text: String): ApiResult<RuntimeSendResult> =
        when (val r = ApiCall.execute(okHttp, json, ApiCall.request("POST", url(id, "send"), buildJsonObject { put("text", text) }.toString()), JsonObject.serializer())) {
            is ApiResult.Ok -> ApiResult.Ok(RuntimeSendResult(r.value.str("userMessageId")))
            is ApiResult.HttpError -> r
            is ApiResult.Network -> r
            // A 2xx with an empty body (an older server) is still a send; no stored message id then.
            is ApiResult.Decode -> if (r.status in 200..299) ApiResult.Ok(RuntimeSendResult(null)) else r
        }

    /** `POST /runtime-sessions/:id/stop`: stops the turn; the session goes idle, never away. */
    suspend fun stop(id: String): ApiResult<Unit> =
        ApiCall.executeUnit(okHttp, json, ApiCall.request("POST", url(id, "stop"), "{}"))

    /** `POST /runtime-sessions/:id/terminal {cols, rows}` → terminalId: attach (starts the real CLI with resume). */
    suspend fun attachTerminal(id: String, cols: Int, rows: Int): ApiResult<String> =
        callObj(ApiCall.request("POST", url(id, "terminal"), buildJsonObject { put("cols", cols); put("rows", rows) }.toString())) { o -> o.str("terminalId") }

    /** `DELETE /runtime-sessions/:id/terminal`: graceful close; the session stays. */
    suspend fun closeTerminal(id: String): ApiResult<Unit> =
        ApiCall.executeUnit(okHttp, json, ApiCall.request("DELETE", url(id, "terminal"), null))

    /** `GET /runtime-sessions/:id/events?after=<seq>&wait=25`: one long poll. */
    suspend fun events(id: String, after: Long, waitSeconds: Int = 25): ApiResult<RuntimeSessionEvents> {
        val u = url(id, "events").newBuilder().addQueryParameter("after", after.toString()).addQueryParameter("wait", waitSeconds.toString()).build()
        return ApiCall.execute(pollHttp, json, ApiCall.request("GET", u, null), JsonObject.serializer()).map { parseEvents(it) }
    }

    /** `GET /runtime-sessions/:id/stream`: SSE with the same payloads; ends when the connection closes or the collector stops. */
    fun stream(id: String): Flow<RuntimeSessionEvents> = flow {
        val req = ApiCall.request("GET", url(id, "stream"), null, accept = "text/event-stream")
        val call = streamHttp.newCall(req)
        try {
            call.execute().use { resp ->
                if (!resp.isSuccessful) return@use
                val source = resp.body?.source() ?: return@use
                val data = StringBuilder()
                while (!source.exhausted()) {
                    val line = source.readUtf8Line() ?: break
                    when {
                        line.startsWith("data:") -> data.append(line.removePrefix("data:").trimStart())
                        line.isEmpty() && data.isNotEmpty() -> {
                            val payload = runCatching { json.parseToJsonElement(data.toString()) as? JsonObject }.getOrNull()
                            data.clear()
                            if (payload != null) emit(parseEvents(payload))
                        }
                    }
                }
            }
        } finally {
            call.cancel()
        }
    }.flowOn(Dispatchers.IO)

    private suspend fun <T : Any> callObj(request: okhttp3.Request, read: (JsonObject) -> T?): ApiResult<T> =
        when (val r = ApiCall.execute(okHttp, json, request, JsonObject.serializer())) {
            is ApiResult.Ok -> read(r.value)?.let { ApiResult.Ok(it) }
                ?: ApiResult.Decode(200, kotlinx.serialization.SerializationException("runtime-sessions: unexpected body"))
            is ApiResult.HttpError -> r
            is ApiResult.Network -> r
            is ApiResult.Decode -> r
        }

    private fun <A, B> ApiResult<A>.map(f: (A) -> B): ApiResult<B> = when (this) {
        is ApiResult.Ok -> ApiResult.Ok(f(value))
        is ApiResult.HttpError -> this
        is ApiResult.Network -> this
        is ApiResult.Decode -> this
    }

    companion object {
        fun parseSession(o: JsonObject?): RuntimeSession? {
            o ?: return null
            val id = o.str("id") ?: return null
            val host = o.obj("host")?.let { h -> h.str("sessionId")?.let { RuntimeSessionHost(it, h.str("kind") ?: "chat") } }
            val connect = o.obj("connect")?.let { c ->
                RuntimeConnect(
                    reason = c.str("reason") ?: "refused",
                    message = c.str("message").orEmpty(),
                    action = c.obj("action")?.let { RuntimeConnectAction(it.str("kind") ?: "none", it.str("url")) },
                )
            }
            val banner = o.obj("banner")?.let { RuntimeBanner(it.str("version"), it.str("model"), it.str("plan"), it.str("cwd")) }
            return RuntimeSession(
                id = id,
                runtimeId = o.str("runtimeId").orEmpty(),
                name = o.str("name").orEmpty(),
                host = host,
                sessionId = o.str("sessionId"),
                state = o.str("state") ?: "idle",
                connect = connect,
                driver = o.str("driver") ?: "headless",
                terminalId = o.str("terminalId"),
                resumable = o.bool("resumable") ?: false,
                vendorSessionId = o.str("vendorSessionId"),
                look = o.str("look") ?: "terminal",
                looks = o.arr("looks").mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
                banner = banner,
                seq = o.long("seq") ?: 0L,
                anchorSeq = o.long("anchorSeq") ?: 0L,
                createdAt = o.str("createdAt"),
                lastActiveAt = o.str("lastActiveAt"),
            )
        }

        fun parseEvents(o: JsonObject): RuntimeSessionEvents {
            val items = o.arr("items").mapNotNull { e ->
                val i = e as? JsonObject ?: return@mapNotNull null
                RuntimeSessionItem(
                    seq = i.long("seq") ?: 0L,
                    kind = i.str("kind") ?: return@mapNotNull null,
                    text = i.str("text"), tool = i.str("tool"), arg = i.str("arg"), result = i.str("result"), status = i.str("status"),
                    final = i.bool("final") ?: false,
                )
            }
            val screen = o.obj("screen")?.let { s ->
                val cursor = s.arr("cursor")
                RuntimeScreen(
                    rows = s.arr("rows").mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
                    cols = (s["cols"] as? JsonPrimitive)?.intOrNull ?: 0,
                    cursorRow = (cursor.getOrNull(0) as? JsonPrimitive)?.intOrNull,
                    cursorCol = (cursor.getOrNull(1) as? JsonPrimitive)?.intOrNull,
                )
            }
            return RuntimeSessionEvents(o.long("seq") ?: 0L, o.str("state") ?: "idle", o.str("driver") ?: "headless", items, screen)
        }
    }
}

private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull
private fun JsonObject.bool(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull
private fun JsonObject.long(key: String): Long? = (this[key] as? JsonPrimitive)?.contentOrNull?.toLongOrNull()
private fun JsonObject.obj(key: String): JsonObject? = this[key] as? JsonObject
private fun JsonObject.arr(key: String): JsonArray = this[key] as? JsonArray ?: JsonArray(emptyList())
