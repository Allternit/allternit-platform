package com.allternit.core.rfb

import android.content.Context
import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiClients
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrl
import java.io.IOException
import java.net.URLEncoder
import java.util.UUID

/** One computer from `GET /api/v1/computers` (iOS ComputerRecord). */
data class ComputerRecord(
    val id: String,
    val kind: String,
    val status: String,
    val name: String,
    val botId: String?,
    val host: String?,
    val provider: String = "",
    /** The provider's own id for it. A bot's desktop names the computer by this one. */
    val nativeId: String? = null,
    val os: String? = null,
    val cpuCores: Int? = null,
    val memoryMb: Int? = null,
    val diskMb: Int? = null,
    /** Seconds without use before it sleeps; null = never. */
    val idleTimeoutSecs: Long? = null,
    val lastActivityAt: String? = null,
) {
    val isRunning: Boolean get() = status == "running"
    val kindLabel: String get() = when (kind) {
        "local" -> "This network"
        "byo_vps" -> "Your server"
        "managed" -> "Cloud"
        else -> kind.replaceFirstChar { it.uppercase() }
    }
}

/** A saved copy of a computer (`GET computers/:id/snapshots`). */
data class ComputerCopy(val id: String, val createdAt: String)

/** Who holds a computer's control lease (iOS ComputerControlHolder). */
data class ComputerControlHolder(val kind: String, val id: String, val label: String?, val deviceId: String?) {
    val displayLabel: String get() = label?.takeIf { it.isNotEmpty() } ?: when (kind) {
        "agent" -> "An agent"
        "session" -> "A session"
        "bot" -> "A bot"
        else -> "Someone"
    }
}

/** Who drives, and since when: [acquiredAt] tells this lease from a later one held by the same device. */
data class ComputerLease(val holder: ComputerControlHolder, val acquiredAt: String?)

/** `GET computers/:id/control`. The flags say this server can renew or release one exact lease (iOS ComputerControlState). */
data class ComputerControl(
    val lease: ComputerLease?, val guardedRenewal: Boolean, val guardedRelease: Boolean,
    /** When [lease] is on a Mac's own computer: what its mirror row says (stream contract section 10a). */
    val mirror: ComputerControl? = null,
)

/** `ws` of `GET computers/:id/status`. [stream] (H.264) is there only when that Mac can send it now. */
internal data class ComputerView(
    val stream: String?,
    /** Why a Mac that could offer [stream] doesn't: `turned_off` or `permission_needed`. Not shown yet. */
    val streamOff: String?,
) {
    fun offersStream(id: String): Boolean = id.isNotEmpty() && stream == path(id, "stream")

    companion object {
        /** [kind]: `vnc` or `stream`. */
        fun path(id: String, kind: String) = "/ws/computers/${ComputersApi.esc(id)}/$kind"
    }
}

/**
 * The `/api/v1/computers` calls behind the screen viewer (iOS BotModeClient computer methods). `on` is where a call goes: the
 * API origin, which passes it to the account's default computer, or the computer an open screen is pinned to.
 */
object ComputersApi {
    private val config = ApiConfig()
    private val okHttp by lazy { ApiClients.okHttp(bearer = AllternitAuth.tokenProvider) }

    sealed interface Result<out T> {
        data class Ok<T>(val value: T) : Result<T>
        /** [code] is the server's error code (`ask_required` when the owner has to allow control first). */
        data class Failed(val message: String, val code: String? = null, /** The HTTP status; null when no answer came back. */ val status: Int? = null) : Result<Nothing>
    }

    /** A stable per-install id for the lease holder (iOS `allternit-bot-mode-device-id`). */
    fun deviceId(context: Context): String {
        val prefs = context.applicationContext.getSharedPreferences("allternit_shell", Context.MODE_PRIVATE)
        prefs.getString(KEY_DEVICE, null)?.let { return it }
        return UUID.randomUUID().toString().also { prefs.edit().putString(KEY_DEVICE, it).apply() }
    }

    suspend fun list(botId: String? = null, on: ComputerRoute = Origin): Result<List<ComputerRecord>> =
        call(on, "GET", if (botId != null) "computers?bot_id=${esc(botId)}" else "computers") { j ->
            val o = j as? JsonObject
            val rows = (o?.get("computers") ?: j) as? kotlinx.serialization.json.JsonArray
            rows.orEmpty().mapNotNull { el ->
                val c = el as? JsonObject ?: return@mapNotNull null
                ComputerRecord(c.s("id") ?: return@mapNotNull null, c.s("kind") ?: "managed", c.s("status") ?: "unknown",
                    c.s("name") ?: "Computer", c.s("bot_id"), c.s("host"), c.s("provider").orEmpty(), c.s("native_id"), c.s("os"),
                    c.s("cpu_cores")?.toIntOrNull(), c.s("memory_mb")?.toIntOrNull(), c.s("disk_mb")?.toIntOrNull(), c.s("idle_timeout_secs")?.toLongOrNull(), c.s("last_activity_at"))
            }
        }

