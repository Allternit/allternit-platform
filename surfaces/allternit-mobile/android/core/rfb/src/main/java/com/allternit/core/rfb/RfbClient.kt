package com.allternit.core.rfb

import android.graphics.Bitmap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.WebSocket
import okio.ByteString.Companion.toByteString
import kotlin.coroutines.cancellation.CancellationException

/*
 * Native RFB (VNC) client + the UI-facing session (iOS RFBClient.swift).
 *
 * `GET /ws/bots/:id/desktop/vnc?…` (and `/ws/computers/:id/vnc?token=`) on the user's own computer blindly
 * proxies RFB 3.8 bytes over BINARY WebSocket frames. An [RfbSource] opens it through the relay.
 *
 * VIEW-ONLY ENFORCEMENT: the server forwards input regardless of control state, so pointer and key
 * events only leave the phone while [RfbSession.allowsInput] is true.
 */
internal class RfbClient(
    private val onFrame: (Bitmap) -> Unit,
    private val onServerInit: (String, Int, Int) -> Unit,
) {
    private val parser = RfbStreamParser()
    private val incoming = Channel<ByteArray>(Channel.UNLIMITED)
    @Volatile private var socket: WebSocket? = null
    private var framebuffer: RfbFramebuffer? = null
    @Volatile var intentionallyClosed = false
        private set

    suspend fun connect(source: RfbSource, wantsControl: Boolean, credentials: RfbCredentials?) {
        // Bytes that come before `open` returns wait in [incoming], in order.
        val opened = source.open(wantsControl, { incoming.trySend(it) }, { incoming.close() })
        socket = opened
        if (intentionallyClosed) {
            opened.cancel()
            throw RfbException.NotConnected()
        }
        performHandshake(credentials)
    }

    /** FramebufferUpdate → apply → publish one Bitmap → ask for the next incremental update. */
    suspend fun run() {
        while (true) {
            when (val message = nextMessage()) {
                is RfbServerMessage.FramebufferUpdate -> {
                    val fb = framebuffer ?: throw RfbException.UnexpectedMessage("FramebufferUpdate before ServerInit")
                    message.rects.forEach { fb.apply(it) }
                    onFrame(fb.makeBitmap())
                    send(RfbClientMessage.framebufferUpdateRequest(true, fb.width, fb.height))
                }
                RfbServerMessage.SetColourMapEntries, RfbServerMessage.Bell, RfbServerMessage.ServerCutText -> Unit
                else -> throw RfbException.UnexpectedMessage("handshake message after ServerInit")
            }
        }
    }

    fun sendPointer(x: Int, y: Int, buttonMask: Int) = send(RfbClientMessage.pointerEvent(buttonMask, x, y))

    fun sendKey(keysym: Long, down: Boolean) = send(RfbClientMessage.keyEvent(keysym, down))

    fun sendCutText(text: String) = send(RfbClientMessage.clientCutText(text))

    /** User-initiated close: no reconnect. */
    fun disconnect() {
        intentionallyClosed = true
        socket?.close(1000, null)
        socket = null
        incoming.close()
        framebuffer?.release()
    }

    private suspend fun performHandshake(credentials: RfbCredentials?) {
        val version = nextMessage()
        if (version !is RfbServerMessage.ProtocolVersion) throw RfbException.UnexpectedMessage("expected ProtocolVersion, got $version")
        validateVersion(version.line)
        send(RfbClientMessage.protocolVersion())

        when (val security = nextMessage()) {
            is RfbServerMessage.SecurityFailure -> throw RfbException.SecurityHandshakeFailed(security.reason)
            is RfbServerMessage.SecurityTypes -> {
                val type = RfbAuth.supportedTypes.firstOrNull { it in security.types }
                    ?: throw RfbException.NoSupportedSecurityType(security.types)
                authenticate(type, credentials)
            }
            else -> throw RfbException.UnexpectedMessage("expected Security, got $security")
        }
        send(RfbClientMessage.clientInit())

        val init = nextMessage()
        if (init !is RfbServerMessage.ServerInit) throw RfbException.UnexpectedMessage("expected ServerInit, got $init")
        framebuffer = RfbFramebuffer(init.info.width, init.info.height)
        onServerInit(init.info.name, init.info.width, init.info.height)
        send(RfbClientMessage.setPixelFormat())
        send(RfbClientMessage.setEncodings())
        send(RfbClientMessage.framebufferUpdateRequest(false, init.info.width, init.info.height))
    }

    /**
     * Answers the chosen type, then reads SecurityResult. Without credentials for a type that needs
     * them this throws [RfbException.CredentialsRequired] before selecting it, so no failed attempt counts.
     */
    private suspend fun authenticate(type: Int, credentials: RfbCredentials?) {
        when (type) {
            30 -> {
                if (credentials == null || credentials.username.isEmpty()) throw RfbException.CredentialsRequired(true)
                send(RfbClientMessage.securitySelection(30))
                val header = nextBytes(4)
                val generator = header.copyOfRange(0, 2)
                val keyLength = ((header[2].toInt() and 0xFF) shl 8) or (header[3].toInt() and 0xFF)
                val prime = nextBytes(keyLength)
                val serverKey = nextBytes(keyLength)
                val response = RfbAuth.ardResponse(generator, prime, serverKey, credentials)
                    ?: throw RfbException.SecurityHandshakeFailed("the computer sent an unusable key")
                send(response)
            }
            2 -> {
                if (credentials == null || credentials.password.isEmpty()) throw RfbException.CredentialsRequired(false)
                send(RfbClientMessage.securitySelection(2))
                val challenge = nextBytes(16)
                val response = RfbAuth.vncResponse(challenge, credentials.password)
                    ?: throw RfbException.SecurityHandshakeFailed("couldn't answer the password challenge")
                send(response)
            }
            else -> send(RfbClientMessage.securitySelection(1))
        }
        val result = nextBytes(4)
        if (result.all { it.toInt() == 0 }) return
        // 3.8 carries a reason string on failure (some servers close instead).
        var reason = if (type == 1) "The computer refused the connection." else "Wrong user name or password."
        runCatching {
            val lengthBytes = nextBytes(4)
            val length = lengthBytes.fold(0) { acc, b -> (acc shl 8) or (b.toInt() and 0xFF) }
            if (length in 1 until 4096) String(nextBytes(length), Charsets.UTF_8).takeIf { it.isNotEmpty() }?.let { reason = it }
        }
        if (type == 1) throw RfbException.SecurityHandshakeFailed(reason)
        throw RfbException.AuthenticationFailed(reason)
    }

    /** "RFB 003.008\n": answer 3.8, refuse anything older. */
    private fun validateVersion(line: String) {
        val parts = line.drop(4).dropLast(1).split(".")
        val major = parts.getOrNull(0)?.toIntOrNull()
        val minor = parts.getOrNull(1)?.toIntOrNull()
        if (parts.size != 2 || major == null || minor == null) throw RfbException.InvalidProtocolVersion(line)
        if (major != 3 || minor < 8) throw RfbException.UnsupportedProtocolVersion(line)
    }

    private suspend fun nextMessage(): RfbServerMessage {
        while (true) {
            parser.nextMessage()?.let { return it }
            parser.append(receive())
        }
    }

    private suspend fun nextBytes(count: Int): ByteArray {
        while (true) {
            parser.takeBytes(count)?.let { return it }
            parser.append(receive())
        }
    }

    private suspend fun receive(): ByteArray {
        val r = incoming.receiveCatching()
        return r.getOrNull() ?: throw (r.exceptionOrNull() ?: RfbException.NotConnected())
    }

    private fun send(data: ByteArray) {
        val s = socket ?: throw RfbException.NotConnected()
        if (!s.send(data.toByteString())) throw RfbException.NotConnected()
    }
}

