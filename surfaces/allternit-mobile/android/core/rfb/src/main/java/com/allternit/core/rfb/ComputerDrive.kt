package com.allternit.core.rfb

import android.content.Context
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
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
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrl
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

/** The `/api/v1/computers` calls behind the screen viewer (iOS BotModeClient computer methods). */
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

    suspend fun list(botId: String? = null): Result<List<ComputerRecord>> =
        call("GET", if (botId != null) "computers?bot_id=${esc(botId)}" else "computers") { j ->
            val o = j as? JsonObject
            val rows = (o?.get("computers") ?: j) as? kotlinx.serialization.json.JsonArray
            rows.orEmpty().mapNotNull { el ->
                val c = el as? JsonObject ?: return@mapNotNull null
                ComputerRecord(c.s("id") ?: return@mapNotNull null, c.s("kind") ?: "managed", c.s("status") ?: "unknown",
                    c.s("name") ?: "Computer", c.s("bot_id"), c.s("host"), c.s("provider").orEmpty(), c.s("native_id"), c.s("os"),
                    c.s("cpu_cores")?.toIntOrNull(), c.s("memory_mb")?.toIntOrNull(), c.s("disk_mb")?.toIntOrNull(), c.s("idle_timeout_secs")?.toLongOrNull())
            }
        }

    /** `PATCH computers/:id`: sleep after [secs] without use (60 to 86400), or never when null. */
    suspend fun setIdleTimeout(id: String, secs: Long?): Result<Unit> =
        call("PATCH", "computers/${esc(id)}", buildJsonObject { put("idle_timeout_secs", secs) }.toString()) { }

    /** The computer's saved copies, newest first. An answer without a list is a failure, never "no copies". */
    suspend fun copies(id: String): Result<List<ComputerCopy>> {
        val r = call("GET", "computers/${esc(id)}/snapshots") { j ->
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
    suspend fun makeCopy(id: String): Result<Unit> = call("POST", "computers/${esc(id)}/snapshots", "{\"stateful\":false}", once = true) { }

    /** `POST computers/:id/snapshots/:copy/restore`: the disk goes back to that copy and everything newer is lost. Sent once. */
    suspend fun goBackTo(id: String, copyId: String): Result<Unit> =
        call("POST", "computers/${esc(id)}/snapshots/${esc(copyId)}/restore", "{}", once = true) { }

    suspend fun start(id: String): Result<Unit> = call("POST", "computers/${esc(id)}/start", "{}") { }

    /**
     * The computer's own event history, newest last: `GET computers/:id/events?limit=N`. Only lines that carry readable text
     * (`message`, `summary` or `title`) are kept. The route reads the guest's event log, so while a computer is still booting it
     * may answer with an error or nothing: callers treat Failed and an empty list the same way (show no lines).
     */
    suspend fun events(id: String, limit: Int = 8): Result<List<String>> = call("GET", "computers/${esc(id)}/events?limit=$limit") { j ->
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
    suspend fun boot(id: String, onPhase: (String) -> Unit, onLines: (List<String>) -> Unit): Result<Unit> {
        onPhase("Starting")
        (start(id) as? Result.Failed)?.let { return it }
        val deadline = System.currentTimeMillis() + BOOT_TIMEOUT_MS
        while (true) {
            (events(id) as? Result.Ok)?.let { onLines(it.value) }
            val status = ((list() as? Result.Ok)?.value?.firstOrNull { it.id == id })?.status?.lowercase()
            if (status == "running" || status == "online" || status == "ready") { onPhase("Running"); return Result.Ok(Unit) }
            if (status == "error" || status == "failed") return Result.Failed("This computer couldn't start. Try again.")
            if (System.currentTimeMillis() > deadline) return Result.Failed("This is taking longer than expected. Try again.")
            kotlinx.coroutines.delay(BOOT_POLL_MS)
        }
    }

    private const val BOOT_POLL_MS = 3_000L
    private const val BOOT_TIMEOUT_MS = 180_000L

    /** `ws.vnc` of `GET computers/:id/status`. */
    suspend fun vncPath(id: String): Result<String> = call("GET", "computers/${esc(id)}/status") { j ->
        ((j as? JsonObject)?.get("ws") as? JsonObject)?.s("vnc").orEmpty()
    }

    /** The current lease holder, or null when nobody drives. */
    suspend fun control(id: String): Result<ComputerControlHolder?> = call("GET", "computers/${esc(id)}/control") { j ->
        val holder = ((j as? JsonObject)?.get("control") as? JsonObject)?.get("holder") as? JsonObject
        holder?.let { ComputerControlHolder(it.s("kind").orEmpty(), it.s("id").orEmpty(), it.s("label"), it.s("device_id")) }
    }

    suspend fun take(context: Context, id: String): Result<Unit> =
        call("POST", "computers/${esc(id)}/control/take", "{}", headers = mapOf(
            "x-allternit-device-id" to deviceId(context),
            "x-allternit-device-platform" to "android",
        )) { }

    suspend fun release(id: String): Result<Unit> = call("POST", "computers/${esc(id)}/control/release", "{}") { }

    /** The consent grant the computer runs on now (`GET computers/:id/session` `grant.id`), or null (none, or no such route yet). */
    suspend fun activeGrantId(id: String): String? =
        (call("GET", "computers/${esc(id)}/session") { j -> ((j as? JsonObject)?.get("grant") as? JsonObject)?.s("id") } as? Result.Ok)?.value

    /** `POST computers/:id/control/grants/:gid/stop`: revokes the grant and releases the lease (owner or grantee). */
    suspend fun stopGrant(id: String, grantId: String): Result<Unit> =
        call("POST", "computers/${esc(id)}/control/grants/${esc(grantId)}/stop", "{}") { }

    /** A short-lived VNC token; full control only for the lease holder (server-enforced). */
    suspend fun vncToken(id: String, readOnly: Boolean): Result<String> {
        val body = buildJsonObject { put("purpose", "vnc"); put("read_only", readOnly) }.toString()
        return call("POST", "computers/${esc(id)}/ws-token", body) { j -> (j as? JsonObject)?.s("token").orEmpty() }
    }

    fun esc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    private suspend fun <T> call(
        method: String,
        path: String,
        body: String? = null,
        headers: Map<String, String> = emptyMap(),
        /** Never sent again by OkHttp after a dropped connection. */
        once: Boolean = false,
        map: (JsonElement) -> T,
    ): Result<T> {
        val url = (config.apiBaseUrl.toString().trimEnd('/') + "/" + path)
        val base = ApiCall.request(method, url.toHttpUrl(), body)
        val request = base.newBuilder().apply { headers.forEach { (k, v) -> header(k, v) } }.build()
        return when (val r = ApiCall.execute(if (once) okHttp.newBuilder().retryOnConnectionFailure(false).build() else okHttp, ApiJson.default, request, JsonElement.serializer())) {
            is ApiResult.Ok -> Result.Ok(map(r.value))
            is ApiResult.Decode -> Result.Ok(map(kotlinx.serialization.json.JsonNull))
            is ApiResult.HttpError -> Result.Failed(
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
            is ApiResult.Network -> Result.Failed("You're offline. Check your connection and try again.")
        }
    }

    private fun JsonObject.s(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private const val KEY_DEVICE = "allternit-bot-mode-device-id"
}

/**
 * A computer's live screen (iOS ComputerDriveView): the control bar (who drives, Take control /
 * Release), Start when it is off, the VNC canvas with a read-only or full token, a lease poll every
 * 5 s that reconnects when control moves, and a full-screen view.
 */
@Composable
fun ComputerDriveScreen(
    computer: ComputerRecord,
    backTitle: String,
    onBack: () -> Unit,
    /** Take control answered 403 `ask_required` (Control contract): the caller opens its Ask sheet. Null shows the message. */
    onAskToControl: ((ComputerRecord) -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val myDevice = remember { ComputersApi.deviceId(context) }
    var running by remember { mutableStateOf(computer.isRunning) }
    var holder by remember { mutableStateOf<ComputerControlHolder?>(null) }
    var wsPath by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var fullScreen by remember { mutableStateOf(false) }
    var keyboard by remember { mutableStateOf(false) }
    val holdsControl = holder?.let { it.kind == "user" && it.deviceId == myDevice } == true
    var ending by remember { mutableStateOf(false) }

    suspend fun connect(refreshLease: Boolean = true) {
        if (!running) return
        error = null
        if (refreshLease) (ComputersApi.control(computer.id) as? ComputersApi.Result.Ok)?.let { holder = it.value }
        val holds = holder?.let { it.kind == "user" && it.deviceId == myDevice } == true
        val path = when (val r = ComputersApi.vncPath(computer.id)) {
            is ComputersApi.Result.Ok -> r.value
            is ComputersApi.Result.Failed -> { wsPath = null; error = r.message; return }
        }
        var token = ComputersApi.vncToken(computer.id, readOnly = !holds)
        // Control moved between the lease read and now: watch instead.
        if (token is ComputersApi.Result.Failed && holds) token = ComputersApi.vncToken(computer.id, readOnly = true)
        when (token) {
            is ComputersApi.Result.Ok -> {
                val sep = if (path.contains("?")) "&" else "?"
                wsPath = "$path${sep}token=${ComputersApi.esc(token.value)}"
            }
            is ComputersApi.Result.Failed -> { wsPath = null; error = token.message }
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
            when (val r = ComputersApi.boot(computer.id, { bootPhase = it }, { bootLines = it })) {
                is ComputersApi.Result.Ok -> { running = true; busy = false; connect() }
                is ComputersApi.Result.Failed -> { bootFailure = r.message; busy = false }
            }
        }
    }

    /**
     * End (session bar): stops the consent grant this session runs on, if any (`POST control/grants/:gid/stop`, Control
     * contract), then hands the lease back. The screen stays open, view only. A server without grants answers 404: fine.
     */
    fun endSession() {
        if (ending) return
        ending = true
        scope.launch {
            ComputersApi.activeGrantId(computer.id)?.let { ComputersApi.stopGrant(computer.id, it) }
            ComputersApi.release(computer.id)
            keyboard = false
            fullScreen = false
            connect()
            ending = false
        }
    }

    LaunchedEffect(computer.id) { connect() }
    LaunchedEffect(computer.id, running) {
        while (running) {
            delay(5_000)
            val r = ComputersApi.control(computer.id) as? ComputersApi.Result.Ok ?: continue
            if (r.value != holder) {
                holder = r.value
                connect(refreshLease = false)
            }
        }
    }

    val controlLabel = when {
        !running -> "Off"
        holder == null -> "Nobody is driving — view only"
        holdsControl -> "You're driving"
        else -> "${holder?.displayLabel} is driving — view only"
    }

    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().testTag("computerDrive")) {
        DriveTopBar(backTitle = backTitle, title = computer.name, onBack = onBack, trailing = {
            if (holdsControl && wsPath != null) {
                BarIcon(com.allternit.core.design.R.drawable.ph_keyboard, if (keyboard) "Hide keyboard" else "Show keyboard", "computerKeyboard") { keyboard = !keyboard }
            }
            BarIcon(com.allternit.core.design.R.drawable.ph_corners_out, "Full screen", "computerFullScreen", enabled = wsPath != null) { fullScreen = true }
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
                val label = if (holdsControl) "Release" else "Take control"
                Text(
                    label,
                    color = if (holdsControl) c.textPrimary else c.onAccent,
                    fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp))
                        .background(if (holdsControl) c.fillNeutral else c.accentPrimary)
                        .clickable(enabled = !busy) {
                            busy = true
                            scope.launch {
                                if (holdsControl) {
                                    ComputersApi.release(computer.id)
                                    keyboard = false
                                } else {
                                    val failed = ComputersApi.take(context, computer.id) as? ComputersApi.Result.Failed
                                    if (failed != null) {
                                        // Control contract: a non-owner is asked first; the caller opens its Ask sheet.
                                        if (failed.code == "ask_required" && onAskToControl != null) onAskToControl(computer)
                                        else error = failed.message
                                    }
                                }
                                connect()
                                busy = false
                            }
                        }
                        .padding(horizontal = 14.dp, vertical = 7.dp)
                        .testTag(if (holdsControl) "computerRelease" else "computerTakeControl"),
                )
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth().background(Color.Black), contentAlignment = Alignment.Center) {
            val path = wsPath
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
                path != null && !fullScreen -> key(path) { ScreenFor(path, holdsControl, keyboard, ending) { endSession() } }
                error != null -> FriendlyState(
                    style = FriendlyStyle.Error,
                    title = "Couldn't connect",
                    message = error.orEmpty(),
                    actionTitle = "Try again",
                    onAction = { scope.launch { connect() } },
                ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), null, tint = AllternitStatic.StatusError, modifier = Modifier.size(28.dp)) }
                path == null -> CircularProgressIndicator(color = Color.White, modifier = Modifier.size(28.dp), strokeWidth = 2.dp)
            }
        }
    }
    val fullPath = wsPath
    if (fullScreen && fullPath != null) {
        Dialog(onDismissRequest = { fullScreen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Column(Modifier.fillMaxSize().background(Color.Black)) {
                DriveTopBar(backTitle = "Close", title = computer.name, onBack = { fullScreen = false }, dark = true)
                Box(Modifier.weight(1f)) { key(fullPath) { ScreenFor(fullPath, holdsControl, keyboard, ending) { endSession() } } }
            }
        }
    }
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

/** One RFB session per ws path, input allowed only while this device holds the lease; the session bar while it does. */
@Composable
private fun ScreenFor(wsPath: String, controls: Boolean, keyboard: Boolean, ending: Boolean, onEnd: () -> Unit) {
    val session = remember(wsPath) { RfbSession(wsPath, controls) }
    session.allowsInput = controls
    DisposableEffect(session) {
        session.start()
        onDispose { session.dispose() }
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