    /** `PATCH computers/:id`: sleep after [secs] without use (60 to 86400), or never when null. */
    suspend fun setIdleTimeout(id: String, secs: Long?): Result<Unit> =
        call(Origin, "PATCH", "computers/${esc(id)}", buildJsonObject { put("idle_timeout_secs", secs) }.toString()) { }

    /** The computer's saved copies, newest first. An answer without a list is a failure, never "no copies". */
    suspend fun copies(id: String): Result<List<ComputerCopy>> {
        val r = call(Origin, "GET", "computers/${esc(id)}/snapshots") { j ->
            ((j as? JsonObject)?.get("snapshots") as? kotlinx.serialization.json.JsonArray)?.mapNotNull { el ->
                val c = el as? JsonObject ?: return@mapNotNull null
                ComputerCopy(c.s("id") ?: return@mapNotNull null, c.s("created_at").orEmpty())
            }
        }
        return when (r) {
            is Result.Ok -> r.value?.let { rows -> Result.Ok(rows.sortedByDescending { it.createdAt }) } ?: Result.Failed("Couldn't load this computer's copies.", status = 502)
            is Result.Failed -> r
        }
    }

    /** `POST computers/:id/snapshots`: saves a copy of the disk. Sent once. */
    suspend fun makeCopy(id: String): Result<Unit> = call(Origin, "POST", "computers/${esc(id)}/snapshots", "{\"stateful\":false}") { }

    /** `POST computers/:id/snapshots/:copy/restore`: the disk goes back to that copy and everything newer is lost. Sent once. */
    suspend fun goBackTo(id: String, copyId: String): Result<Unit> =
        call(Origin, "POST", "computers/${esc(id)}/snapshots/${esc(copyId)}/restore", "{}") { }

    suspend fun start(id: String, on: ComputerRoute = Origin): Result<Unit> = call(on, "POST", "computers/${esc(id)}/start", "{}") { }

    /**
     * The computer's own event history, newest last: `GET computers/:id/events?limit=N`. Only lines that carry readable text
     * (`message`, `summary` or `title`) are kept. The route reads the guest's event log, so while a computer is still booting it
     * may answer with an error or nothing: callers treat Failed and an empty list the same way (show no lines).
     */
    suspend fun events(id: String, limit: Int = 8, on: ComputerRoute = Origin): Result<List<String>> = call(on, "GET", "computers/${esc(id)}/events?limit=$limit") { j ->
        val arr = ((j as? JsonObject)?.get("events") ?: j) as? kotlinx.serialization.json.JsonArray
        arr.orEmpty().mapNotNull { el ->
            val o = el as? JsonObject ?: return@mapNotNull null
            (o.s("message") ?: o.s("summary") ?: o.s("title"))?.trim()?.takeIf { it.isNotEmpty() }
        }
    }

    /**
     * Starts a computer and waits for it, reporting only what the server says: [onPhase] gets "Starting" at once and "Running" when
     * `GET computers` lists it running; [onLines] gets the event history's readable lines on every poll (none = nothing to show).
     * Failed when the start call fails, the status turns error, or [BOOT_TIMEOUT_MS] passes first.
     */
    suspend fun boot(id: String, onPhase: (String) -> Unit, onLines: (List<String>) -> Unit, on: ComputerRoute = Origin): Result<Unit> {
        onPhase("Starting")
        (start(id, on) as? Result.Failed)?.let { return it }
        val deadline = System.currentTimeMillis() + BOOT_TIMEOUT_MS
        while (true) {
            (events(id, on = on) as? Result.Ok)?.let { onLines(it.value) }
            val status = ((list(on = on) as? Result.Ok)?.value?.firstOrNull { it.id == id })?.status?.lowercase()
            if (status == "running" || status == "online" || status == "ready") { onPhase("Running"); return Result.Ok(Unit) }
            if (status == "error" || status == "failed") return Result.Failed("This computer couldn't start. Try again.")
            if (System.currentTimeMillis() > deadline) return Result.Failed("This is taking longer than expected. Try again.")
            kotlinx.coroutines.delay(BOOT_POLL_MS)
        }
    }

    private const val BOOT_POLL_MS = 3_000L
    private const val BOOT_TIMEOUT_MS = 180_000L

