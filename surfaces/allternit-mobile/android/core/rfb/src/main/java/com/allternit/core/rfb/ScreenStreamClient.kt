package com.allternit.core.rfb

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ChannelResult
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.onTimeout
import kotlinx.coroutines.selects.select
import okhttp3.WebSocket

/**
 * One `/ws/computers/:id/stream` socket (iOS ScreenStreamClient). [RfbSession] owns retry and fallback. [run] receives and
 * decodes off the main thread; everything else is called on it, except the `on...` callbacks.
 */
internal class ScreenStreamClient(
    private val decoder: AnnexBDecoder,
    private val scope: CoroutineScope,
    /** The picture's size in encoded pixels, and whether this socket may only watch. */
    private val onScreen: (Int, Int, Boolean) -> Unit,
    private val onFirstPicture: () -> Unit,
) {
    // Holds no more than the sender allows outstanding: `got` goes out as [run] takes each frame.
    private val incoming = Channel<Any>(Channel.UNLIMITED)
    private val input = ScreenStreamInput()
    private var waitingMove: ScreenAction.Pointer? = null
    private var moveJob: Job? = null
    private var closed = false
    @Volatile private var socket: WebSocket? = null
    @Volatile private var readOnly = true

    fun onText(text: String) { incoming.trySend(text) }
    fun onBinary(bytes: ByteArray) { incoming.trySend(bytes) }
    fun onEnd() { incoming.close() }

    fun attach(s: WebSocket) {
        if (closed) { s.cancel(); return }
        socket = s
        // Always the relay here: it carries video as base64 and queues without a limit.
        s.send("{\"type\":\"quality\",\"maxKbps\":$RELAY_KBPS}")
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    suspend fun run(): ScreenStreamEnd {
        val gate = ScreenStreamGate()
        var greeted = false
        var shown = false
        var lastFrameAt: Long? = null
        while (true) {
            currentCoroutineContext().ensureActive()
            val next = select<ChannelResult<Any>?> {
                incoming.onReceiveCatching { it }
                onTimeout(if (decoder.pending) DRAIN_MS else TICK_MS) { null }
            }
            if (next != null && next.isClosed) return ScreenStreamEnd.Closed
            val now = System.nanoTime() / 1_000_000
            when (val data = next?.getOrNull()) {
                is String -> when (val message = ScreenStreamMessage.read(data)) {
                    is ScreenStreamMessage.Hello -> {
                        greeted = true
                        readOnly = message.readOnly
                        resize(message.width, message.height)
                    }
                    is ScreenStreamMessage.Screen -> resize(message.width, message.height)
                    ScreenStreamMessage.Unsupported -> return ScreenStreamEnd.Unavailable
                    is ScreenStreamMessage.Bye -> return message.end
                    null -> Unit
                }
                is ByteArray -> ScreenStreamFrame.read(data)?.let { frame ->
                    lastFrameAt = now
                    // Before decoding: this is how the sender knows how far behind we are.
                    socket?.send("{\"type\":\"got\",\"frame\":${frame.number}}")
                    if (!greeted) return@let
                    var step = gate.receive(frame.number, frame.keyframe, now)
                    if (step == ScreenStreamGate.Step.Show && !decoder.feed(frame.bytes, ScreenStreamFrame.HEADER, frame.keyframe)) {
                        step = gate.broken(now)
                    }
                    if (step == ScreenStreamGate.Step.Ask) socket?.send("{\"type\":\"keyframe\"}")
                }
                else -> decoder.drain()
            }
            if (!shown && decoder.shown) {
                shown = true
                onFirstPicture()
            }
            // A still screen repeats its picture about once a second.
            if (lastFrameAt?.let { now - it > STALL_MS } == true) return ScreenStreamEnd.Closed
        }
    }

    private fun resize(width: Int, height: Int) {
        decoder.config(width, height)
        onScreen(width, height, readOnly)
    }

    /** Moves wait while the socket is busy and only the newest is sent; it never passes a button or a key. */
    fun send(action: ScreenAction) {
        val s = socket ?: return
        if (readOnly) return
        if (action is ScreenAction.Pointer && input.isMove(action)) {
            waitingMove = action
            if (moveJob?.isActive != true) moveJob = scope.launch {
                while (waitingMove != null) if (s.queueSize() == 0L) sendMove(s) else delay(DRAIN_MS)
            }
            return
        }
        sendMove(s)
        input.messages(action).forEach { s.send(it) }
    }

    private fun sendMove(s: WebSocket) {
        val move = waitingMove ?: return
        waitingMove = null
        input.messages(move).forEach { s.send(it) }
    }

    /** Lets go of every held button and key, then closes. The server lets go too; this is sooner. */
    fun disconnect() {
        closed = true
        socket?.let { s ->
            if (!readOnly) {
                sendMove(s)
                input.releaseAll().forEach { s.send(it) }
            }
            s.close(1000, null)
        }
        waitingMove = null
        socket = null
        incoming.close()
    }

    private companion object {
        const val RELAY_KBPS = 6000
        const val DRAIN_MS = 8L
        const val TICK_MS = 1_000L
        const val STALL_MS = 10_000L
    }
}