/**
 * Main-thread owner of one [RfbClient] (iOS BotDesktopSession): Compose state for the view,
 * reconnect with capped exponential backoff, the sign-in form, and the VIEW-ONLY input gate.
 * With [video] it owns one [ScreenStreamClient] instead: the same view, fed by H.264.
 */
class RfbSession internal constructor(
    private val source: RfbSource,
    private val video: ComputerScreenSource?,
    private val wantsControl: Boolean,
) {
    /** [wantsControl]: ask for a controlling token. [allowsInput] starts the same and is the view's to change. */
    constructor(source: RfbSource, wantsControl: Boolean) : this(source, null, wantsControl)

    sealed interface State {
        data object Connecting : State
        data object Live : State
        data class Reconnecting(val attempt: Int) : State
        data class Failed(val message: String) : State
        data class NeedsCredentials(val needsUsername: Boolean, val message: String?) : State
    }

    var state: State by mutableStateOf(State.Connecting)
        private set
    /** Latest framebuffer snapshot; null until the first FramebufferUpdate. */
    var frame: Bitmap? by mutableStateOf(null)
        private set
    var desktopName: String by mutableStateOf("")
        private set
    var framebufferWidth: Int by mutableStateOf(0)
        private set
    var framebufferHeight: Int by mutableStateOf(0)
        private set
    /** THE input gate: pointer and keys leave the phone only while this is true. */
    var allowsInput: Boolean by mutableStateOf(wantsControl)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var client: RfbClient? = null
    private var connectJob: Job? = null
    private var reconnectJob: Job? = null
    private var reconnectAttempt = 0
    private var intentionalClose = false
    private var credentials: RfbCredentials? = null

    /** Draws the H.264 picture; null over RFB, which draws [frame]. */
    internal val decoder: AnnexBDecoder? = if (video != null) AnnexBDecoder(desktop = true) else null
    /** The stream contract has no clipboard message. */
    internal val sendsClipboard: Boolean get() = video == null
    internal val retryLimit: Int get() = if (video != null) VIDEO_RETRIES_MS.size else MAX_RECONNECT_ATTEMPTS
    private var stream: ScreenStreamClient? = null
    /** Counts H.264 connections, so a callback of an old one is dropped. */
    private var generation = 0
    private var firstPictureJob: Job? = null
    private var firstPictureAt: Long? = null
    /** The server took control away: later tokens only ask to watch. */
    private var watchOnly = !wantsControl
    private var backgrounded = false

    /** Connects (idempotent while a client exists). */
    fun start() {
        if (client != null || stream != null) return
        intentionalClose = false
        reconnectAttempt = 0
        connect()
    }

    /** Tears down without reconnecting (the screen closed). */
    fun stop() {
        intentionalClose = true
        reconnectJob?.cancel()
        reconnectJob = null
        connectJob?.cancel()
        connectJob = null
        client?.disconnect()
        client = null
        closeVideo()
    }

    /** The app left the screen: H.264 lets go of held input and stops. RFB stays as it is. */
    internal fun background() {
        if (video == null || (stream == null && reconnectJob?.isActive != true)) return
        stop()
        state = State.Connecting
        backgrounded = true
    }

    internal fun foreground() {
        if (!backgrounded) return
        backgrounded = false
        start()
    }

    /** Manual retry from the failed overlay. */
    fun retry() {
        stop()
        if (video != null) {
            // What this computer offers may have changed: ask it again.
            state = State.Connecting
            video.restart()
            return
        }
        intentionalClose = false
        reconnectAttempt = 0
        state = State.Connecting
        connect()
    }

    fun submitCredentials(username: String, password: String) {
        credentials = RfbCredentials(username, password)
        retry()
    }

    fun dispose() {
        stop()
        decoder?.surface(null)
        scope.cancel()
    }

    fun sendPointer(x: Int, y: Int, buttonMask: Int) {
        if (video != null) return sendVideo(ScreenAction.Pointer(x, y, buttonMask))
        val c = client ?: return
        if (!allowsInput || state != State.Live) return
        val cx = x.coerceIn(0, 0xFFFF)
        val cy = y.coerceIn(0, 0xFFFF)
        runCatching { c.sendPointer(cx, cy, buttonMask) }.onFailure { handleFailure(it) }
    }

    fun sendKey(keysym: Long, down: Boolean) {
        if (video != null) return sendVideo(ScreenAction.Key(keysym, down))
        val c = client ?: return
        if (!allowsInput || state != State.Live) return
        runCatching { c.sendKey(keysym, down) }.onFailure { handleFailure(it) }
    }

    /** Sets the remote clipboard (ClientCutText); same input gate as keys. */
    fun sendClipboard(text: String) {
        val c = client ?: return
        if (!allowsInput || state != State.Live) return
        runCatching { c.sendCutText(text) }.onFailure { handleFailure(it) }
    }

    /** A key combination: every key down in order, then up in reverse (Ctrl+Alt+Del, Cmd+Tab). */
    fun pressCombo(vararg keysyms: Long) {
        keysyms.forEach { sendKey(it, true) }
        keysyms.reversed().forEach { sendKey(it, false) }
    }

    /** Types [text] as keystrokes (Return for a new line, Tab for a tab); characters with no keysym are skipped. */
    fun typeText(text: String) {
        var i = 0
        while (i < text.length) {
            val cp = text.codePointAt(i)
            val keysym = when (cp) {
                '\n'.code, '\r'.code -> RfbKeysym.RETURN
                '\t'.code -> RfbKeysym.TAB
                else -> RfbKeysym.forCodePoint(cp)
            }
            keysym?.let { pressCombo(it) }
            i += Character.charCount(cp)
        }
    }

    /** A full press (down + up) of one button. */
    fun tap(x: Int, y: Int, buttonMask: Int) {
        sendPointer(x, y, buttonMask)
        sendPointer(x, y, 0)
    }

    private fun sendVideo(action: ScreenAction) {
        if (allowsInput && state == State.Live) stream?.send(action)
    }

    private fun connect() {
        state = if (reconnectAttempt > 0) State.Reconnecting(reconnectAttempt) else State.Connecting
        if (video != null) return connectVideo(video)
        val c = RfbClient(
            onFrame = { bitmap -> scope.launch { frame = bitmap } },
            onServerInit = { name, w, h ->
                scope.launch {
                    desktopName = name
                    framebufferWidth = w
                    framebufferHeight = h
                }
            },
        )
        client = c
        val creds = credentials
        connectJob = scope.launch {
            try {
                val connected = withTimeoutOrNull(15_000L) {
                    withContext(Dispatchers.IO) { c.connect(source, wantsControl, creds) }
                }
                if (connected == null && client === c && !intentionalClose) {
                    stop()
                    state = State.Failed("Screen connection timed out. Check that the computer is awake and retry.")
                    return@launch
                }
                if (intentionalClose || client !== c) return@launch
                reconnectAttempt = 0
                state = State.Live
                withContext(Dispatchers.Default) { c.run() }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                if (!c.intentionallyClosed && client === c) handleFailure(e)
            }
        }
    }

    /** Reconnect with backoff (1 s → 30 s, [MAX_RECONNECT_ATTEMPTS] tries), or ask for a sign-in. */
    private fun handleFailure(error: Throwable) {
        if (intentionalClose) return
        connectJob?.cancel()
        connectJob = null
        client?.disconnect()
        client = null
        when (error) {
            is RfbException.CredentialsRequired -> {
                state = State.NeedsCredentials(error.needsUsername, null)
                return
            }
            is RfbException.AuthenticationFailed -> {
                val needsUsername = !credentials?.username.isNullOrEmpty()
                credentials = null
                state = State.NeedsCredentials(needsUsername, error.message)
                return
            }
            is RfbException.AccessRefused -> {
                state = State.Failed(error.message.orEmpty())
                return
            }
            else -> Unit
        }
        if (reconnectAttempt >= MAX_RECONNECT_ATTEMPTS) {
            state = State.Failed(error.message ?: "The desktop stream ended.")
            return
        }
        reconnectAttempt += 1
        state = State.Reconnecting(reconnectAttempt)
        val delayMs = minOf(30_000L, 1000L shl (reconnectAttempt - 1))
        reconnectJob = scope.launch {
            delay(delayMs)
            if (!intentionalClose) connect()
        }
    }

    // H.264 (contract section 7).

    private fun connectVideo(video: ComputerScreenSource) {
        val attempt = ++generation
        val c = ScreenStreamClient(
            checkNotNull(decoder), scope,
            onScreen = { w, h, readOnly ->
                scope.launch {
                    if (generation != attempt) return@launch
                    if (readOnly && wantsControl) video.onAccess(false)
                    framebufferWidth = w
                    framebufferHeight = h
                }
            },
            onFirstPicture = {
                scope.launch {
                    if (generation != attempt) return@launch
                    firstPictureJob?.cancel()
                    firstPictureAt = System.nanoTime()
                    state = State.Live
                }
            },
        )
        stream = c
        firstPictureAt = null
        connectJob = scope.launch {
            val end = try {
                val offered = withTimeoutOrNull(15_000L) { video.openVideo(c, wantsControl = !watchOnly, recheck = reconnectAttempt > 0) }
                if (generation != attempt) return@launch
                when (offered) {
                    null -> {
                        stop()
                        state = State.Failed("Screen connection timed out. Check that the computer is awake and retry.")
                        return@launch
                    }
                    false -> ScreenStreamEnd.Unavailable
                    true -> {
                        firstPictureJob = scope.launch {
                            delay(5_000L)
                            if (generation == attempt && firstPictureAt == null) fallBackToRfb(video)
                        }
                        withContext(Dispatchers.IO) { c.run() }
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                ScreenStreamEnd.Closed
            }
            if (generation == attempt) videoEnded(video, end)
        }
    }

    private fun closeVideo() {
        generation += 1
        firstPictureJob?.cancel()
        firstPictureJob = null
        connectJob?.cancel()
        connectJob = null
        stream?.disconnect()
        stream = null
        decoder?.release()
    }

    /** Once per viewing session: H.264 isn't coming, so use Screen Sharing. */
    private fun fallBackToRfb(video: ComputerScreenSource) {
        stop()
        state = State.Connecting
        video.rfbOnly = true
        video.restart()
    }

    private fun videoEnded(video: ComputerScreenSource, end: ScreenStreamEnd) {
        // Only a picture that lasted earns new tries.
        if (firstPictureAt?.let { System.nanoTime() - it >= 10_000_000_000L } == true) reconnectAttempt = 0
        closeVideo()
        when (end) {
            ScreenStreamEnd.Unavailable -> return fallBackToRfb(video)
            ScreenStreamEnd.PermissionNeeded -> {
                state = State.Failed("Screen Recording is off for Allternit on that Mac.")
                return
            }
            ScreenStreamEnd.TurnedOff -> {
                state = State.Failed("Live screen was turned off on that Mac.")
                return
            }
            ScreenStreamEnd.Gone -> {
                state = State.Failed("This computer is no longer available.")
                return
            }
            ScreenStreamEnd.ControlChanged -> if (!watchOnly) {
                watchOnly = true
                video.onAccess(false)
                return connect()
            }
            ScreenStreamEnd.Closed -> Unit
        }
        if (reconnectAttempt >= VIDEO_RETRIES_MS.size) {
            state = State.Failed("The screen stopped. Check that the computer is awake and online, then retry.")
            return
        }
        val delayMs = VIDEO_RETRIES_MS[reconnectAttempt]
        reconnectAttempt += 1
        state = State.Reconnecting(reconnectAttempt)
        reconnectJob = scope.launch {
            delay(delayMs)
            if (!intentionalClose) connect()
        }
    }

    companion object {
        const val MAX_RECONNECT_ATTEMPTS = 8
        /** The wait before each new try of a broken H.264 stream. */
        private val VIDEO_RETRIES_MS = longArrayOf(500, 1_000, 2_000, 4_000)
    }
}
