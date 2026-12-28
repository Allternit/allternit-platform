package com.allternit.core.rfb

import com.allternit.core.api.ApiJson
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull

/*
 * The live screen as H.264, on the wire (docs/contracts/CONTRACT-computer-stream-2026-12-27.md sections 4-7,
 * iOS ScreenStreamProtocol.swift): JSON text both ways, video as binary messages. Pure values, no Android types.
 * [ScreenStreamClient] owns the socket.
 */

/** One binary message: a 12-byte header, then one Annex-B access unit, which starts at [HEADER] in [bytes]. */
internal class ScreenStreamFrame private constructor(val keyframe: Boolean, val number: Long, val bytes: ByteArray) {
    companion object {
        const val HEADER = 12
        /** The server's own limit. OkHttp sets none for what it receives. */
        const val MAX = 16 * 1024 * 1024

        fun read(bytes: ByteArray): ScreenStreamFrame? {
            if (bytes.size <= HEADER || bytes.size > MAX || bytes[0].toInt() != 1) return null
            // Bytes 8-11 are the sender's clock; nothing here needs it.
            val number = (4..7).fold(0L) { n, i -> (n shl 8) or (bytes[i].toLong() and 0xFF) }
            return ScreenStreamFrame(bytes[1].toInt() and 1 == 1, number, bytes)
        }
    }
}

/** Why a stream ended, when the server said so or the video stopped coming. */
internal enum class ScreenStreamEnd {
    ControlChanged, PermissionNeeded, Unavailable, Gone, TurnedOff,
    /** Any other close, or no video for 10 s: worth another try. */
    Closed,
}

/** One JSON message from the server. Unknown types and bad fields read as null. */
internal sealed interface ScreenStreamMessage {
    data class Hello(val width: Int, val height: Int, val readOnly: Boolean) : ScreenStreamMessage
    /** A hello for a version, codec or size this app can't show. */
    data object Unsupported : ScreenStreamMessage
    data class Screen(val width: Int, val height: Int) : ScreenStreamMessage
    data class Bye(val end: ScreenStreamEnd) : ScreenStreamMessage

    companion object {
        private const val MAX_TEXT = 4096
        private val SIDE = 1..16384

        fun read(text: String): ScreenStreamMessage? {
            if (text.length > MAX_TEXT) return null
            val o = runCatching { ApiJson.default.parseToJsonElement(text) }.getOrNull() as? JsonObject ?: return null
            fun string(key: String) = (o[key] as? JsonPrimitive)?.takeIf { it.isString }?.content
            fun value(key: String) = (o[key] as? JsonPrimitive)?.takeIf { !it.isString }
            val w = value("width")?.intOrNull?.takeIf { it in SIDE }
            val h = value("height")?.intOrNull?.takeIf { it in SIDE }
            return when (string("type")) {
                "hello" ->
                    if (value("v")?.intOrNull != 1 || string("codec") != "h264" || w == null || h == null) Unsupported
                    else Hello(w, h, value("readOnly")?.booleanOrNull ?: true)
                "screen" -> if (w == null || h == null) null else Screen(w, h)
                "bye" -> Bye(
                    when (string("reason")) {
                        "control_changed" -> ScreenStreamEnd.ControlChanged
                        "permission_needed" -> ScreenStreamEnd.PermissionNeeded
                        "sender_unavailable" -> ScreenStreamEnd.Unavailable
                        "computer_gone" -> ScreenStreamEnd.Gone
                        "turned_off" -> ScreenStreamEnd.TurnedOff
                        else -> ScreenStreamEnd.Closed
                    },
                )
                else -> null
            }
        }
    }
}

/**
 * Which frames may be decoded. After a gap or a decoder error nothing is, until the next keyframe, which may be the very
 * frame that shows the gap.
 */
internal class ScreenStreamGate {
    /** Ask = skip, and ask the server for a keyframe (at most once per 500 ms). */
    enum class Step { Show, Skip, Ask }

    private var last: Long? = null
    private var waiting = true
    private var askedAt: Long? = null

    fun receive(number: Long, keyframe: Boolean, nowMs: Long): Step {
        val gap = last?.let { number != (it + 1) and 0xFFFFFFFFL } ?: false
        last = number
        if (keyframe) {
            waiting = false
            return Step.Show
        }
        if (gap) waiting = true
        return if (waiting) ask(nowMs) else Step.Show
    }

    /** The decoder refused a frame. */
    fun broken(nowMs: Long): Step {
        waiting = true
        return ask(nowMs)
    }

    private fun ask(nowMs: Long): Step {
        askedAt?.let { if (nowMs - it < 500) return Step.Skip }
        askedAt = nowMs
        return Step.Ask
    }
}

/** What the views ask for. [Pointer.mask] is the RFB button mask: 1 left, 4 right, 8/16 one line up/down, 32/64 left/right. */
internal sealed interface ScreenAction {
    data class Pointer(val x: Int, val y: Int, val mask: Int) : ScreenAction
    data class Key(val keysym: Long, val down: Boolean) : ScreenAction
}

/**
 * [ScreenAction] as stream messages. RFB sends the state of the buttons, the stream sends each change, so this remembers
 * what is held. One per socket.
 */
internal class ScreenStreamInput {
    private var seq = 0
    private var held = 0
    private var at: Pair<Int, Int>? = null
    private val keys = linkedSetOf<Long>()

    /** True when [p] changes no button and turns no wheel, so a newer one may replace it. */
    fun isMove(p: ScreenAction.Pointer): Boolean = p.mask and BUTTONS == held && p.mask and WHEEL == 0

    fun messages(action: ScreenAction): List<String> = when (action) {
        is ScreenAction.Pointer -> buildList {
            // The pointer goes there first, then the button (contract section 10, item 10).
            if (at != action.x to action.y || isMove(action)) {
                at = action.x to action.y
                add(message("move", place()))
            }
            addAll(buttons(action.mask))
            fun bit(b: Int) = if (action.mask and b != 0) 1 else 0
            val dx = bit(64) - bit(32)
            val dy = bit(16) - bit(8)
            if (dx != 0 || dy != 0) add(message("scroll", "\"dx\":$dx,\"dy\":$dy," + place()))
        }
        is ScreenAction.Key -> {
            if (action.down) keys.add(action.keysym) else keys.remove(action.keysym)
            listOf(key(action.keysym, action.down))
        }
    }

    /** Lets go of everything this socket holds. */
    fun releaseAll(): List<String> {
        val up = buttons(0) + keys.map { key(it, false) }
        keys.clear()
        return up
    }

    private fun buttons(mask: Int): List<String> {
        val next = mask and BUTTONS
        val changed = held xor next
        held = next
        return listOf(1 to "left", 4 to "right").filter { (bit, _) -> changed and bit != 0 }.map { (bit, name) ->
            message("button", "\"button\":\"$name\",\"down\":${next and bit != 0}," + place())
        }
    }

    private fun place() = "\"x\":${at?.first ?: 0},\"y\":${at?.second ?: 0}"

    private fun key(keysym: Long, down: Boolean) = message("key", "\"keysym\":$keysym,\"down\":$down")

    private fun message(type: String, fields: String): String {
        seq += 1
        return "{\"type\":\"$type\",\"seq\":$seq,$fields}"
    }

    private companion object {
        const val BUTTONS = 1 or 4
        const val WHEEL = 8 or 16 or 32 or 64
    }
}
