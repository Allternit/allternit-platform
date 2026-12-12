package com.allternit.feature.shell.interpret.setup

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.shell.interpret.InterpretAudio
import com.allternit.feature.shell.interpret.InterpretFailure
import com.allternit.feature.shell.interpret.InterpretGuestJoin
import com.allternit.feature.shell.interpret.InterpretGuestJoined
import com.allternit.feature.shell.interpret.InterpretService
import com.allternit.feature.shell.interpret.InterpretStreaming
import com.allternit.feature.shell.interpret.InterpretWire
import com.allternit.feature.shell.interpret.interpretLanguages
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.TimeUnit

internal const val GUEST_CONSENT_VERSION = "interpret-guest-consent-2026-12"
private val GUEST_ORDER = listOf("so", "am", "om", "ar", "es", "en")

/** Invite id and secret from the link fragment (#g=<secret>&i=<inviteId>). Held in memory only, never logged. */
internal class GuestInvite(val inviteId: String, val secret: String) {
    override fun toString() = "GuestInvite(redacted)"
}

/** Fragment-only parse; the query string and path carry nothing. Returns null for anything malformed. */
internal fun parseGuestInvite(uri: Uri): GuestInvite? {
    val fragment = uri.fragment ?: return null
    val params = fragment.split('&').mapNotNull { part ->
        val kv = part.split('=', limit = 2)
        if (kv.size == 2) Uri.decode(kv[0]) to Uri.decode(kv[1]) else null
    }.toMap()
    val secret = params["g"].orEmpty(); val id = params["i"].orEmpty()
    if (secret.isEmpty() || secret.length > 512 || id.isEmpty() || id.length > 128) return null
    if (runCatching { UUID.fromString(id) }.isFailure) return null
    return GuestInvite(id, secret)
}

private enum class GuestStep { Welcome, Language, Consent, Declined, Device, Joining, Live, Ended, Invalid, Error }
private enum class GuestError(val text: String, val icon: Int) {
    InviteExpired("This invite ran out of time. Ask for a new one.", com.allternit.core.design.R.drawable.ph_clock),
    InviteUsed("This invite was already used. Ask for a new one.", com.allternit.core.design.R.drawable.ph_prohibit),
    GuestsDisabled("Guests are not turned on for this service.", com.allternit.core.design.R.drawable.ph_prohibit),
    BudgetExhausted("This service cannot take more guests right now.", com.allternit.core.design.R.drawable.ph_hourglass),
    RateLimited("Too many tries. Wait a minute, then try again.", com.allternit.core.design.R.drawable.ph_hourglass),
    TrackInUse("This invite is open on another device.", com.allternit.core.design.R.drawable.ph_prohibit),
    Other("Could not connect. Check the internet and try again.", com.allternit.core.design.R.drawable.ph_wifi_slash),
}
private fun guestErrorOf(t: Throwable): GuestError = when ((t as? InterpretFailure)?.failure?.optString("code")) {
    "invite-expired" -> GuestError.InviteExpired
    "invite-used" -> GuestError.InviteUsed
    "guests-disabled" -> GuestError.GuestsDisabled
    "budget-exhausted" -> GuestError.BudgetExhausted
    "rate-limited", "provider-rate-limited" -> GuestError.RateLimited
    "track-in-use" -> GuestError.TrackInUse
    else -> GuestError.Other
}

/**
 * Guest entry: no account. language -> consent -> device check -> join -> stage -> ended.
 * [invite] is consumed on the join call and dropped; [onExit] hands control back to the app.
 */