    /** What this computer's screen offers: `ws` of `GET computers/:id/status`. */
    internal suspend fun view(id: String, on: ComputerRoute): Result<ComputerView> = call(on, "GET", "computers/${esc(id)}/status") { j ->
        val ws = (j as? JsonObject)?.get("ws") as? JsonObject
        ComputerView(ws?.s("stream"), ws?.s("streamOff"))
    }

    /**
     * The own computer of the paired machine [nativeId], reached on its own runtime (stream contract section 10a). The account's
     * console list (cloud) names that runtime. Null: not found, or it didn't answer.
     */
    internal suspend fun ownComputer(context: Context, nativeId: String, relay: ScreenRelay): ComputerScreenSource? {
        val url = config.cloudBaseUrl.newBuilder().addPathSegments("api/v1/computers/console").build()
        val body = (ApiCall.execute(okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonElement.serializer()) as? ApiResult.Ok)?.value
        val rows = ((body as? JsonObject)?.get("computers") ?: body) as? kotlinx.serialization.json.JsonArray
        val row = rows.orEmpty().filterIsInstance<JsonObject>().firstOrNull { r ->
            r.s("id") == nativeId || r.s("pairedId") == nativeId ||
                (r["aliases"] as? kotlinx.serialization.json.JsonArray).orEmpty().any { (it as? JsonPrimitive)?.contentOrNull == nativeId }
        }
        val runtimeId = row?.s("runtimeId")?.takeIf { it.isNotEmpty() } ?: return null
        val there = object : ComputerRoute {
            override suspend fun send(method: String, path: String, body: String?, headers: Map<String, String>) =
                relay.call(runtimeId, method, "/api/v1/$path", body, headers)
        }
        // Rows left by an earlier install were registered longer ago.
        val host = (list(on = there) as? Result.Ok)?.value
            ?.filter { it.kind == "local" && it.provider == "host" && it.isRunning }
            ?.maxByOrNull { it.lastActivityAt.orEmpty() } ?: return null
        return ComputerScreenSource(context, host.id, relay, runtimeId)
    }

    /** [control] of the screen on [main], with [also]'s when the same Mac has a second id. Either one unread fails it. */
    internal suspend fun controlBoth(main: ComputerScreenSource, also: ComputerScreenSource?): Result<ComputerControl> {
        val first = control(main.computerId, main)
        if (also == null || first !is Result.Ok) return first
        return when (val second = control(also.computerId, also)) {
            is Result.Ok -> Result.Ok(first.value.copy(mirror = second.value))
            is Result.Failed -> second
        }
    }

    /**
     * Takes [main], then [also]. If the second is refused the first is given back. Null: taken. Else who refused and why.
     */
    internal suspend fun takeBoth(context: Context, main: ComputerScreenSource, also: ComputerScreenSource?): Pair<ComputerScreenSource, Result.Failed>? {
        (take(context, main.computerId, main) as? Result.Failed)?.let { return main to it }
        if (also == null) return null
        val refused = take(context, also.computerId, also) as? Result.Failed ?: return null
        val said = (control(main.computerId, main) as? Result.Ok)?.value
        val acquired = said?.takeIf { it.guardedRelease }?.lease?.takeIf { it.holder.deviceId == deviceId(context) }?.acquiredAt
        release(context, main.computerId, acquired, main)
        return also to refused
    }

    /** Who drives now; a null lease when nobody does. */
    suspend fun control(id: String, on: ComputerRoute): Result<ComputerControl> = call(on, "GET", "computers/${esc(id)}/control") { j ->
        val o = j as? JsonObject
        val control = o?.get("control") as? JsonObject
        val lease = (control?.get("holder") as? JsonObject)?.let {
            ComputerLease(
                ComputerControlHolder(it.s("kind").orEmpty(), it.s("id").orEmpty(), it.s("label"), it.s("device_id")),
                control.s("acquired_at"),
            )
        }
        ComputerControl(lease, guardedRenewal = o?.s("guarded_renewal") == "true", guardedRelease = o?.s("guarded_release") == "true")
    }

    /** Which device is asking: the control lease is held by a device, not just a person. */
    internal fun deviceHeaders(context: Context) = mapOf(
        "x-allternit-device-id" to deviceId(context),
        "x-allternit-device-platform" to "android",
    )

    suspend fun take(context: Context, id: String, on: ComputerRoute): Result<Unit> =
        call(on, "POST", "computers/${esc(id)}/control/take", "{}", headers = deviceHeaders(context)) { }

