package com.allternit.core.rfb

import android.content.Context
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import okhttp3.WebSocket
import java.io.IOException

/*
 * How a screen is reached. The API origin has no /ws/computers or /ws/bots: those sockets live on the user's own computer,
 * behind the runtime relay. A token is only good on the computer that signed it, and the control lease lives in that
 * computer's own database, so every call about one screen goes to one runtime id.
 */

/** What a computer said to a call. No answer at all is an [IOException] instead. */
sealed interface ScreenAnswer {
    data class Ok(val body: JsonElement) : ScreenAnswer
    /** [code] is the server's error code, such as `ask_required`. */
    data class Refused(val status: Int, val code: String?, val message: String?) : ScreenAnswer
}

/** Where the calls about a computer go. [ScreenAnswer.Refused] or an [IOException] with a sentence to show. */
interface ComputerRoute {
    /** [path] is relative to `/api/v1/`. */
    suspend fun send(method: String, path: String, body: String? = null, headers: Map<String, String> = emptyMap()): ScreenAnswer
}

/** The relay client. The feature modules implement it on the chat's, which this module can't see. */
interface ScreenRelay {
    /** The user's computers that can be asked, the one relayed calls go to now first. */
    suspend fun runtimeIds(): List<String>

    /** Throws [IOException], with a sentence to show, when that computer did not answer. */
    suspend fun call(runtimeId: String, method: String, path: String, body: String? = null, headers: Map<String, String> = emptyMap()): ScreenAnswer

    /**
     * An open socket to [path] there, or null. The callbacks come in order on the socket's own thread, possibly before this
     * returns.
     */
    suspend fun open(runtimeId: String, path: String, onText: (String) -> Unit, onBinary: (ByteArray) -> Unit, onEnd: () -> Unit): WebSocket?
}

/** Where an [RfbSession] connects. Every connection gets a new token. */
interface RfbSource {
    /** An open socket. The callbacks may come before this returns. Throws when there is none to give. */
    suspend fun open(wantsControl: Boolean, onBytes: (ByteArray) -> Unit, onEnd: () -> Unit): WebSocket
}

/**
 * Finds which of the user's computers knows a screen, and stays with it. The lists come from the cloud's default computer,
 * which can be another one than the relay picks here.
 */
private class ScreenRuntime(private val relay: ScreenRelay, pinned: String? = null) {
    @Volatile private var found: String? = pinned
    private val finding = Mutex()

    /** The computer that first had an answer to [question]. Once found it never changes, even when it stops answering. */
    suspend fun pin(question: suspend (runtimeId: String) -> Unit?): String? =
        found ?: finding.withLock { found ?: ask(question)?.first }

    /** The first computer with an answer to [question], and the answer. Null: every one that answered refused. */
    suspend fun <T : Any> ask(question: suspend (runtimeId: String) -> T?): Pair<String, T>? {
        val ids = (listOfNotNull(found) + relay.runtimeIds()).distinct()
        if (ids.isEmpty()) throw IOException("Your computer isn't responding. Open Allternit Desktop, then try again.")
        var silent: IOException? = null
        for (id in ids) {
            val answer = try { question(id) } catch (e: IOException) { silent = silent ?: e; null }
            if (answer != null) {
                found = id
                return id to answer
            }
        }
        silent?.let { throw it }
        return null
    }
}

private suspend fun ScreenRelay.openRfb(runtimeId: String, path: String, onBytes: (ByteArray) -> Unit, onEnd: () -> Unit): WebSocket =
    // The proxy only sends binary frames; a text frame is still RFB bytes on the wire.
    open(runtimeId, path, { onBytes(it.toByteArray(Charsets.UTF_8)) }, onBytes, onEnd) ?: throw RfbException.NotConnected()

/**
 * One computer's screen for one viewing session, H.264 or RFB: it outlives a change of control and the full-screen switch.
 * Status, lease, start, token and socket all go to the one computer it is pinned to (iOS ComputerScreenRoute), so a lease
 * taken here is the lease the screen's token is checked against.
 */
