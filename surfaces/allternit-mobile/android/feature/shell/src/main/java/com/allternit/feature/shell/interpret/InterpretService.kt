package com.allternit.feature.shell.interpret

import com.allternit.core.auth.AllternitAuth
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.*
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.IOException
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** Dedicated hosted transport. Never uses a computer URL, provider key, or raw file link. */
internal class InterpretFailure(val status: Int, val failure: JSONObject) : IOException("${failure.optString("code", "http-$status")}: ${failure.optString("message", "Translation unavailable")}")
internal enum class InterpretUploadRole(val wire: String) { Capture("capture"), Derivative("derivative") }
internal data class InterpretUploadTracking(val sessionId: String, val role: InterpretUploadRole) {
    init { InterpretWire.id(sessionId) }
}
internal class InterpretService(private val owner: String) {
    private suspend fun token(): String {
        fun current() = (AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account?.userId == owner
        check(current()) { "unauthorized: Sign in to Allternit to use translation." }
        val token = withContext(Dispatchers.IO) { AllternitAuth.tokenProvider.bearerToken() } ?: error("unauthorized")
        check(current()) { "unauthorized: Account changed." }; return token
    }
    private fun validatePath(path: String) {
        val parts = path.substringBefore('?').split('/')
        for (i in parts.indices) if (parts[i] in setOf("sessions", "contexts", "turns", "participants", "files", "guests") && i + 1 < parts.size && parts[i + 1] != "uploads") InterpretWire.id(parts[i + 1])
    }
    suspend fun delete(path: String) {
        validatePath(path)
        execute(Request.Builder().url(base + path).header("Authorization", "Bearer ${token()}").delete().build(), 65536)
    }
    suspend fun originalVideo(context: android.content.Context, session: String, source: String): java.io.File {
        InterpretWire.id(session); InterpretWire.id(source)
        val bearer = token()
        val directory = java.io.File(context.cacheDir, "interpret-${owner.hashCode()}").apply { mkdirs() }
        val file = java.io.File.createTempFile("source-", ".video", directory)
        return try { download(Request.Builder().url(base + "interpret/sessions/$session/contexts/$source/content?part=source").header("Authorization", "Bearer $bearer").build(), file); file }
        catch (e: Exception) { file.delete(); throw e }
    }
    private suspend fun download(request: Request, file: java.io.File) = suspendCancellableCoroutine<Unit> { cont ->
        val call = http.newCall(request)
        cont.invokeOnCancellation { call.cancel(); file.delete() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) { file.delete(); if (cont.isActive) cont.resumeWithException(e) }
            override fun onResponse(call: Call, response: Response) {
                try { response.use { r ->
                    require(r.isSuccessful) { "http-${r.code}: Source unavailable" }
                    require(r.body?.contentLength()?.let { it <= 104857600 } != false)
                    r.body!!.byteStream().use { input -> file.outputStream().use { out ->
                        val bytes = ByteArray(65536); var total = 0L
                        while (cont.isActive) { val n = input.read(bytes); if (n < 0) break; total += n; require(total <= 104857600); out.write(bytes, 0, n) }
                    } }
                }; if (cont.isActive) cont.resume(Unit) else file.delete() }
                catch (e: Exception) { file.delete(); if (cont.isActive) cont.resumeWithException(e) }
            }
        })
    }
    private val http = OkHttpClient.Builder().connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(90, TimeUnit.SECONDS).callTimeout(180, TimeUnit.SECONDS)
        .followRedirects(false).retryOnConnectionFailure(false).build()
    fun stream(url: String, listener: WebSocketListener): WebSocket {
        val request = Request.Builder().url(url).build()
        require(url.startsWith("wss://") && request.url.host == "api.allternit.com") { "provider-protocol-error: Invalid stream origin." }
        return http.newWebSocket(request, listener)
    }
    private val base = "https://api.allternit.com/api/v1/"
    suspend fun request(path: String, body: JSONObject? = null, key: String = UUID.randomUUID().toString(), revision: Int? = null, uploadTracking: InterpretUploadTracking? = null): JSONObject {
        validatePath(path)
        val token = token()
        val req = Request.Builder().url(base + path).header("Authorization", "Bearer $token")
        if (body != null) require(body.toString().toByteArray().size <= 65536) { "invalid-request: Request exceeds 64 KiB." }
        if (body != null) req.header("Idempotency-Key", key).post(body.toString().toRequestBody("application/json".toMediaType()))
        revision?.let { req.header("If-Match", it.toString()) }
        uploadTracking?.let { tracking ->
            require(path == "files/uploads" && body != null) { "Interpret tracking is only valid on upload creation." }
            req.header("X-Allternit-Interpret-Session", tracking.sessionId)
            req.header("X-Allternit-Interpret-Role", tracking.role.wire)
        }
        val bytes = execute(req.build(), 1024 * 1024)
        return if (bytes.isEmpty()) JSONObject() else InterpretWire.response(JSONObject(bytes.toString(Charsets.UTF_8)))
    }
    /** Generic call for routes whose bodies are not run through InterpretWire.response (profile, guest, org). */
    private suspend fun send(method: String, path: String, body: JSONObject?, authenticated: Boolean = true, key: String = UUID.randomUUID().toString(), revision: Int? = null): JSONObject {
        validatePath(path)
        val req = Request.Builder().url(base + path)
        if (authenticated) req.header("Authorization", "Bearer ${token()}")
        if (body != null) require(body.toString().toByteArray().size <= 65536) { "invalid-request: Request exceeds 64 KiB." }
        val payload = body?.toString()?.toRequestBody("application/json".toMediaType())
        when (method) {
            "GET" -> req.get()
            "POST" -> req.header("Idempotency-Key", key).post(payload ?: "{}".toRequestBody("application/json".toMediaType()))
            "PUT" -> req.header("Idempotency-Key", key).put(payload ?: "{}".toRequestBody("application/json".toMediaType()))
            else -> error("unsupported method")
        }
        revision?.let { req.header("If-Match", it.toString()) }
        val bytes = execute(req.build(), 1024 * 1024)
        return if (bytes.isEmpty()) JSONObject() else JSONObject(bytes.toString(Charsets.UTF_8))
    }
    private fun org(value: String): String { require(Regex("[A-Za-z0-9_-]{1,64}").matches(value)) { "invalid-request: Invalid organization." }; return value }
    /** Controller only. The secret lives in the url fragment; never log or persist it. */
    suspend fun createGuestInvite(session: String): InterpretGuestInvite {
        InterpretWire.id(session)
        return InterpretGuestInvite.from(send("POST", "interpret/sessions/$session/guest-invites", JSONObject()))
    }
    /** Public route: no Authorization header. Failures surface as InterpretFailure with a guest error code. */
    suspend fun joinAsGuest(join: InterpretGuestJoin): InterpretGuestJoined =
        InterpretGuestJoined.from(send("POST", "interpret/guest/join", join.toJson(), authenticated = false))
    suspend fun revokeGuest(session: String, guest: String) {
        InterpretWire.id(session); InterpretWire.id(guest)
        delete("interpret/sessions/$session/guests/$guest")
    }
    suspend fun getProfile(): InterpretProfile = InterpretProfile.from(send("GET", "interpret/profile", null))
    suspend fun putProfile(profile: InterpretProfile): InterpretProfile = InterpretProfile.from(send("PUT", "interpret/profile", profile.toJson()))
    suspend fun getSetupStatus(org: String): InterpretSetupStatus = InterpretSetupStatus.from(send("GET", "orgs/${org(org)}/interpret/setup-status", null))
    suspend fun inviteStaff(org: String, request: InterpretStaffInviteRequest): JSONObject =
        send("POST", "orgs/${org(org)}/interpret/staff-invites", request.toJson())
    suspend fun content(session: String, context: String, atMs: Long?, pageNumber: Int? = null): ByteArray {
        val token = token()
        InterpretWire.id(session); InterpretWire.id(context)
        val suffix = if (pageNumber != null) "?part=page&pageNumber=$pageNumber" else if (atMs == null) "?part=source" else "?part=frame&atMs=$atMs"
        return execute(Request.Builder().url(base + "interpret/sessions/$session/contexts/$context/content" + suffix)
            .header("Authorization", "Bearer $token").build(), 10485760)
    }
    suspend fun speech(session: String, turn: String): ByteArray {
        InterpretWire.id(session); InterpretWire.id(turn)
        val token = token()
        return execute(Request.Builder().url(base + "interpret/sessions/$session/turns/$turn/audio")
            .header("Authorization", "Bearer $token").build(), 16 * 1024 * 1024)
    }
    suspend fun upload(bytes: ByteArray, mime: String, name: String, tracking: InterpretUploadTracking? = null): String {
        val meta = JSONObject().put("name", name).put("contentType", mime).put("bytes", bytes.size)
        // Purpose headers belong only to this account-authenticated POST, never the signed PUT or completion.
        val start = request("files/uploads", meta, uploadTracking = tracking)
        val put = Request.Builder().url(start.getString("putUrl")).put(bytes.toRequestBody(mime.toMediaType())).build()
        require(put.url.isHttps) { "media-invalid: Insecure upload URL." }
        execute(put, 1024 * 1024)
        val id = start.getString("fileId"); InterpretWire.id(id)
        request("files/$id/complete", meta)
        return id
    }
    private suspend fun execute(request: Request, cap: Int): ByteArray = suspendCancellableCoroutine { cont ->
        val call = http.newCall(request)
        cont.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) { if (cont.isActive) cont.resumeWithException(e) }
            override fun onResponse(call: Call, response: Response) {
                try {
                    val bytes = response.use { r ->
                        val input = r.body?.byteStream() ?: error("Empty service response")
                        val out = java.io.ByteArrayOutputStream()
                        val buffer = ByteArray(8192)
                        while (true) { val n = input.read(buffer); if (n < 0) break; require(out.size() + n <= cap) { "Response too large" }; out.write(buffer, 0, n) }
                        val result = out.toByteArray()
                        if (!r.isSuccessful) {
                            val failure = runCatching { JSONObject(result.toString(Charsets.UTF_8)) }.getOrNull()
                            throw InterpretFailure(r.code, failure ?: JSONObject().put("code", "http-${r.code}").put("message", "Translation unavailable"))
                        }
                        result
                    }
                    if (cont.isActive) cont.resume(bytes)
                } catch (e: Exception) { if (cont.isActive) cont.resumeWithException(e) }
            }
        })
    }
}