@Composable
internal fun GuestJoin(invite: GuestInvite?, initialLanguage: String, onExit: () -> Unit) {
    val context = LocalContext.current
    val voice = rememberSetupVoice()
    val scope = rememberCoroutineScope()
    var stepName by rememberSaveable { mutableStateOf(if (invite == null) GuestStep.Invalid.name else GuestStep.Welcome.name) }
    var lang by rememberSaveable { mutableStateOf(initialLanguage.takeIf { it in interpretLanguages } ?: "en") }
    var error by remember { mutableStateOf(GuestError.Other) }
    // The invite and the admission live in memory only. A rotation or process death ends the guest session; the link is single use.
    var pending by remember { mutableStateOf(invite) }
    var joined by remember { mutableStateOf<GuestAdmission?>(null) }
    val nonce = rememberSaveable { UUID.randomUUID().toString() }
    val step = GuestStep.valueOf(stepName)
    fun go(s: GuestStep) { voice.stop(); stepName = s.name }
    val compact = context.resources.configuration.smallestScreenWidthDp < 360

    fun join() {
        val inv = pending ?: return go(GuestStep.Invalid)
        go(GuestStep.Joining)
        scope.launch {
            try {
                val request = InterpretGuestJoin(inv.inviteId, inv.secret, nonce, GUEST_CONSENT_VERSION, lang)
                val admission = InterpretService("guest").joinAsGuest(request)
                pending = null // one use: drop the secret
                val api = GuestApi(admission.guestToken)
                val session = api.getSession(admission.sessionId)
                joined = GuestAdmission(admission, api, session)
                go(GuestStep.Live)
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (e: Throwable) { error = guestErrorOf(e); go(GuestStep.Error) }
        }
    }
    DisposableEffect(Unit) { onDispose { joined = null; pending = null } }

    SetupDirection(lang) {
        Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary).statusBarsPadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(if (compact) 12.dp else 20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)) {
            when (step) {
                GuestStep.Invalid -> GuestStatus(com.allternit.core.design.R.drawable.ph_link_break, "This link is not valid. Ask for a new one.", true, onExit)
                GuestStep.Welcome -> {
                    SetupPromptRow("guestJoin.welcome", lang, voice, autoSpeak = true)
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_caret_right, "Next") { go(GuestStep.Language) } }
                }
                GuestStep.Language -> {
                    SetupPromptRow("guestJoin.language", lang, voice)
                    GUEST_ORDER.forEach { code ->
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            SetupDirection(code) { FilledTonalButton(onClick = { lang = code; go(GuestStep.Consent) }, modifier = Modifier.weight(1f).heightIn(min = 64.dp)) { Text(interpretLanguages.getValue(code), style = MaterialTheme.typography.titleLarge) } }
                            SetupIconButton(com.allternit.core.design.R.drawable.ph_speaker_high, "Play in ${interpretLanguages.getValue(code)}") { voice.speak("guestJoin.language", code) }
                        }
                    }
                }
                GuestStep.Consent -> {
                    SetupPromptRow("guestJoin.consent", lang, voice, autoSpeak = true)
                    SetupYesNo(onYes = { go(GuestStep.Device) }, onNo = { go(GuestStep.Declined) })
                }
                GuestStep.Declined -> GuestStatus(com.allternit.core.design.R.drawable.ph_microphone_slash, "No problem. Nothing was recorded. You can close this screen.", false, onExit) { go(GuestStep.Consent) }
                GuestStep.Device -> DeviceCheck(lang, onDone = { join() }, onClose = { go(GuestStep.Consent) }, voice = voice)
                GuestStep.Joining -> { LinearProgressIndicator(Modifier.fillMaxWidth()); Text("…") }
                GuestStep.Live -> joined?.let { a -> if (a.session.optBoolean("demoUnreviewed")) Text("Unreviewed demo"); GuestStage(a, lang, compact, voice, onEnded = { joined = null; go(GuestStep.Ended) }) } ?: go(GuestStep.Ended)
                GuestStep.Ended -> { SetupPromptRow("guestJoin.ended", lang, voice, autoSpeak = true); Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Done", SetupYesGreen, onClick = onExit) } }
                GuestStep.Error -> GuestStatus(error.icon, error.text, true, onExit, retry = if (error == GuestError.Other || error == GuestError.RateLimited) ({ join() }) else null)
            }
        }
    }
}

@Composable
private fun GuestStatus(icon: Int, text: String, bad: Boolean, onExit: () -> Unit, retry: (() -> Unit)? = null, back: (() -> Unit)? = null) {
    Column(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Icon(androidx.compose.ui.res.painterResource(icon), null, Modifier.size(56.dp), tint = if (bad) SetupNoRed else AllternitTheme.colors.textPrimary)
        Text(text, style = MaterialTheme.typography.titleLarge)
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            back?.let { SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_left, "Back", onClick = it) }
            retry?.let { SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_clockwise, "Try again", onClick = it) }
            SetupIconButton(com.allternit.core.design.R.drawable.ph_x, "Close", onClick = onExit)
        }
    }
}
@Composable
private fun GuestStatus(icon: Int, text: String, bad: Boolean, onExit: () -> Unit, back: () -> Unit) = GuestStatus(icon, text, bad, onExit, null, back)

