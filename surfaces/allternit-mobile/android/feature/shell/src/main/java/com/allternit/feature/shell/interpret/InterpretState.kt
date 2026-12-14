package com.allternit.feature.shell.interpret

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.*
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID
import com.allternit.feature.shell.interpret.setup.DeviceCheckResult
import com.allternit.feature.shell.interpret.setup.FirstRunResult
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal val interpretLanguages = linkedMapOf("en" to "English", "so" to "Soomaali", "am" to "አማርኛ", "om" to "Afaan Oromoo", "ar" to "العربية", "es" to "Español")

/** Account-scoped durable session reference; remote state is authoritative after every resume. */
internal class InterpretState(private val context: Context, private val user: String, private val scope: CoroutineScope) {
    private val prefs = context.getSharedPreferences("interpret-$user", Context.MODE_PRIVATE)
    var generation = 0; private set
    var navigationGeneration = 0; private set
    private var visible = false
    fun enter() { visible = true; InterpretInbox.claim(user); bindServiceCallbacks() }
    fun isCurrent(pin: Int) = visible && pin == generation
    fun isNavigationCurrent(pin: Int) = visible && pin == navigationGeneration
    fun leave() { visible = false; navigationGeneration++; background() }
    private val playbackLane = Mutex()
    private val streams = linkedMapOf<String, InterpretStreaming>()
    private val streamFailed = mutableSetOf<String>()
    private var previewFile: java.io.File? = null
    var previewVideo by mutableStateOf<java.io.File?>(null)
    val canDelete get() = track == "a"
    val canLeave get() = track == "b"
    val participantIds: List<String> get() = session?.getJSONArray("tracks")?.let { tracks ->
        (0 until tracks.length()).map { tracks.getJSONObject(it) }.filter { it.getString("track") != track && !it.isNull("participantId") }.map { it.getString("participantId") }
    } ?: emptyList()
    private fun stopStreams() { streams.values.forEach { it.stop() }; streams.clear() }
    fun pauseSpeech() { audio.pausePlayback(); streams.values.forEach { it.pause() } }
    fun resumeSpeech() { audio.resumePlayback(); streams.values.forEach { it.resume() } }
    private fun incomingTrack(id: String): Boolean = if (session?.optString("mode") == "two_person") id != track else id == track
    fun canListen(t: JSONObject) = acceptsSpeech(t)
    private fun acceptsSpeech(t: JSONObject): Boolean {
        val tracks = session?.getJSONArray("tracks") ?: return false
        val producer = (0 until tracks.length()).map { tracks.getJSONObject(it) }.firstOrNull { it.getString("track") == t.getString("track") } ?: return false
        return InterpretDirection(track, language, targetLanguage, session?.optString("mode") == "two_person")
            .receives(t.getString("track"), t.optJSONObject("result")?.optString("language") ?: return false, t.getInt("epoch"), producer.getInt("epoch"))
    }
    private fun bindSession(s: JSONObject) {
        val old = session
        if (old != null && old.optString("id") == s.getString("id") && old.getInt("revision") > s.getInt("revision")) return
        if (old != null && old.optString("id") == s.getString("id")) {
            val previous = old.getJSONArray("tracks"); val next = s.getJSONArray("tracks")
            val changed = (0 until next.length()).any { index -> val n = next.getJSONObject(index)
                (0 until previous.length()).map { previous.getJSONObject(it) }.firstOrNull { it.getString("track") == n.getString("track") }?.optInt("epoch")?.let { it != n.getInt("epoch") } == true }
            if (changed) { muted.addAll(streams.keys); stopStreams(); output?.cancel(); playbackQueue.clear(); audio.stopPlayback() }
        }
        if (s.optJSONObject("assistance")?.optString("state") in setOf("human", "ending")) {
            cancelInput(); stopOutput(); live.disconnect(); liveReady = false
        }
        session = s
        val tracks = s.getJSONArray("tracks")
        val own = (0 until tracks.length()).map { tracks.getJSONObject(it) }.first { it.getString("track") == track }
        language = own.getString("sourceLanguage"); targetLanguage = own.getString("targetLanguage")
        prefs.edit().putString("language", language).apply()
    }
    private fun speechChunk(envelope: JSONObject) {
        val body = envelope.getJSONObject("body"); val id = body.getString("turnId"); InterpretWire.id(id)
        if (id in muted || id in streamFailed || !incomingTrack(envelope.optString("track", track))) return
        val tracks = session?.getJSONArray("tracks") ?: return
        val sourceTrack = (0 until tracks.length()).map { tracks.getJSONObject(it) }.firstOrNull { it.getString("track") == envelope.optString("track", track) } ?: return
        if (!InterpretDirection(track, language, targetLanguage, session?.optString("mode") == "two_person")
            .receives(sourceTrack.getString("track"), sourceTrack.getString("targetLanguage"), envelope.optInt("epoch", -1), sourceTrack.getInt("epoch"))) return
        if (streams.size >= 2 && id !in streams) { streamFailed.add(id); return }
        val pin = generation
        val stream = streams.getOrPut(id) { InterpretStreaming(scope, playbackLane, { if (isCurrent(pin)) audio.acquireFocus() else error("Stale audio") }, {
            if (isCurrent(pin)) { notice = "Streaming voice is unavailable. Saved speech will play when ready."; streamFailed.add(id); played.remove(id); streams.remove(id)?.stop(); turns.firstOrNull { it.getString("id") == id }?.let { autoSpeak(it) } }
        }, { if (isCurrent(pin)) { streams.remove(id); played.add(id); if (streams.isEmpty()) audio.releaseFocus() } }) }
        val encoded = body.getString("audio"); require(encoded.length <= 90000)
        stream.append(body.getInt("chunkSeq"), body.getString("mime"), android.util.Base64.decode(encoded, android.util.Base64.DEFAULT))
    }
    val api = InterpretService(user)
    var previewBytes by mutableStateOf<ByteArray?>(null)
    var previewSource by mutableStateOf<JSONObject?>(null)
    var previewPage by mutableStateOf(1)
    var language by mutableStateOf(prefs.getString("language", "en")!!.takeIf { it in interpretLanguages } ?: "en")
    var session by mutableStateOf<JSONObject?>(null)
    var capabilities by mutableStateOf<JSONObject?>(null)
    var turns by mutableStateOf<List<JSONObject>>(emptyList())
    var contexts by mutableStateOf<List<JSONObject>>(emptyList())
    var notice by mutableStateOf<String?>(null)
    var busy by mutableStateOf(false)
    var recording by mutableStateOf(false)
    var draft by mutableStateOf("")
    var selected by mutableStateOf<Set<String>>(prefs.getStringSet("selected", emptySet())!!.toSet())
    val ownTrack get() = track
    val canAttach get() = track == "a"
    fun select(id: String, checked: Boolean) {
        if (checked && selected.size >= 4) { notice = "Select at most four sources."; return }
        selected = if (checked) selected + id else selected - id
        prefs.edit().putStringSet("selected", selected).apply()
    }
    var operation by mutableStateOf("assist")
    var liveReady by mutableStateOf(false)
    var liveInput by mutableStateOf(false)
    var recordedFallback by mutableStateOf(false)
    var continuousListening by mutableStateOf(false)
    private var livePending = 0
    private var startWhenConnected = false
    var partial by mutableStateOf("")
    var invitation by mutableStateOf<JSONObject?>(null)
    var targetLanguage by mutableStateOf(language)
    private var track = prefs.getString("track", "a") ?: "a"
    private val liveTurns = Mutex()
    private val played = prefs.getStringSet("played", emptySet())!!.toMutableSet()
    private val liveUtterances = prefs.getStringSet("consumedUtterances", emptySet())!!.toMutableSet()
    private val liveJobs = mutableSetOf<Job>()
    private val playbackQueue = java.util.ArrayDeque<JSONObject>()
    private val muted = mutableSetOf<String>()
    var work: Job? = null
    private var output: Job? = null
    private var pendingPath: String? = null
    private var pendingBody: JSONObject? = null
    private var pendingKey: String? = null
    val audio = InterpretAudio(context, ::audioNotice)
    private fun audioNotice(message: String) {
        notice = message
        if (message.startsWith("Playback interrupted")) { stopStreams(); output?.cancel(); playbackQueue.clear() }
        if (message.startsWith("Audio device changed")) {
            // Pause, never end: the session stays; the live socket is closed (its capture path changed) and reopened on resume. Never auto-resume.
            if (liveInput && recording) runCatching { live.cancelInput() }
            continuousListening = false; recording = false; stopStreams(); live.disconnect(); liveReady = false; pausedByDevice = true
            notice = "Headset disconnected. Tap Talk to resume."
        }
    }
    val live: InterpretLive = InterpretLive(api, audio, scope, ::onEvent, { notice = it; liveReady = live.connected; if (!liveReady) { recording = false; continuousListening = false } }, { seq -> prefs.edit().putLong("seq", seq).apply() }, { id -> prefs.edit().putString("liveUtterance", id).apply() })
    private fun onEvent(event: JSONObject) {
        val body = event.getJSONObject("body")
        when (body.getString("type")) {
            "session.updated" -> {
                bindSession(body.getJSONObject("session")); liveReady = true
                if (startWhenConnected) { startWhenConnected = false; try { startTalking() } catch (e: Exception) { notice = e.message } }
            }
            "context.updated" -> { val c = body.getJSONObject("context"); contexts = contexts.filterNot { it.getString("id") == c.getString("id") } + c }
            "transcript.partial" -> if (ready("liveStt") && event.optString("track", track) == track) partial = body.getString("text")
            "transcript.final" -> if (event.optString("track", track) == track) {
                val id = body.getString("utteranceId"); live.finalized(id); recording = false; partial = ""
                if (id == prefs.getString("liveUtterance", null) && liveUtterances.add(id) && body.getString("text").isNotBlank()) {
                    livePending++
                    val job = scope.launch {
                        try {
                            liveTurns.withLock { submit(JSONObject().put("kind", "live").put("utteranceId", id), "assist") }
                        } catch (e: CancellationException) { throw e }
                        catch (e: Exception) { notice = e.message; cancelInput() }
                        finally { livePending = maxOf(0, livePending - 1); rearmLive() }
                    }
                    liveJobs.add(job)
                }
                rearmLive()
            }
            "speech.chunk" -> speechChunk(event)
            "turn.updated" -> { val t = body.getJSONObject("turn"); turns = turns.filterNot { it.getString("id") == t.getString("id") } + t; if (t.optString("status") in listOf("failed", "interrupted", "outcome_unknown")) { muted.add(t.getString("id")); streams.remove(t.getString("id"))?.stop() }
                else if (t.optString("status") == "completed") streams[t.getString("id")]?.finish()
                autoSpeak(t) }
            "usage.updated" -> { capabilities?.put("usage", body.getJSONObject("usage")) }
        }
    }
    suspend fun connectLive(takeOver: Boolean = false, startListening: Boolean = false) {
        val s = ensureSession()
        require(ready("stt")) { reason("stt") }
        val unfinished = prefs.getString("liveUtterance", null)?.let { it !in prefs.getStringSet("consumedUtterances", emptySet())!! } == true
        startWhenConnected = startListening && !unfinished
        if (unfinished) notice = "Recover the previous utterance outcome before speaking again."
        live.connect(s.getString("id"), track, if (unfinished) 0 else prefs.getLong("seq", 0), takeOver)
    }
    private fun rearmLive() {
        if (!continuousListening || !liveReady || recording) return
        if (livePending >= 2) { notice = "Two turns are processing. Listening will resume when a slot is free."; return }
        try { live.start(); recording = true } catch (e: Exception) { continuousListening = false; notice = e.message }
    }
    /** True after a headset/device change paused capture; cleared when the person resumes. */
    var pausedByDevice = false
    fun startTalking() {
        if (pausedByDevice) {
            pausedByDevice = false
            if (!recordedFallback && ready("stt") && !liveReady) { run { connectLive(startListening = true) }; return }
        }
        if (!recordedFallback && ready("stt")) {
            live.start(); liveInput = true; continuousListening = true; recording = true
        } else { audio.start(scope); liveInput = false; recording = true }
    }
    fun cancelInput() { continuousListening = false; if (liveInput) { live.cancelInput(); live.disconnect(); liveReady = false; notice = "Input stopped. Reconnect to recover its outcome before repeating." } else audio.cancelCapture(); recording = false }
    private fun autoSpeak(turn: JSONObject) {
        val result = turn.optJSONObject("result") ?: return
        if (turn.getString("id") in muted) return
        if (!acceptsSpeech(turn)) return
        if (result.optJSONObject("speech")?.optString("state") != "ready") return
        streams[turn.getString("id")]?.takeIf { it.accepted && turn.getString("id") !in streamFailed }?.let { it.finish(); played.add(turn.getString("id")); return }
        if (result.optJSONObject("speech")?.optString("state") == "ready" && played.add(turn.getString("id"))) {
            prefs.edit().putStringSet("played", played.toList().takeLast(100).toSet()).apply()
            enqueueSpeech(turn)
        }
    }
    suspend fun createTwoPerson(other: String) {
        require(other in interpretLanguages && other != language) { "Choose the other person's language." }
        require(capabilities?.optJSONObject("twoPerson")?.optString("state") == "ready") { "device-capability-required: Two-person service is not ready for this account." }
        newConversation(preserveCurrentWork = true); track = "a"; targetLanguage = other
        val tracks = JSONArray().put(JSONObject().put("track", "a").put("sourceLanguage", language).put("targetLanguage", other))
            .put(JSONObject().put("track", "b").put("sourceLanguage", other).put("targetLanguage", language))
        val s = stablePost("twoCreate", "interpret/sessions", JSONObject().put("mode", "two_person").put("preferredLanguage", language).put("tracks", tracks))
        bindSession(s); prefs.edit().putString("session", s.getString("id")).putString("track", track).putLong("seq", 0).apply()
        invitation = stablePost("invite", "interpret/sessions/${s.getString("id")}/invites", JSONObject().put("track", "b"))
        notice = "Invitation created. Use separate devices with headsets. Device duplex has not been verified."
    }
    private suspend fun stablePost(name: String, path: String, body: JSONObject): JSONObject {
        val old = prefs.getString("$name-body", null)
        require(old == null || old == body.toString()) { "Recover the previous $name request with its original values first." }
        val key = prefs.getString("$name-key", null) ?: UUID.randomUUID().toString()
        prefs.edit().putString("$name-body", body.toString()).putString("$name-key", key).apply()
        val result = api.request(path, body, key)
        prefs.edit().remove("$name-body").remove("$name-key").apply()
        return result
    }
    suspend fun join(id: String, secret: String) {
        UUID.fromString(id); require(secret.length in 1..512)
        val s = stablePost("join", "interpret/join", JSONObject().put("inviteId", id).put("secret", secret))
        newConversation(preserveCurrentWork = true); session = s; track = "b"
        prefs.edit().putString("session", s.getString("id")).putString("track", track).putLong("seq", 0).apply()
        refresh()
    }
    fun chooseLanguage(code: String) { if (session != null && code != language) { notice = "Start a new conversation to change the track language. Your sources stay in this conversation."; return }; language = code; targetLanguage = code; live.disconnect(); liveReady = false; prefs.edit().putString("language", code).apply() }
    fun ready(kind: String): Boolean = capabilities?.optJSONObject("languages")?.optJSONObject(language)?.optJSONObject(kind)?.optString("state") == "ready"
    fun reason(kind: String): String = capabilities?.optJSONObject("languages")?.optJSONObject(language)?.optJSONObject(kind)?.let { "${it.optString("state")}: ${it.optString("reason")}" } ?: "Checking availability…"
    fun run(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        work = scope.launch { try { block() } catch (e: CancellationException) { throw e }
            catch (e: Exception) { notice = e.message ?: "Translation unavailable. Try again." }
            finally { busy = false } }
    }
    suspend fun refresh() {
        capabilities = api.request("interpret/capabilities")
        val id = prefs.getString("session", null)
        if (id != null) {
            bindSession(api.request("interpret/sessions/$id"))
            if (session!!.optString("mode") == "two_person") {
                val tracks = session!!.getJSONArray("tracks")
                for (i in 0 until tracks.length()) { val t = tracks.getJSONObject(i); if (t.getString("track") == track) { language = t.getString("sourceLanguage"); targetLanguage = t.getString("targetLanguage") } }
            }
            turns = api.request("interpret/sessions/$id/turns").getJSONArray("items").objects().reversed()
            turns.takeLast(1).forEach { autoSpeak(it) }
            contexts = session!!.getJSONArray("contextIds").let { ids -> (0 until ids.length()).map { api.request("interpret/sessions/$id/contexts/${ids.getString(it)}") } }
            selected = selected.filter { cid -> contexts.any { it.getString("id") == cid } }.toSet()
            prefs.edit().putStringSet("selected", selected).apply()
            turns.lastOrNull { it.optString("status") in listOf("queued", "running") }?.let { poll(it) }
        }
    }
    private suspend fun ensureSession(): JSONObject {
        session?.takeIf { it.optString("state") == "open" }?.let { return it }
        val body = JSONObject().put("mode", "single").put("preferredLanguage", language).put("tracks", JSONArray().put(JSONObject().put("track", "a").put("sourceLanguage", language).put("targetLanguage", language)))
        // Preserve creation key across timeout; no automatic new paid operation.
        val key = prefs.getString("createKey", null) ?: UUID.randomUUID().toString().also { prefs.edit().putString("createKey", it).apply() }
        val storedBody = prefs.getString("createBody", null)?.let(::JSONObject) ?: body.also { prefs.edit().putString("createBody", it.toString()).apply() }
        val s = api.request("interpret/sessions", storedBody, key)
        prefs.edit().putString("session", s.getString("id")).remove("createKey").remove("createBody").apply(); bindSession(s); return s
    }
    suspend fun preview(source: JSONObject, page: Int = 1) {
        val sid = session?.getString("id") ?: return
        val video = source.getJSONObject("source").optString("kind") == "video"
        val at = if (video) source.getJSONObject("source").getJSONArray("frames").getJSONObject(0).getLong("atMs") else null
        previewBytes = api.content(sid, source.getString("id"), at, if (source.getJSONObject("source").optString("kind") == "document") page else null)
        previewSource = source; previewPage = page
    }
    suspend fun attach(uri: Uri) {
        require(canAttach) { "Only the conversation owner can attach sources." }
        val s = ensureSession()
        require(contexts.size < 20) { "Remove sources or start a new conversation; this one has 20 sources." }
        val source = InterpretMedia.context(context, uri, language, api, capabilities?.getJSONObject("limits")?.getInt("framesPerVideo") ?: 24, sessionId = s.getString("id"))
        val c = api.request("interpret/sessions/${s.getString("id")}/contexts", source, revision = s.getInt("revision"))
        contexts = contexts + c
        if (selected.size < 4) select(c.getString("id"), true) else notice = "Source attached. Select it after deselecting another source."
        session = api.request("interpret/sessions/${s.getString("id")}")
        notice = (if (selected.size >= 4 && c.getString("id") !in selected) "New source is not selected. Choose up to four sources. " else "") + if (source.optString("kind") == "video") "Sampled frames; audio ${source.getJSONObject("audio").getString("state")}. Events between frames may be missed." else "Source attached. Ask about it with Talk, or choose Read or Explain."
    }
    suspend fun attachText(value: String) {
        require(canAttach) { "Only the conversation controller can attach sources." }
        val bytes = value.trim().toByteArray(Charsets.UTF_8)
        require(bytes.isNotEmpty() && bytes.size <= 8000) { "Keep selected text under 8,000 UTF-8 bytes." }
        val s = ensureSession()
        require(contexts.size < 20)
        val file = api.upload(bytes, "text/plain", "selected-text.txt")
        val source = JSONObject().put("kind", "text").put("fileId", file)
        val c = api.request("interpret/sessions/${s.getString("id")}/contexts", source, revision = s.getInt("revision"))
        contexts = contexts + c
        if (selected.size < 4) select(c.getString("id"), true)
        bindSession(api.request("interpret/sessions/${s.getString("id")}"))
        notice = "Selected text attached. Choose Read, Translate or Explain."
    }
    fun openHumanHelp() {
        val s = session
        if (s == null) {
            notice = "Start a conversation before requesting human help."
            return
        }
        background()
        val url = "https://ai.allternit.com/interpret/start?interpret=${s.getString("id")}&lang=$targetLanguage"
        context.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, Uri.parse(url)).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
        notice = "Continue interpreter assistance in the browser with the same Allternit account. Native AI audio is paused."
    }
    suspend fun submit(input: JSONObject? = null, explicit: String? = null) {
        require(pendingBody == null && prefs.getString("pendingBody", null) == null) { "A request needs recovery. Use Recover request first." }
        val s = ensureSession(); val op = explicit ?: operation
        require(s.optJSONObject("assistance")?.optString("state") !in setOf("human", "ending")) { "AI is paused for the human interpreter." }
        require(op in InterpretWire.operations)
        val chosen = contexts.filter { it.getString("id") in selected }
        require(chosen.all { it.optString("state") == "ready" }) { "media-not-ready: Source is still processing. Refresh to check it." }
        require(ready(if (chosen.isEmpty()) "text" else "vision")) { reason(if (chosen.isEmpty()) "text" else "vision") }
        require(capabilities?.optJSONObject("usage")?.optBoolean("allowed") == true) { "${capabilities?.optJSONObject("usage")?.optString("reason")}: Interpret allowance unavailable." }
        val actualInput = input ?: draft.trim().takeIf { it.isNotEmpty() }?.let { JSONObject().put("kind", "text").put("text", it) }
        require(actualInput != null || selected.isNotEmpty()) { "Speak, type a question, or show a source." }
        val body = JSONObject().put("operation", op).put("track", track).put("targetLanguage", targetLanguage).put("contextIds", JSONArray(selected.toList())).put("speech", "if_available")
        actualInput?.let { body.put("input", it) }
        if (op == "follow_up") body.put("parentTurnId", turns.lastOrNull { it.optString("status") == "completed" }?.getString("id") ?: error("Ask your first question with Talk."))
        pendingPath = "interpret/sessions/${s.getString("id")}/turns"; pendingBody = body; pendingKey = UUID.randomUUID().toString()
        persistPending()
        if (actualInput?.optString("kind") == "live") prefs.edit().putStringSet("consumedUtterances", liveUtterances.toList().takeLast(100).toSet()).apply()
        recover()
    }
    private fun persistPending() { prefs.edit().putString("pendingPath", pendingPath).putString("pendingBody", pendingBody?.toString()).putString("pendingKey", pendingKey).apply() }
    suspend fun recover() {
        pendingPath = pendingPath ?: prefs.getString("pendingPath", null)
        pendingBody = pendingBody ?: prefs.getString("pendingBody", null)?.let(::JSONObject)
        pendingKey = pendingKey ?: prefs.getString("pendingKey", null)
        val path = pendingPath ?: return
        val t = api.request(path, pendingBody ?: return, pendingKey ?: return)
        pendingBody = null; pendingPath = null; pendingKey = null; persistPending(); draft = ""
        poll(t)
    }
    private suspend fun poll(initial: JSONObject) {
        var turn = initial
        repeat(180) {
            turns = turns.filterNot { it.getString("id") == turn.getString("id") } + turn
            if (turn.optString("status") !in listOf("queued", "running")) {
                autoSpeak(turn)
                turn.optJSONObject("error")?.let { notice = "${it.optString("code")}: ${it.optString("message")}" }
                return
            }
            delay(1000)
            turn = api.request("interpret/sessions/${turn.getString("sessionId")}/turns/${turn.getString("id")}")
        }
        notice = "Still processing. Refresh to recover the same turn; do not repeat it."
    }
    fun finishRecording() {
        if (liveInput) { continuousListening = false; live.finish(); recording = false; return }
        recording = false
        run {
            val wav = audio.finish()
            val captureSession = ensureSession().getString("id")
            val file = api.upload(wav, "audio/wav", "interpret-utterance.wav", tracking = InterpretUploadTracking(captureSession, InterpretUploadRole.Capture))
            check(session?.getString("id") == captureSession) { "Conversation changed. The captured input was not submitted to another session." }
            submit(JSONObject().put("kind", "audio").put("fileId", file).put("language", language).put("durationMs", (wav.size - 44) / 32), "assist")
        }
    }
    private fun enqueueSpeech(turn: JSONObject) {
        if (!acceptsSpeech(turn)) { notice = "Voice response language did not match the selected language."; return }
        playbackQueue.addLast(turn)
        if (output?.isActive == true) return
        output = scope.launch {
            try {
                while (playbackQueue.isNotEmpty()) {
                    val next = playbackQueue.removeFirst()
                    if (!acceptsSpeech(next)) continue
                    val pin = generation
                    val bytes = api.speech(next.getString("sessionId"), next.getString("id"))
                    if (!isCurrent(pin)) return@launch
                    playbackLane.lock()
                    try {
                        if (!isCurrent(pin) || !acceptsSpeech(next) || next.getString("id") in muted) continue
                        suspendCancellableCoroutine<Unit> { cont ->
                        cont.invokeOnCancellation { audio.stopPlayback() }
                        audio.play(bytes) { if (cont.isActive) cont.resumeWith(Result.success(Unit)) }
                    } } finally { playbackLane.unlock() }
                }
            } catch (e: CancellationException) { throw e } catch (e: Exception) { notice = e.message }
        }
    }
    fun listen(turn: JSONObject) {
        if (!acceptsSpeech(turn)) { notice = "Voice is not available in the selected language. No English fallback was used."; return }
        stopStreams(); output?.cancel(); output = null; playbackQueue.clear(); audio.stopPlayback(); enqueueSpeech(turn) }
    fun stopOutput() {
        muted.addAll(streams.keys)
        stopStreams(); output?.cancel(); output = null; playbackQueue.clear(); audio.stopPlayback()
        turns.forEach { muted.add(it.getString("id")) }
        if (session?.optString("mode") == "two_person") return
        val t = turns.lastOrNull { it.getString("track") == track } ?: return
        // Recipient mute is local; never interrupt another participant's producer track.
        if (liveReady) runCatching { live.interrupt(t.getString("id")) }.onFailure { notice = it.message }
        scope.launch { try { api.request("interpret/sessions/${t.getString("sessionId")}/turns/${t.getString("id")}/interrupt", JSONObject().put("epoch", t.getInt("epoch"))) }
            catch (e: CancellationException) { throw e } catch (e: Exception) { notice = e.message } }
    }
    fun background(cancelWork: Boolean = true) { generation++; stopStreams(); previewBytes = null; previewSource = null; previewVideo = null; previewFile?.delete(); previewFile = null; startWhenConnected = false; continuousListening = false; liveJobs.forEach { it.cancel() }; liveJobs.clear(); liveUtterances.clear(); liveUtterances.addAll(prefs.getStringSet("consumedUtterances", emptySet())!!); playbackQueue.clear(); live.disconnect(); liveReady = false; audio.cancelCapture(); recording = false; output?.cancel(); audio.stopPlayback(); if (cancelWork) { work?.cancel(); busy = false }; notice = "Paused. Refresh to recover your conversation." }
    fun close() {
        unbindServiceCallbacks(); leave(); InterpretInbox.clear(user); temporaryFiles.forEach { it.delete() }; temporaryFiles.clear(); audio.close(); draft = ""; partial = ""; turns = emptyList(); contexts = emptyList(); previewBytes = null
        grantedUris.forEach { uri -> runCatching { context.contentResolver.releasePersistableUriPermission(uri, android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION) } }; grantedUris.clear()
    }
    // ---- Service callbacks live here, not in the composable, so the notification Talk/Stop work with no screen composed. ----
    private val toggleTalkCallback: () -> Unit = { toggleTalk() }
    private val stopSessionCallback: () -> Unit = { cancelInput(); background() }
    fun bindServiceCallbacks() { InterpretForegroundService.onToggleTalk = toggleTalkCallback; InterpretForegroundService.onStopSession = stopSessionCallback }
    private fun unbindServiceCallbacks() {
        // A newer state (account switch) may already own the callbacks; only clear our own.
        if (InterpretForegroundService.onToggleTalk === toggleTalkCallback) InterpretForegroundService.onToggleTalk = null
        if (InterpretForegroundService.onStopSession === stopSessionCallback) InterpretForegroundService.onStopSession = null
    }
    /** Notification Talk/Pause. After the screen left, live capture is disconnected, so resume reconnects first. */
    fun toggleTalk() {
        try {
            if (recording) { cancelInput(); return }
            if (!recordedFallback && !liveReady) run { if (capabilities == null) refresh(); if (!recordedFallback && ready("stt")) connectLive(startListening = true) else startTalking() }
            else startTalking()
        } catch (e: Exception) { notice = e.message }
    }
    init { bindServiceCallbacks() }

    // ---- First run + device check. Profile is account-scoped on the server; the local copy is the signed-out / offline fallback. ----
    var setup by mutableStateOf<InterpretSetupMode?>(null)
    private var profileChecked = false
    private val signedIn get() = user != "signed-out"
    private fun localProfile(): InterpretProfile? = prefs.getString("profile", null)?.let { runCatching { InterpretProfile.from(JSONObject(it)) }.getOrNull() }
    private suspend fun fetchRemoteProfile(): InterpretProfile? {
        if (!signedIn) return null
        return try { api.getProfile() }
        catch (e: CancellationException) { throw e }
        catch (e: InterpretFailure) { if (e.status == 404) InterpretProfile(emptyList(), null, null, null, null) else null }
        catch (_: Exception) { null }
    }
    /** Shows first-run when no profile is onboarded. An unreachable server never blocks Interpret on a signed-in account. */
    suspend fun loadProfile() {
        if (profileChecked) return
        val remote = fetchRemoteProfile()
        profileChecked = true
        val local = localProfile()
        val needsFirstRun = when {
            local?.onboardedAt != null -> false
            remote != null -> remote.onboardedAt == null
            else -> !signedIn
        }
        if (needsFirstRun && setup == null && !recording) setup = InterpretSetupMode.FirstRun
    }
    fun openDeviceCheck() { cancelInput(); setup = InterpretSetupMode.DeviceCheck }
    fun finishFirstRun(r: FirstRunResult) { scope.launch { completeFirstRun(r) } }
    fun finishDeviceCheck(r: DeviceCheckResult) { scope.launch { completeDeviceCheck(r) } }
    private suspend fun completeFirstRun(r: FirstRunResult) {
        val profile = InterpretProfile(r.languages, r.consentVersion, r.consentAt, java.time.Instant.now().toString(), r.deviceProfile)
        r.languages.firstOrNull()?.takeIf { session == null && it in interpretLanguages }?.let { chooseLanguage(it) }
        r.duplex?.let { prefs.edit().putString("duplex", it.wire).apply() }
        var saved = false
        if (signedIn) try { api.putProfile(profile); saved = true } catch (e: CancellationException) { throw e } catch (_: Exception) { }
        if (!saved) prefs.edit().putString("profile", profile.toJson().toString()).apply()
        setup = null
    }
    private suspend fun completeDeviceCheck(r: DeviceCheckResult) {
        prefs.edit().putString("duplex", r.duplex.wire).putString("device", r.deviceProfile.toJson().toString()).apply()
        if (signedIn) try {
            val current = api.getProfile()
            if (current.onboardedAt != null) api.putProfile(current.copy(deviceProfile = r.deviceProfile))
        } catch (e: CancellationException) { throw e } catch (_: Exception) { /* the local copy is kept */ }
        setup = null
    }

    val temporaryFiles = mutableSetOf<java.io.File>()
    private val grantedUris = mutableSetOf<Uri>()
    fun retainGrant(uri: Uri) { grantedUris.add(uri) }
    suspend fun originalVideo(source: JSONObject) {
        val pin = generation; val s = session ?: return
        val file = api.originalVideo(context, s.getString("id"), source.getString("id"))
        if (!isCurrent(pin)) { file.delete(); return }
        previewFile?.delete(); previewFile = file; previewVideo = file
    }
    private suspend fun deleteMutation(path: String, clear: Boolean) {
        val pending = prefs.getString("deletePath", null)
        require(pending == null || pending == path) { "Recover the pending removal first." }
        prefs.edit().putString("deletePath", path).putBoolean("deleteClears", clear).apply()
        try { api.delete(path) } catch (e: InterpretFailure) { if (e.status != 404) throw e }
        prefs.edit().remove("deletePath").remove("deleteClears").apply()
        val mutationSession = path.split('/').getOrNull(2)
        if (clear && session?.optString("id") == mutationSession) newConversation(preserveCurrentWork = true)
        else if (!clear && session?.optString("id") == mutationSession) refresh()
    }
    suspend fun deleteSession() { check(canDelete); val id = session?.getString("id") ?: return; InterpretWire.id(id); deleteMutation("interpret/sessions/$id", true) }
    suspend fun leaveSession() {
        check(canLeave); val s = session ?: return; val tracks = s.getJSONArray("tracks")
        val participant = (0 until tracks.length()).map { tracks.getJSONObject(it) }.first { it.getString("track") == track }.getString("participantId")
        InterpretWire.id(participant); deleteMutation("interpret/sessions/${s.getString("id")}/participants/$participant", true)
    }
    suspend fun removeParticipant(id: String) { check(canDelete && id in participantIds); InterpretWire.id(id); val s = session ?: return; deleteMutation("interpret/sessions/${s.getString("id")}/participants/$id", false) }
    suspend fun recoverRemoval() { prefs.getString("deletePath", null)?.let { deleteMutation(it, prefs.getBoolean("deleteClears", false)) } }
    fun newConversation(preserveCurrentWork: Boolean = false) { background(cancelWork = !preserveCurrentWork); invitation = null; previewBytes = null; track = "a"; targetLanguage = language; session = null; turns = emptyList(); contexts = emptyList(); selected = emptySet(); pendingBody = null; pendingPath = null; pendingKey = null; prefs.edit().remove("session").remove("createKey").remove("createBody").remove("selected").putString("track", "a").remove("liveUtterance").putLong("seq", 0).apply(); persistPending() }
}
private fun JSONArray.objects() = (0 until length()).map { getJSONObject(it) }

internal enum class InterpretSetupMode { FirstRun, DeviceCheck }
