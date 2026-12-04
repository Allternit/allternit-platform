package com.allternit.feature.shell

import com.allternit.core.api.ApiConfig
import com.allternit.feature.shell.SampleWorkspace.a
import com.allternit.feature.shell.SampleWorkspace.o
import okhttp3.HttpUrl
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject

/**
 * The sample workspace's API (Android twin of iOS `SampleURLProtocol` + `SampleWorkspaceAPI`): an OkHttp application
 * interceptor, installed as `ApiClients.debugInterceptor` by [SampleWorkspace.activate]. It answers the app's own API hosts
 * (`ApiConfig` api and cloud origins) with [SampleWorkspace] data and never reaches the network; every other host (Clerk,
 * pack sprites, third parties) passes through. Reads cover the Bots, Projects, Artifacts, Automation Tasks and Computers
 * pages; a write is accepted with `{}` and not stored; an unknown read is a 404 `{"error":"not_found"}`, as on iOS.
 */
internal object SampleWorkspaceApi : Interceptor {
    private val hosts: Set<String> by lazy { ApiConfig().let { setOf(it.apiBaseUrl.host, it.cloudBaseUrl.host) } }

    override fun intercept(chain: Interceptor.Chain): Response {
        val req = chain.request()
        if (!SampleWorkspace.enabled || req.url.host !in hosts) return chain.proceed(req)
        val body = req.body?.let { b -> Buffer().also { b.writeTo(it) }.readUtf8() }
        val (status, json) = answer(req.method, req.url, body)
        return Response.Builder().request(req).protocol(Protocol.HTTP_1_1).code(status).message(if (status == 200) "OK" else "Not Found")
            .header("Content-Type", "application/json").body(json.toResponseBody("application/json".toMediaType())).build()
    }

    private fun answer(rawMethod: String, url: HttpUrl, body: String?): Pair<Int, String> {
        val method = rawMethod.uppercase()
        val path = url.encodedPath.let { if (it.length > 1 && it.endsWith("/")) it.dropLast(1) else it }
        // Cloud relay: the envelope's inner call IS the request (the relay's response is the runtime's response).
        if (method == "POST" && path.startsWith("/api/v1/runtime-devices/") && path.endsWith("/proxy") && body != null) {
            val env = runCatching { JSONObject(body) }.getOrNull()
            val inner = env?.optString("path").orEmpty()
            if (inner.isNotEmpty()) {
                val innerUrl = url.newBuilder().encodedPath("/" + inner.trimStart('/').substringBefore('?')).query(inner.substringAfter('?', "").ifEmpty { null }).build()
                return answer(env!!.optString("method", "GET"), innerUrl, env.optString("body").ifEmpty { null })
            }
        }
        val (ns, route) = split(path)
        val parts = route.split('/').filter { it.isNotEmpty() }.map { java.net.URLDecoder.decode(it, "UTF-8") }
        if (method != "GET") return 200 to "{}"
        val value = read(ns, parts, url) ?: return 404 to """{"error":"not_found"}"""
        return 200 to value.toString()
    }

    private fun split(path: String): Pair<String, String> {
        for ((prefix, ns) in listOf("/api/v1/" to "v1", "/api/v2/" to "v2", "/v1/" to "gizzi")) if (path.startsWith(prefix)) return ns to path.removePrefix(prefix)
        return "other" to path
    }