private class GuestAdmission(val joined: InterpretGuestJoined, val api: GuestApi, val session: JSONObject)

/** Guest bearer client. The token lives in this object only: no storage, no logs. */
private class GuestApi(private val token: String) {
    private val base = "https://api.allternit.com/api/v1/"
    val http: OkHttpClient = OkHttpClient.Builder().connectTimeout(10, TimeUnit.SECONDS).readTimeout(45, TimeUnit.SECONDS).followRedirects(false).retryOnConnectionFailure(false).build()
    private suspend fun call(request: Request): JSONObject = withContext(Dispatchers.IO) {
        http.newCall(request).execute().use { r: Response ->
            val text = r.body?.string().orEmpty()
            if (!r.isSuccessful) throw InterpretFailure(r.code, runCatching { JSONObject(text) }.getOrNull() ?: JSONObject().put("code", "http-${r.code}").put("message", "Interpret unavailable"))
            if (text.isEmpty()) JSONObject() else JSONObject(text)
        }
    }
    suspend fun getSession(id: String): JSONObject { InterpretWire.id(id); return call(Request.Builder().url("${base}interpret/sessions/$id").header("Authorization", "Bearer $token").get().build()) }
    suspend fun connection(id: String): JSONObject {
        InterpretWire.id(id)
        val body = JSONObject().put("track", "b").put("afterSeq", 0).put("takeOver", false)
        return call(Request.Builder().url("${base}interpret/sessions/$id/connections").header("Authorization", "Bearer $token").header("Idempotency-Key", UUID.randomUUID().toString())
            .post(body.toString().toRequestBody("application/json".toMediaType())).build())
    }
    suspend fun translate(session: JSONObject, utterance: String) {
        val id = session.getString("id")
        InterpretWire.id(id)
        val tracks = session.getJSONArray("tracks")
        val direction = (0 until tracks.length()).map { tracks.getJSONObject(it) }.single { it.getString("track") == "b" }
        val body = JSONObject().put("operation", "translate").put("track", "b")
            .put("targetLanguage", direction.getString("targetLanguage")).put("contextIds", org.json.JSONArray())
            .put("speech", "if_available").put("input", JSONObject().put("kind", "live").put("utteranceId", utterance))
        call(Request.Builder().url("${base}interpret/sessions/$id/turns").header("Authorization", "Bearer $token")
            .header("Idempotency-Key", UUID.randomUUID().toString())
            .post(body.toString().toRequestBody("application/json".toMediaType())).build())
    }
    fun leave(session: JSONObject) {
        val sid = session.getString("id")
        val tracks = session.getJSONArray("tracks")
        val pid = (0 until tracks.length()).map { tracks.getJSONObject(it) }
            .firstOrNull { it.optString("track") == "b" }?.optString("participantId") ?: return
        if (runCatching { InterpretWire.id(sid); InterpretWire.id(pid) }.isFailure) return
        val request = Request.Builder().url("${base}interpret/sessions/$sid/participants/$pid")
            .header("Authorization", "Bearer $token").delete().build()
        http.newCall(request).enqueue(object : okhttp3.Callback {
            override fun onFailure(call: okhttp3.Call, e: java.io.IOException) = Unit
            override fun onResponse(call: okhttp3.Call, response: Response) { response.close() }
        })
    }
    fun stream(url: String, listener: WebSocketListener): WebSocket {
        val request = Request.Builder().url(url).build()
        require(url.startsWith("wss://") && request.url.host == "api.allternit.com") { "provider-protocol-error: Invalid stream origin." }
        return http.newWebSocket(request, listener)
    }
}

private class Caption(val id: String, val mine: Boolean, val text: String)

