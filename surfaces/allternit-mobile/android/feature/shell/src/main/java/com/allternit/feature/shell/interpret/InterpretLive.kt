package com.allternit.feature.shell.interpret

import android.util.Base64
import kotlinx.coroutines.*
import okhttp3.*
import org.json.JSONObject
import java.util.UUID

/** One socket/epoch and capture pipeline per device track. No replay of unacknowledged microphone audio. */
internal class InterpretLive(
    private val api: InterpretService,
    private val audio: InterpretAudio,
    private val scope: CoroutineScope,
    private val event: (JSONObject) -> Unit,
    private val status: (String) -> Unit,
    private val cursor: (Long) -> Unit,
    private val pendingUtterance: (String) -> Unit,
) {
    var connected = false; private set
    private var socket: WebSocket? = null
    @Volatile private var generation = 0
    private var epoch = 0
    private var track = "a"
    private var seq = 0L
    private var utterance: String? = null
    private class Capture(val generation: Int, val epoch: Int, val socket: WebSocket, val id: String) {
        val seq = java.util.concurrent.atomic.AtomicInteger()
        val ack = java.util.concurrent.atomic.AtomicInteger(-1)
        val aborted = java.util.concurrent.atomic.AtomicBoolean(false)
        val finished = java.util.concurrent.atomic.AtomicBoolean(false)
    }
    @Volatile private var active: Capture? = null
    private fun captureCurrent(c: Capture) = active === c && c.generation == generation && !c.aborted.get()
    private var heartbeat: Job? = null
    suspend fun connect(sid: String, activeTrack: String, after: Long, takeOver: Boolean) {
        disconnect()
        val current = ++generation
        track = activeTrack; seq = after
        val connection = api.request("interpret/sessions/$sid/connections", JSONObject().put("track", track).put("afterSeq", seq).put("takeOver", takeOver))
        if (current != generation) return
        epoch = connection.getInt("epoch")
        val ticket = connection.getString("ticket")
        val replay = InterpretReplayCursor(after)
        socket = api.stream(connection.getString("wsUrl"), object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                if (current != generation) { webSocket.close(1000, null); return }
                webSocket.send(JSONObject().put("type", "authenticate").put("ticket", ticket).toString())
            }
            override fun onMessage(webSocket: WebSocket, text: String) {
                if (text.toByteArray().size > 131072) { webSocket.close(1009, null); return }
                scope.launch {
                    if (current != generation) return@launch
                    try {
                        val envelope = JSONObject(text)
                        InterpretWire.event(envelope)
                        if (envelope.optInt("version") != 1 || envelope.optString("sessionId") != sid) return@launch
                        val body = envelope.getJSONObject("body")
                        val n = envelope.getLong("seq")
                        when (replay.accept(body.getString("type"), n)) {
                            InterpretReplayCursor.Decision.IGNORE -> return@launch
                            InterpretReplayCursor.Decision.SNAPSHOT -> {
                                val tracks = body.getJSONObject("session").getJSONArray("tracks")
                                require((0 until tracks.length()).any { val t = tracks.getJSONObject(it); t.getString("track") == track && t.getInt("epoch") == epoch })
                                connected = true; status("Live connection ready. Talk and playback are independent.")
                                event(envelope)
                                return@launch
                            }
                            InterpretReplayCursor.Decision.EVENT -> { seq = replay.lastSeq; cursor(replay.lastSeq) }
                        }
                        if (envelope.has("track") && envelope.getString("track") != track) { event(envelope); return@launch }
                        if (envelope.has("epoch") && envelope.getInt("epoch") != epoch) return@launch
                        when (body.getString("type")) {
                            "session.updated" -> { connected = true; status("Live connection ready. Talk and playback are independent.") }
                            "audio.ack" -> active?.takeIf { captureCurrent(it) && body.optString("utteranceId") == it.id }?.let { c -> c.ack.set(maxOf(c.ack.get(), body.getInt("chunkSeq"))) }
                            "error" -> { val e = body.getJSONObject("error"); disconnect(); status("${e.optString("code")}: ${e.optString("message")}") }
                        }
                        event(envelope)
                    } catch (_: Exception) { status("provider-protocol-error: Stream response could not be read."); disconnect() }
                }
            }
            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) { lost(current) }
            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(code, null); lost(current) }
            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) { lost(current) }
        })
        heartbeat = scope.launch {
            delay(10000)
            if (!connected && current == generation) { status("Live connection timed out. Reconnect to recover; captured audio is never replayed."); disconnect(); return@launch }
            while (isActive && current == generation) { socket?.send("{\"type\":\"ping\"}"); delay(15000) }
        }
    }
    private fun lost(current: Int) { scope.launch { if (current == generation) { connected = false; cancelInput(); heartbeat?.cancel(); status("Connection interrupted. Reconnect to recover the session before speaking again.") } } }
    fun start() {
        check(connected) { "Connect live voice first." }
        check(utterance == null) { "Wait for the previous utterance to finish." }
        val c = Capture(generation, epoch, socket ?: error("Connection unavailable"), UUID.randomUUID().toString())
        active = c; utterance = c.id; pendingUtterance(c.id)
        try {
            check(c.socket.send(JSONObject().put("type", "audio.start").put("utteranceId", c.id).put("epoch", c.epoch).toString()))
            audio.start(scope, onPcm = { bytes, at ->
                if (captureCurrent(c)) {
                    if (bytes.size > 6400 || c.seq.get() - c.ack.get() > 20 || c.socket.queueSize() > 131072L) {
                        c.aborted.set(true)
                        scope.launch { if (active === c) { disconnect(); status("Audio network is too slow. Reconnect to recover before repeating.") } }
                    } else {
                        val body = JSONObject().put("type", "audio.append").put("utteranceId", c.id).put("epoch", c.epoch)
                            .put("chunkSeq", c.seq.getAndIncrement()).put("captureAtMs", at).put("pcm16", Base64.encodeToString(bytes, Base64.NO_WRAP))
                        if (captureCurrent(c) && !c.socket.send(body.toString())) scope.launch { if (active === c) { disconnect(); status("Audio connection lost. Reconnect before repeating.") } }
                    }
                }
            }, onEnd = { sendFinish(c) })
        } catch (e: Exception) { if (active === c) disconnect(); throw e }
    }
    fun finish() { audio.endCapture() }
    private fun sendFinish(c: Capture) {
        if (!captureCurrent(c) || !c.finished.compareAndSet(false, true)) return
        if (c.seq.get() == 0) { disconnect(); status("No audio captured. Reconnect and try again."); return }
        if (!c.socket.send(JSONObject().put("type", "audio.finish").put("utteranceId", c.id).put("epoch", c.epoch).put("lastChunkSeq", c.seq.get() - 1).toString())) {
            disconnect(); status("Finishing audio was interrupted. Reconnect to recover before repeating.")
        } else status("Finishing your utterance…")
    }
    fun finalized(id: String) { if (id == utterance) { utterance = null; status("Utterance received.") } }
    fun cancelInput() { active?.aborted?.set(true); active = null; audio.cancelCapture() }
    fun interrupt(turnId: String) { audio.stopPlayback(); send(JSONObject().put("type", "interrupt").put("turnId", turnId).put("epoch", epoch)) }
    private fun send(body: JSONObject) { check(socket?.send(body.toString()) == true) { "Live connection unavailable. Reconnect to recover." } }
    fun disconnect() { generation++; connected = false; cancelInput(); utterance = null; heartbeat?.cancel(); heartbeat = null; socket?.close(1000, null); socket = null }
}