    private fun read(ns: String, p: List<String>, url: HttpUrl): Any? {
        if (ns == "v2") return readV2(p, url)
        if (ns != "v1") return null
        val q = { k: String -> url.queryParameter(k) }
        return when {
            p == listOf("agents") -> SampleWorkspace.agents().let { o("agents" to it, "total" to it.length()) }
            p.size == 2 && p[0] == "agents" -> (0 until SampleWorkspace.agents().length()).map { SampleWorkspace.agents().getJSONObject(it) }.firstOrNull { it.getString("id") == p[1] }?.let { o("agent" to it) }
            p == listOf("agent-templates") -> o("templates" to a())
            p == listOf("agent-sessions") -> o("sessions" to a(), "count" to 0)
            p.size == 3 && p[0] == "agent-sessions" && p[2] == "messages" -> a()
            p == listOf("cowork", "sessions") -> o("sessions" to a())
            p == listOf("bot-projects") -> o("projects" to SampleWorkspace.botProjects())
            p == listOf("bot-groups") -> a(SampleWorkspace.launchRoom())
            p.size == 3 && p[0] == "projects" && p[2] == "messages" -> SampleWorkspace.projectMessages(p[1])?.let { o("messages" to it) }
            p == listOf("threads") -> o("threads" to a(SampleWorkspace.threads().filter { t ->
                (q("projectId")?.let { t.opt("projectId") == it } ?: true) && (q("botId")?.let { t.opt("botId") == it } ?: true)
            }))
            p.size == 2 && p[0] == "threads" -> SampleWorkspace.threads().firstOrNull { it.getString("id") == p[1] }?.let { o("thread" to it) }
            p.size == 3 && p[0] == "threads" && p[2] == "events" -> o("events" to a(), "cursor" to null)
            p == listOf("artifacts") -> o("artifacts" to if (q("scope") == "shared") a() else SampleWorkspace.artifacts())
            p == listOf("automation", "goals") -> SampleWorkspace.goals()
            p == listOf("automation", "routines") -> SampleWorkspace.routines()
            p == listOf("automation", "loops") -> SampleWorkspace.loops()
            p == listOf("gateway", "execution-bindings") -> o("bindings" to a())
            p == listOf("inbox") -> o("needsYou" to a())
            p == listOf("cowork", "projects") -> o("projects" to a(SampleWorkspace.coworkProjects()))
            p.size == 4 && p[0] == "cowork" && p[1] == "projects" && p[3] == "files" -> o("files" to a())
            p.size == 3 && p[0] == "cowork" && p[1] == "projects" -> SampleWorkspace.coworkProjects().firstOrNull { it.getString("id") == p[2] }?.let { o("project" to it) }
            p == listOf("memory", "v2", "observations") -> o("observations" to a())
            p == listOf("memory", "v2", "facts") -> o("facts" to a())
            p == listOf("me") -> o("user" to SampleWorkspace.me())
            p == listOf("workspaces") -> o("workspaces" to SampleWorkspace.workspaces())
            p == listOf("models") -> SampleWorkspace.models()
            p == listOf("runtime-devices") -> o("runtimes" to SampleWorkspace.runtimeDevices())
            p == listOf("runtime-presence") -> a(o("runtimeId" to SampleWorkspace.RUNTIME_ID, "online" to true, "lastSeen" to java.time.Instant.now().toString()))
            p == listOf("gizzi-instances") -> o("instances" to a())
            p == listOf("files", "list") -> o("path" to (q("path") ?: ""), "entries" to a())
            p == listOf("skills", "catalog", "installed") -> o("skills" to a())
            p == listOf("connectors") -> SampleWorkspace.connectors().let { o("connectors" to it, "total" to it.length()) }
            else -> null
        }
    }

    private fun readV2(p: List<String>, url: HttpUrl): Any? = when {
        p == listOf("artifacts") ->
            if (url.queryParameter("scope") == "shared") o("items" to a(), "next_cursor" to null)
            else {
                val kind = url.queryParameter("kind").orEmpty()
                val search = url.queryParameter("q").orEmpty().trim().lowercase()
                o("items" to a(SampleWorkspace.artifactsV2(withBody = false).filter {
                    (kind.isEmpty() || it.getString("kind") == kind) && (search.isEmpty() || it.getString("title").lowercase().contains(search))
                }), "next_cursor" to null)
            }
        p.size == 2 && p[0] == "artifacts" -> SampleWorkspace.artifactsV2(withBody = true).firstOrNull { it.getString("id") == p[1] }
        p.size == 3 && p[0] == "artifacts" && p[2] == "comments" -> o("comments" to a())
        else -> null
    }
}