/** Track b only. Captions of both sides, talk button, countdown. Mirrors the web GuestStage protocol. */
@Composable
private fun GuestStage(a: GuestAdmission, lang: String, compact: Boolean, voice: SetupVoice, onEnded: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val limits = a.joined.limits
    val endAt = remember { minOf(runCatching { java.time.Instant.parse(a.joined.expiresAt).toEpochMilli() }.getOrDefault(Long.MAX_VALUE), System.currentTimeMillis() + limits.maxSeconds * 1000L) }
    var left by remember { mutableStateOf(endAt - System.currentTimeMillis()) }
    val captions = remember { mutableStateListOf<Caption>() }
    var recording by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(true) }
    var notice by remember { mutableStateOf("") }

    val live = remember { GuestLive(context.applicationContext, a, scope, onCaption = { c -> val i = captions.indexOfFirst { it.id == c.id }; if (i >= 0) captions[i] = c else captions.add(c) }, onNotice = { notice = it }, onEnded = onEnded, limits = limits.maxTurns) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) scope.launch { runCatching { live.talk() }.onSuccess { recording = true }.onFailure { notice = "Could not start. Tap the microphone to try again." }; busy = false }
        else { notice = "Microphone is blocked. Allow the microphone in Android Settings, then tap again."; busy = false }
    }
    LaunchedEffect(Unit) { try { live.connect(); busy = false } catch (e: kotlinx.coroutines.CancellationException) { throw e } catch (e: Throwable) { notice = if ((e as? InterpretFailure)?.failure?.optString("code") == "track-in-use") GuestError.TrackInUse.text else "Connection lost. Tap the microphone to reconnect."; busy = false } }
    LaunchedEffect(Unit) {
        val said = mutableSetOf<Long>()
        while (isActive) {
            left = endAt - System.currentTimeMillis()
            if (left <= 0) { onEnded(); break }
            for (mark in listOf(300000L, 60000L)) if (left <= mark && said.add(mark) && left > mark - 5000) voice.speak("guestJoin.timeLeft", lang)
            delay(1000)
        }
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, live) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) { live.close(); onEnded() }
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer); live.close() }
    }

    val seconds = (left / 1000).coerceAtLeast(0)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.semantics { contentDescription = "Time left" }) {
            Icon(androidx.compose.ui.res.painterResource(com.allternit.core.design.R.drawable.ph_clock), null, Modifier.size(22.dp), tint = if (left <= 60000) SetupNoRed else AllternitTheme.colors.textPrimary)
            Text("%d:%02d".format(seconds / 60, seconds % 60), style = MaterialTheme.typography.titleLarge)
        }
        TextButton(onClick = onEnded) { Text("Leave conversation") }
        if (left <= 300000) SetupPromptRow("guestJoin.timeLeft", lang, voice)
        Column(Modifier.heightIn(min = 120.dp, max = if (compact) 320.dp else 420.dp).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items(captions, key = { it.id }) { c ->
                    Text(c.text, style = if (compact) MaterialTheme.typography.titleLarge else MaterialTheme.typography.bodyLarge,
                        color = if (c.mine) AllternitTheme.colors.textSecondary else AllternitTheme.colors.textPrimary)
                }
            }
        }
        if (notice.isNotEmpty()) Text(notice, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            val size = if (compact) 96.dp else SETUP_TARGET_DP.dp
            FilledIconButton(onClick = {
                if (recording) { live.finish(); recording = false }
                else if (!busy) {
                    notice = ""; busy = true
                    if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
                        scope.launch { runCatching { live.talk() }.onSuccess { recording = true }.onFailure { notice = "Could not start. Tap the microphone to try again." }; busy = false }
                    else permission.launch(Manifest.permission.RECORD_AUDIO)
                }
            }, modifier = Modifier.size(size).semantics { contentDescription = if (recording) "Stop" else "Talk" }) {
                Icon(androidx.compose.ui.res.painterResource(if (recording) com.allternit.core.design.R.drawable.ph_stop_fill else if (busy) com.allternit.core.design.R.drawable.ph_hourglass else com.allternit.core.design.R.drawable.ph_microphone), null, Modifier.size(if (compact) 48.dp else 28.dp))
            }
        }
    }
}