internal class ComputerScreenSource(
    private val context: Context, val computerId: String, private val relay: ScreenRelay,
    /** The computer the screen is known to be on; null finds it. */
    runtimeId: String? = null,
) : RfbSource, ComputerRoute {
    private val runtime = ScreenRuntime(relay, runtimeId)

    /** H.264 was given up for this viewing session. Never tried again in it. */
    var rfbOnly = false

    /** Asks the server afresh what this computer offers and connects to that. */
    var restart: () -> Unit = {}

    /** After control was asked for: whether the server gave it, or only lets this device watch. Any thread. */
    var onAccess: (Boolean) -> Unit = {}

    override suspend fun send(method: String, path: String, body: String?, headers: Map<String, String>): ScreenAnswer {
        var refused = ScreenAnswer.Refused(404, null, null)
        val id = home { if (refused.status == 404) refused = it } ?: return refused
        return relay.call(id, method, "/api/v1/$path", body, headers)
    }

    /** The computer that has this one in its database. The others answer 404. */
    private suspend fun home(onRefused: (ScreenAnswer.Refused) -> Unit = {}): String? = runtime.pin { id ->
        when (val status = relay.call(id, "GET", "/api/v1/computers/${ComputersApi.esc(computerId)}/status")) {
            is ScreenAnswer.Ok -> Unit
            is ScreenAnswer.Refused -> { onRefused(status); null }
        }
    }

    /** Connects [client]. False: this computer has no H.264 to give. [recheck] asks view status first. */
    suspend fun openVideo(client: ScreenStreamClient, wantsControl: Boolean, recheck: Boolean): Boolean {
        if (recheck) when (val view = ComputersApi.view(computerId, on = this)) {
            is ComputersApi.Result.Failed -> throw IOException(view.message)
            is ComputersApi.Result.Ok -> if (!view.value.offersStream(computerId)) return false
        }
        val (id, token) = mint(wantsControl) ?: return false
        val path = "${ComputerView.path(computerId, "stream")}?token=${ComputersApi.esc(token)}"
        client.attach(relay.open(id, path, client::onText, client::onBinary, client::onEnd) ?: throw IOException("no socket"))
        return true
    }

    override suspend fun open(wantsControl: Boolean, onBytes: (ByteArray) -> Unit, onEnd: () -> Unit): WebSocket {
        val (id, token) = mint(wantsControl)
            ?: throw RfbException.AccessRefused("This computer refused to show its screen. Reopen Computers and check the selected account.")
        return relay.openRfb(id, "${ComputerView.path(computerId, "vnc")}?token=${ComputersApi.esc(token)}", onBytes, onEnd)
    }

    /** The computer that knows this screen, and a token from it. */
    private suspend fun mint(wantsControl: Boolean): Pair<String, String>? {
        val id = home() ?: return null
        // Control moved between the lease read and now: watch instead.
        val grant = (if (wantsControl) mint(id, readOnly = false) else null) ?: mint(id, readOnly = true) ?: return null
        if (wantsControl) onAccess(grant.controls)
        return id to grant.token
    }

    private class Grant(val token: String, val controls: Boolean)

    private suspend fun mint(runtimeId: String, readOnly: Boolean): Grant? {
        val body = buildJsonObject { put("purpose", "vnc"); put("read_only", readOnly) }.toString()
        // The server gives a controlling token only to the device that holds the lease.
        val answer = relay.call(runtimeId, "POST", "/api/v1/computers/${ComputersApi.esc(computerId)}/ws-token", body, ComputersApi.deviceHeaders(context))
        val o = (answer as? ScreenAnswer.Ok)?.body as? JsonObject ?: return null
        val token = (o["token"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotEmpty() } ?: return null
        return Grant(token, controls = !readOnly && (o["read_only"] as? JsonPrimitive)?.booleanOrNull != true)
    }
}

/** A bot's desktop sandbox. Its status carries the socket path with a token that lasts five minutes, so it is read each time. */
class BotDesktopSource(private val relay: ScreenRelay, private val botId: String, private val sandboxId: String) : RfbSource {
    private val runtime = ScreenRuntime(relay)

    override suspend fun open(wantsControl: Boolean, onBytes: (ByteArray) -> Unit, onEnd: () -> Unit): WebSocket {
        val bot = ComputersApi.esc(botId)
        val query = if (sandboxId.isEmpty()) "" else "?sandbox_id=${ComputersApi.esc(sandboxId)}"
        val (id, path) = runtime.ask { id ->
            val status = (relay.call(id, "GET", "/api/v1/bots/$bot/desktop$query") as? ScreenAnswer.Ok)?.body as? JsonObject
            (status?.get("ws_url") as? JsonPrimitive)?.contentOrNull?.takeIf { it.startsWith("/ws/bots/$bot/desktop/vnc?") }
        } ?: throw RfbException.AccessRefused("This desktop isn't showing its screen. Check that it is running, then retry.")
        return relay.openRfb(id, path, onBytes, onEnd)
    }
}