    /** Keeps the lease taken at [acquiredAt] alive. The server refuses when control has changed since. */
    suspend fun renew(context: Context, id: String, acquiredAt: String, on: ComputerRoute): Result<Unit> =
        call(on, "POST", "computers/${esc(id)}/control/take?renew=${esc(acquiredAt)}", "{}", headers = deviceHeaders(context)) { }

    /** With [acquiredAt] only that lease ends, so a late release can't end control taken since on another device. */
    suspend fun release(context: Context, id: String, acquiredAt: String?, on: ComputerRoute): Result<Unit> {
        val query = acquiredAt?.let { "?acquired_at=${esc(it)}" }.orEmpty()
        return call(on, "POST", "computers/${esc(id)}/control/release$query", "{}", headers = deviceHeaders(context)) { }
    }

    /** The consent grant the computer runs on now (`GET computers/:id/session` `grant.id`), or null (none, or no such route yet). */
    suspend fun activeGrantId(id: String, on: ComputerRoute): String? =
        (call(on, "GET", "computers/${esc(id)}/session") { j -> ((j as? JsonObject)?.get("grant") as? JsonObject)?.s("id") } as? Result.Ok)?.value

    /** `POST computers/:id/control/grants/:gid/stop`: revokes the grant and releases the lease (owner or grantee). */
    suspend fun stopGrant(id: String, grantId: String, on: ComputerRoute): Result<Unit> =
        call(on, "POST", "computers/${esc(id)}/control/grants/${esc(grantId)}/stop", "{}") { }

    fun esc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    private object Origin : ComputerRoute {
        override suspend fun send(method: String, path: String, body: String?, headers: Map<String, String>): ScreenAnswer {
            val url = (config.apiBaseUrl.toString().trimEnd('/') + "/" + path)
            val base = ApiCall.request(method, url.toHttpUrl(), body)
            val request = base.newBuilder().apply { headers.forEach { (k, v) -> header(k, v) } }.build()
            return when (val r = ApiCall.execute(if (method == "POST" && path.contains("/snapshots")) okHttp.newBuilder().retryOnConnectionFailure(false).build() else okHttp, ApiJson.default, request, JsonElement.serializer())) {
                is ApiResult.Ok -> ScreenAnswer.Ok(r.value)
                is ApiResult.Decode -> ScreenAnswer.Ok(kotlinx.serialization.json.JsonNull)
                is ApiResult.HttpError -> ScreenAnswer.Refused(r.status, r.code, r.message)
                is ApiResult.Network -> throw IOException("You're offline. Check your connection and try again.")
            }
        }
    }

    private suspend fun <T> call(
        on: ComputerRoute,
        method: String,
        path: String,
        body: String? = null,
        headers: Map<String, String> = emptyMap(),
        map: (JsonElement) -> T,
    ): Result<T> {
        val answer = try { on.send(method, path, body, headers) } catch (e: IOException) {
            return Result.Failed(e.message ?: "Couldn't reach this computer. Try again.")
        }
        return when (val r = answer) {
            is ScreenAnswer.Ok -> Result.Ok(map(r.body))
            is ScreenAnswer.Refused -> Result.Failed(
                when {
                    r.status == 403 && r.code == "ask_required" -> "Ask the owner to let you control this computer."
                    r.status == 403 && r.code == "forbidden" -> "You don't have the rights to control this computer."
                    else -> when (r.status) {
                        401, 403 -> "Sign in again to use this computer."
                        404 -> "This computer is gone. It may have been removed on another device."
                        502, 503, 504 -> "This computer isn't responding."
                        else -> r.message?.takeIf { it.isNotBlank() } ?: "Couldn't reach this computer. Try again."
                    }
                },
                r.code,
                r.status,
            )
        }
    }