/** One socket and one capture pipeline on track b with the guest token. Speech from track a plays through InterpretStreaming. */
private class GuestLive(
    private val context: Context, private val a: GuestAdmission, private val scope: CoroutineScope,
    private val onCaption: (Caption) -> Unit, private val onNotice: (String) -> Unit, private val onEnded: () -> Unit, private val limits: Int,
) {
    private val audio = InterpretAudio(context) { onNotice(it) }
    private val lane = Mutex()
    private val streams = HashMap<String, InterpretStreaming>()
    private val myTurns = HashSet<String>()
    private var socket: WebSocket? = null
    private var epoch = 0
    @Volatile private var connected = false
    @Volatile private var snapshotSeen = false
    @Volatile private var closed = false
    private var utterance: String? = null
    private var heartbeat: Job? = null
    private val chunk = java.util.concurrent.atomic.AtomicInteger()

    suspend fun connect() {
        val sid = a.joined.sessionId
        val c = a.api.connection(sid)
        epoch = c.getInt("epoch"); val ticket = c.getString("ticket")
        snapshotSeen = false; connected = false
        socket = a.api.stream(c.getString("wsUrl"), object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) { webSocket.send(JSONObject().put("type", "authenticate").put("ticket", ticket).toString()) }
            override fun onMessage(webSocket: WebSocket, text: String) {
                if (text.toByteArray().size > 131072) { webSocket.close(1009, null); return }
                scope.launch { if (closed || socket !== webSocket) return@launch; try { handle(JSONObject(text)) } catch (_: Exception) { drop("The stream could not be read. Tap the microphone to reconnect.") } }
            }
            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) { scope.launch { if (!closed) drop("Connection lost. Tap the microphone to reconnect.") } }
            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) { scope.launch { if (!closed && socket === webSocket) drop("Connection lost. Tap the microphone to reconnect.") } }
        })
        heartbeat?.cancel()
        heartbeat = scope.launch { delay(10000); if (!connected && !closed) { drop("Connection timed out. Tap the microphone to reconnect."); return@launch }; while (isActive) { socket?.send("{\"type\":\"ping\"}"); delay(15000) } }
    }
    private fun drop(message: String) { connected = false; audio.cancelCapture(); utterance = null; heartbeat?.cancel(); socket?.close(1000, null); socket = null; onNotice(message) }

    private fun handle(envelope: JSONObject) {
        InterpretWire.event(envelope)
        if (envelope.optString("sessionId") != a.joined.sessionId) return
        val body = envelope.getJSONObject("body")
        val track = envelope.optString("track", "")
        when (body.getString("type")) {
            "session.updated" -> { connected = true; snapshotSeen = true; onNotice("") }
            "transcript.final" -> if (track == "b" && body.optString("utteranceId") == utterance && !closed) {
                val id = utterance ?: return
                utterance = null
                scope.launch {
                    try { a.api.translate(a.session, id) }
                    catch (e: kotlinx.coroutines.CancellationException) { throw e }
                    catch (e: Exception) {
                        if (!closed && e is InterpretFailure && e.failure.optString("code") in setOf("unauthorized", "forbidden", "budget-exhausted")) onEnded()
                        else if (!closed) onNotice("Could not confirm translation. Check the captions before speaking again.")
                    }
                }
            }
            "turn.updated" -> {
                val t = body.getJSONObject("turn"); val result = t.optJSONObject("result") ?: return
                val mine = t.getString("track") == "b"
                if (mine && t.optString("status") == "completed" && myTurns.add(t.getString("id")) && myTurns.size >= limits) { onEnded(); return }
                onCaption(Caption(t.getString("id"), mine, if (mine) result.optString("sourceText") else result.optString("text")))
                if (t.optString("status") == "completed") streams[t.getString("id")]?.finish()
            }
            "speech.chunk" -> if (snapshotSeen && track == "a") {
                val id = body.getString("turnId"); InterpretWire.id(id)
                if (streams.size >= 2 && id !in streams) return
                val s = streams.getOrPut(id) { InterpretStreaming(scope, lane, { audio.acquireFocus() }, { streams.remove(id)?.stop() }, { streams.remove(id); if (streams.isEmpty()) audio.releaseFocus() }) }
                val encoded = body.getString("audio"); require(encoded.length <= 90000)
                s.append(body.getInt("chunkSeq"), body.getString("mime"), Base64.decode(encoded, Base64.DEFAULT))
            }
            "error" -> { val e = body.getJSONObject("error"); drop(if (e.optString("code") == "track-in-use") GuestError.TrackInUse.text else "${e.optString("code")}: ${e.optString("message")}") }
        }
    }

    /** Starts capture; reconnects first when the socket dropped. Throws on a microphone or network failure. */
    suspend fun talk() {
        if (!connected || socket == null) { connect(); var waited = 0; while (!connected && waited < 10000) { delay(100); waited += 100 }; check(connected) { "not connected" } }
        check(utterance == null) { "Wait for the previous utterance to finish." }
        val ws = socket ?: error("not connected"); val id = UUID.randomUUID().toString(); val ep = epoch
        chunk.set(0); utterance = id
        check(ws.send(JSONObject().put("type", "audio.start").put("utteranceId", id).put("epoch", ep).toString()))
        audio.start(scope, onPcm = { bytes, at ->
            if (bytes.size > 6400 || ws.queueSize() > 131072L) { scope.launch { drop("Audio network is too slow. Tap the microphone to reconnect.") } }
            else ws.send(JSONObject().put("type", "audio.append").put("utteranceId", id).put("epoch", ep).put("chunkSeq", chunk.getAndIncrement()).put("captureAtMs", at).put("pcm16", Base64.encodeToString(bytes, Base64.NO_WRAP)).toString())
        }, onEnd = {
            if (chunk.get() == 0) scope.launch { drop("No audio captured. Tap the microphone and try again.") }
            else ws.send(JSONObject().put("type", "audio.finish").put("utteranceId", id).put("epoch", ep).put("lastChunkSeq", chunk.get() - 1).toString())
        })
    }
    fun finish() { audio.endCapture() }
    fun close() {
        if (closed) return
        closed = true; heartbeat?.cancel(); audio.cancelCapture(); streams.values.forEach { it.stop() }; streams.clear()
        socket?.close(1000, null); socket = null; audio.close(); a.api.leave(a.session)
    }
}

/**
 * Controller only (track a). Creates a one-time guest link, shows it with copy and share, and revokes the guest.
 * A QR image needs a generator library (zxing core); the catalog has only ML Kit's scanner, so the link is shared instead.
 */
@Composable
internal fun GuestInvitePanel(service: InterpretService, sessionId: String, guestsAllowed: Boolean = true, onClose: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var link by remember { mutableStateOf<com.allternit.feature.shell.interpret.InterpretGuestInvite?>(null) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var revoked by remember { mutableStateOf(false) }
    AlertDialog(onDismissRequest = onClose, title = { Text("Invite a guest") }, text = {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("A guest joins on their own phone with no account. The link works once and expires. The agency pays for their time.", style = MaterialTheme.typography.bodyMedium)
            if (!guestsAllowed) Text("Guests are off for your agency. Turn them on in Agency setup.", color = SetupNoRed)
            link?.let { l ->
                // The link carries the secret in its fragment: shown to the controller only, never logged or stored.
                SelectionContainer { Text(l.url, style = MaterialTheme.typography.bodySmall) }
                Text("Expires ${l.expiresAt}", style = MaterialTheme.typography.labelSmall)
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    SetupIconButton(com.allternit.core.design.R.drawable.ph_copy, "Copy link") {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                        cm.setPrimaryClip(android.content.ClipData.newPlainText("Translation guest link", l.url).apply { description.extras = android.os.PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) } })
                        message = "Copied."
                    }
                    SetupIconButton(com.allternit.core.design.R.drawable.ph_export, "Share link") {
                        runCatching { context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, l.url), "Invite a guest").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                    }
                    SetupIconButton(com.allternit.core.design.R.drawable.ph_prohibit, "Revoke link", SetupNoRed, enabled = !busy && !revoked) {
                        busy = true
                        scope.launch {
                            try { service.revokeGuest(sessionId, l.inviteId); revoked = true; message = "Revoked." }
                            catch (e: kotlinx.coroutines.CancellationException) { throw e } catch (e: Exception) { message = "Could not revoke. Try again." }
                            busy = false
                        }
                    }
                }
            }
            message?.let { Text(it, style = MaterialTheme.typography.bodySmall, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
        }
    }, confirmButton = {
        if (link == null) TextButton(enabled = !busy && guestsAllowed, onClick = {
            busy = true; message = null
            scope.launch {
                try { link = service.createGuestInvite(sessionId) }
                catch (e: kotlinx.coroutines.CancellationException) { throw e }
                catch (e: InterpretFailure) { message = if (e.failure.optString("code") == "guests-disabled") "Guests are not turned on for this service." else "Could not create the link. Try again." }
                catch (e: Exception) { message = "Could not create the link. Try again." }
                busy = false
            }
        }) { Text("Create link") } else TextButton(onClick = onClose) { Text("Done") }
    }, dismissButton = { if (link == null) TextButton(onClick = onClose) { Text("Cancel") } })
}