    private fun JsonObject.s(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private const val KEY_DEVICE = "allternit-bot-mode-device-id"
}

/** One connection to the screen: [video] is H.264, else RFB. Compared by identity: a new one means a new socket. */
private class ScreenRoute(val video: Boolean, val wantsControl: Boolean, val source: ComputerScreenSource)

/**
 * A computer's live screen (iOS ComputerDriveView): the control bar (who drives, Take control /
 * Release), Start when it is off, the H.264 or VNC canvas with a read-only or full token, a lease poll every
 * 5 s that reconnects when control moves, and a full-screen view.
 */
@Composable
fun ComputerDriveScreen(
    computer: ComputerRecord,
    /** Reaches the computer the screen is on. */
    relay: ScreenRelay,
    backTitle: String,
    onBack: () -> Unit,
    /** Take control answered 403 `ask_required` (Control contract): the caller opens its Ask sheet, which asks
     *  on the given route: the computer that refused is the one that has to be asked. Null shows the message. */
    onAskToControl: ((ComputerRecord, ComputerRoute) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val myDevice = remember { ComputersApi.deviceId(context) }
    var running by remember { mutableStateOf(computer.isRunning) }
    var control by remember { mutableStateOf<ComputerControl?>(null) }
    // The Mac's own holder, or the mirror's when the Mac itself has none.
    val lease = control?.lease ?: control?.mirror?.lease
    val holder = lease?.holder
    var route by remember { mutableStateOf<ScreenRoute?>(null) }
    val source = remember(computer.id) { ComputerScreenSource(context.applicationContext, computer.id, relay) }
    /** The Mac's own computer, when [computer] is its mirror row and it sends live video (contract section 10a). */
    var mac by remember(computer.id) { mutableStateOf<ComputerScreenSource?>(null) }
    /** Live video from the Mac's own computer was given up. Not tried again in this viewing. */
    var macGone by remember(computer.id) { mutableStateOf(false) }
    // Asked once, by the first connect. No answer in time leaves the mirror row, silently.
    val macSearch = remember(computer.id) {
        scope.async(start = CoroutineStart.LAZY) {
            val nativeId = computer.nativeId?.takeIf { computer.provider == "fabric" } ?: return@async null
            try {
                withTimeoutOrNull(MAC_WAIT_MS) { ComputersApi.ownComputer(context.applicationContext, nativeId, relay) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                null
            }
        }
    }
    /** Why there is no screen. */
    var error by remember { mutableStateOf<String?>(null) }
    /** What went wrong with control. The screen keeps showing, and connecting again doesn't clear it. */
    var notice by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var fullScreen by remember { mutableStateOf(false) }
    var keyboard by remember { mutableStateOf(false) }
    /** What the screen's own token allows: true drives, false watches, null isn't known yet. */
    var access by remember { mutableStateOf<Boolean?>(null) }
    /** The screen shows a picture now. A dead screen must not keep control alive. */
    var live by remember { mutableStateOf(false) }
    /** [control] is what the computer last said, not a guess after calls that failed. */
    var leaseKnown by remember { mutableStateOf(false) }
    /** Counts [connect]s: an answer from before the latest one is dropped. */
    var turn by remember { mutableStateOf(0) }
    fun mineOne(lease: ComputerLease?) = lease?.holder?.let { it.kind == "user" && it.deviceId == myDevice } == true
    /** This device holds the lease, on both ids when the Mac has two. */
    fun mine(said: ComputerControl?) = said != null && mineOne(said.lease) && said.mirror.let { it == null || mineOne(it.lease) }
    fun mineAny(said: ComputerControl?) = mineOne(said?.lease) || mineOne(said?.mirror?.lease)
    val holdsLease = mine(control)
    // "You're driving" needs both: the lease, and a screen that takes input from this device.
    val holdsControl = holdsLease && leaseKnown && access == true
    fun holdsControlNow() = mine(control) && leaseKnown && access == true
    // The token is on its way: the lease can be released, but nothing says this device drives yet.
    val settling = holdsLease && leaseKnown && access == null && route != null
    var ending by remember { mutableStateOf(false) }

    suspend fun connect(refreshLease: Boolean = true) {
        if (!running) return
        turn += 1
        val current = turn
        error = null
        var refresh = refreshLease
        var offered: ComputersApi.Result<ComputerView>? = null
        val found = if (macGone) null else macSearch.await()
        if (turn != current) return
        if (found != null) {
            val said = ComputersApi.view(found.computerId, found)
            if (turn != current) return
            if (!found.rfbOnly && (said as? ComputersApi.Result.Ok)?.value?.offersStream(found.computerId) == true) {
                offered = said
                if (mac == null) refresh = true
                mac = found
            } else {
                macGone = true
                if (mac != null) {
                    // The mirror's lease carries the control from here; let go of the Mac's own.
                    val old = control?.takeIf { mineOne(it.lease) }
                    mac = null
                    control = null
                    refresh = true
                    if (old != null) withTimeoutOrNull(5_000L) {
                        ComputersApi.release(context, found.computerId, old.lease?.acquiredAt?.takeIf { old.guardedRelease }, found)
                    }
                    if (turn != current) return
                }
            }
        }
        if (refresh) {
            val said = ComputersApi.controlBoth(mac ?: source, source.takeIf { mac != null }) as? ComputersApi.Result.Ok
            if (turn != current) return
            leaseKnown = said != null
            if (said != null) control = said.value
        }
        val screen = mac ?: source
        val asked = offered ?: ComputersApi.view(screen.computerId, screen)
        if (turn != current) return
        val holds = leaseKnown && mine(control)
        access = if (holds) null else false
        val view = when (asked) {
            is ComputersApi.Result.Ok -> asked.value
            is ComputersApi.Result.Failed -> { route = null; error = asked.message; return }
        }
        val video = !screen.rfbOnly && view.offersStream(screen.computerId)
        // H.264 was here and is gone: that is the one change allowed.
        if (!video && route?.video == true) screen.rfbOnly = true
        route = ScreenRoute(video, wantsControl = holds, source = screen)
    }

    listOfNotNull(source, mac).forEach { s ->
        s.restart = { scope.launch { connect() } }
        s.onAccess = { controls ->
            val asker = route
            scope.launch { if (route === asker) access = controls }
        }
    }

    var bootPhase by remember { mutableStateOf("Starting") }
    var bootLines by remember { mutableStateOf<List<String>>(emptyList()) }
    var bootFailure by remember { mutableStateOf<String?>(null) }
    fun startBoot() {
        busy = true
        bootFailure = null
        bootLines = emptyList()
        scope.launch {
            when (val r = ComputersApi.boot(computer.id, { bootPhase = it }, { bootLines = it }, on = source)) {
                is ComputersApi.Result.Ok -> { running = true; busy = false; connect() }
                is ComputersApi.Result.Failed -> { bootFailure = r.message; busy = false }
            }
        }
    }

    /** Lets go of the lease this screen knows, not of a later one. The message when that didn't work. */
    suspend fun release(): String? {
        val own = mac
        val halves = listOfNotNull((own ?: source) to control, control?.mirror?.let { source to it })
        var problem: String? = null
        for ((seat, said) in halves) {
            // With two ids, one may already be someone else's: leave that one alone.
            if (own != null && !mineOne(said?.lease)) continue
            val acquired = said?.takeIf { it.guardedRelease }?.lease?.acquiredAt
            val failed = ComputersApi.release(context, seat.computerId, acquired, seat) as? ComputersApi.Result.Failed
            problem = problem ?: failed?.message
        }
        return problem
    }

    /**
     * End (session bar): stops the consent grant this session runs on, if any (`POST control/grants/:gid/stop`, Control
     * contract), then hands the lease back. The screen stays open, view only. A server without grants answers 404: fine.
     */
    fun endSession() {
        if (ending) return
        ending = true
        scope.launch {
            for (seat in listOfNotNull(mac, source)) {
                ComputersApi.activeGrantId(seat.computerId, seat)?.let { ComputersApi.stopGrant(seat.computerId, it, seat) }
            }
            notice = null
            val failed = release()
            keyboard = false
            fullScreen = false
            connect()
            if (failed != null && mineAny(control)) notice = failed
            ending = false
        }
    }

    LaunchedEffect(computer.id) { connect() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(computer.id, running) {
        var misses = 0
        /** The lease renewed last, and when. One this loop hasn't renewed yet may be close to its end. */
        var renewed: String? = null
        var renewedAt = 0L
        while (running) {
            delay(5_000)
            if (busy || ending || !macSearch.isCompleted) continue
            val asked = turn
            val own = mac
            val r = withTimeoutOrNull(10_000L) {
                ComputersApi.controlBoth(own ?: source, source.takeIf { own != null }) as? ComputersApi.Result.Ok
            }
            // Control or the screen changed while this was on its way: the answer may be from before.
            if (busy || ending || turn != asked) continue
            if (r == null) {
                // One lost answer is no news. After two, stop claiming control until the computer confirms it.
                misses += 1
                if (misses >= 2) leaseKnown = false
                continue
            }
            misses = 0
            val regained = !leaseKnown
            leaseKnown = true
            val drove = mine(control)
            val moved = r.value.lease != control?.lease || r.value.mirror?.lease != control?.mirror?.lease
            control = r.value
            val holds = mine(r.value)
            // Both leases go together: with one lost, the other is let go.
            if (drove && !holds && mac != null) withTimeoutOrNull(10_000L) { release() }
            if (moved || (regained && holds && route?.wantsControl == false)) {
                connect(refreshLease = false)
                if (drove && !holds) notice = "Control changed. You're watching."
                continue
            }
            // A lease ends after two minutes. Renew it only while someone can see and drive this screen.
            val renewable = listOfNotNull((mac ?: source) to r.value, r.value.mirror?.let { source to it })
                .mapNotNull { (seat, said) -> said.lease?.acquiredAt?.takeIf { said.guardedRenewal }?.let { seat to it } }
            if (renewable.isEmpty() || !holdsControlNow() || !live || !lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) continue
            val acquired = renewable.joinToString { it.second }
            val now = SystemClock.elapsedRealtime()
            if (acquired == renewed && now - renewedAt < RENEW_EVERY_MS) continue
            // A renewal that failed is tried again on the next pass, and the next answer says who drives.
            var done = true
            for ((seat, at) in renewable) {
                val said = withTimeoutOrNull(10_000L) { ComputersApi.renew(context, seat.computerId, at, seat) }
                if (said !is ComputersApi.Result.Ok) done = false
            }
            if (done) { renewed = acquired; renewedAt = now }
        }
    }

    // Said only while H.264 is on screen (contract section 9). Android has no mesh: it is always the relay.
    val viaLine = "Through Allternit".takeIf { live && route?.video == true }
    val controlLabel = when {
        !running -> "Off"
        holder == null -> "Nobody is driving — view only"
        holdsControl -> "You're driving"
        holdsLease -> "View only"
        else -> "${holder?.displayLabel} is driving — view only"
    }

    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("computerDrive")) {
        DriveTopBar(backTitle = backTitle, title = computer.name, onBack = onBack, center = viaLine, trailing = {
            if (holdsControl && route != null) {
                BarIcon(com.allternit.core.design.R.drawable.ph_keyboard, if (keyboard) "Hide keyboard" else "Show keyboard", "computerKeyboard") { keyboard = !keyboard }
            }
            BarIcon(com.allternit.core.design.R.drawable.ph_corners_out, "Full screen", "computerFullScreen", enabled = route != null) { fullScreen = true }
        })
        Row(
            Modifier.fillMaxWidth().background(c.bgSecondary).padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(painterResource(if (holdsControl) com.allternit.core.design.R.drawable.ph_hand else com.allternit.core.design.R.drawable.ph_eye), null,
                tint = if (holdsControl) c.accentPrimary else c.textSecondary, modifier = Modifier.size(18.dp))
            Text(controlLabel, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            if (running) {
                val releases = holdsControl || settling
                val label = if (releases) "Release" else "Take control"
                Text(
                    label,
                    color = if (releases) c.textPrimary else c.onAccent,
                    fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp))
                        .background(if (releases) c.fillNeutral else c.accentPrimary)
                        .clickable(enabled = !busy) {
                            busy = true
                            scope.launch {
                                notice = null
                                var problem: String? = null
                                var asks = false
                                if (releases) {
                                    problem = release()
                                    keyboard = false
                                } else {
                                    val refused = ComputersApi.takeBoth(context, mac ?: source, source.takeIf { mac != null })
                                    if (refused != null) {
                                        val (seat, failed) = refused
                                        // Control contract: a non-owner is asked first; the caller opens its Ask sheet.
                                        if (failed.code == "ask_required" && onAskToControl != null) { asks = true; onAskToControl(computer.copy(id = seat.computerId), seat) }
                                        else problem = failed.message
                                    }
                                }
                                connect()
                                // Said only while it is still true: the lease was read again just now.
                                val got = leaseKnown && if (releases) mineAny(control) else mine(control)
                                if (releases == got) notice = problem ?: if (releases || asks) null else "Control wasn't confirmed. You're watching."
                                busy = false
                            }
                        }
                        .padding(horizontal = 14.dp, vertical = 7.dp)
                        .testTag(if (releases) "computerRelease" else "computerTakeControl"),
                )
            }
        }
        notice?.let { ControlNotice(it) }
        Box(Modifier.weight(1f).fillMaxWidth().background(Color.Black), contentAlignment = Alignment.Center) {
            val shown = route
            when {
                !running && (busy || bootFailure != null) -> ComputerBootView(bootPhase, bootLines, bootFailure, onRetry = { startBoot() })
                !running -> FriendlyState(
                    style = FriendlyStyle.Offline,
                    title = "${computer.name} is off",
                    message = "Start it to see its screen.",
                    actionTitle = "Start",
                    onAction = { startBoot() },
                    modifier = Modifier.testTag("computerOff"),
                ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), null, tint = c.textSecondary, modifier = Modifier.size(28.dp)) }
                shown != null && !fullScreen -> key(shown) { ScreenFor(shown, holdsControl, keyboard, ending, onLive = { live = it }) { endSession() } }
                error != null -> FriendlyState(
                    style = FriendlyStyle.Error,
                    title = "Couldn't connect",
                    message = error.orEmpty(),
                    actionTitle = "Try again",
                    onAction = { scope.launch { connect() } },
                ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), null, tint = AllternitStatic.StatusError, modifier = Modifier.size(28.dp)) }
                shown == null -> CircularProgressIndicator(color = Color.White, modifier = Modifier.size(28.dp), strokeWidth = 2.dp)
            }
        }
    }
    val fullRoute = route
    if (fullScreen && fullRoute != null) {
        Dialog(onDismissRequest = { fullScreen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Column(Modifier.fillMaxSize().background(Color.Black)) {
                DriveTopBar(backTitle = "Close", title = computer.name, onBack = { fullScreen = false }, dark = true, center = viaLine)
                notice?.let { ControlNotice(it) }
                Box(Modifier.weight(1f)) { key(fullRoute) { ScreenFor(fullRoute, holdsControl, keyboard, ending, onLive = { live = it }) { endSession() } } }
            }
        }
    }
}

private const val RENEW_EVERY_MS = 45_000L
/** How long a mirror row waits for the Mac's own computer before showing as before. */
private const val MAC_WAIT_MS = 6_000L

@Composable
private fun ControlNotice(text: String) {
    val c = AllternitTheme.colors
    Text(
        text, color = AllternitStatic.StatusError, fontSize = 13.sp,
        modifier = Modifier.fillMaxWidth().background(c.bgSecondary).padding(horizontal = 14.dp, vertical = 8.dp)
            .semantics { liveRegion = LiveRegionMode.Polite }.testTag("computerControlNotice"),
    )
}

/**
 * The in-tile boot view (iOS D2-12d, web D2-12c): the A:// mark, the real phase word, and only the real event lines the computer
 * reported (none = just the phase). [failure] swaps the phase for the message and a Retry. White ink: it sits on a dark scrim.
 */
@Composable
fun ComputerBootView(phase: String, lines: List<String>, failure: String?, onRetry: () -> Unit, modifier: Modifier = Modifier) {
    Column(modifier.padding(horizontal = 12.dp).testTag("computerBoot"), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        com.allternit.core.design.AProtocolMark(height = 14.dp, ink = Color.White)
        if (failure != null) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(painterResource(com.allternit.core.design.R.drawable.ph_warning), null, tint = Color.White, modifier = Modifier.size(14.dp))
                Text(failure, color = Color.White, fontSize = 13.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
            }
            Box(
                Modifier.heightIn(min = 44.dp).clip(CircleShape).background(Color.White).clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Retry") { onRetry() }
                    .padding(horizontal = 18.dp).testTag("computerBootRetry"),
                contentAlignment = Alignment.Center,
            ) { Text("Retry", color = Color.Black, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
        } else {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (phase != "Running") CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = Color.White)
                Text(phase, color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
            lines.takeLast(3).forEach {
                Text(it, color = Color.White.copy(alpha = 0.7f), fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** One session per route, input allowed only while this device holds the lease; the session bar while it does. */
@Composable
private fun ScreenFor(route: ScreenRoute, controls: Boolean, keyboard: Boolean, ending: Boolean, onLive: (Boolean) -> Unit, onEnd: () -> Unit) {
    val session = remember(route) { RfbSession(route.source, if (route.video) route.source else null, route.wantsControl) }
    session.allowsInput = controls
    DisposableEffect(session) {
        session.start()
        onDispose { onLive(false); session.dispose() }
    }
    LaunchedEffect(session, session.state) { onLive(session.state == RfbSession.State.Live) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(session, lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) session.background()
            if (event == Lifecycle.Event.ON_START) session.foreground()
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    RemoteScreenCanvas(session, keyboardVisible = keyboard, bottomOverlay = {
        if (controls) RemoteSessionBar(session, onEnd = onEnd, ending = ending)
    })
}

/** The "‹ Back · title · actions" bar the screen viewers share. */
@Composable
fun DriveTopBar(backTitle: String, title: String, onBack: () -> Unit, dark: Boolean = false, center: String? = null, trailing: @Composable () -> Unit = {}) {
    val c = AllternitTheme.colors
    val fg = if (dark) Color.White else c.textPrimary
    Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            "‹ $backTitle", color = fg, fontSize = 16.sp,
            modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable(onClickLabel = backTitle) { onBack() }
                .padding(horizontal = 8.dp, vertical = 10.dp).testTag("screenBack"),
        )
        Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(title, color = fg, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (center != null) Text(center, color = if (dark) Color.White.copy(alpha = 0.6f) else c.textSecondary, fontSize = 11.sp, maxLines = 1)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) { trailing() }
    }
}

@Composable
fun BarIcon(icon: Int, label: String, testTag: String, enabled: Boolean = true, tint: Color? = null, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.size(40.dp).clip(CircleShape).clickable(enabled = enabled, onClickLabel = label) { onClick() }.testTag(testTag),
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(icon), label, tint = (tint ?: c.textPrimary).copy(alpha = if (enabled) 1f else 0.35f), modifier = Modifier.size(20.dp))
    }
}
