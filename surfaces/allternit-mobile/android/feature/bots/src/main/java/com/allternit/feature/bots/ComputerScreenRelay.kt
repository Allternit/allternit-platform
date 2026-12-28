package com.allternit.feature.bots

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import com.allternit.core.rfb.ScreenAnswer
import com.allternit.core.rfb.ScreenRelay
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RelayPick
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.RuntimeSocketOpen
import okhttp3.WebSocket
import java.io.IOException

/** The chat's relay, as a live screen needs it (ACI Computers, a bot's computers and its desktop). */
@Composable
fun rememberScreenRelay(backend: ChatBackend): ScreenRelay = remember(backend) { ChatScreenRelay(backend) }

private class ChatScreenRelay(private val backend: ChatBackend) : ScreenRelay {
    override suspend fun runtimeIds(): List<String> {
        val picked = (backend.relay.resolve() as? RelayPick.Computer)?.runtimeId
        return (listOfNotNull(picked) + backend.relay.onlineRuntimeIds).distinct()
    }

    override suspend fun call(runtimeId: String, method: String, path: String, body: String?, headers: Map<String, String>): ScreenAnswer =
        when (val r = backend.runtimeJson(method, path, body, runtimeId, headers)) {
            is RuntimeCall.Ok -> ScreenAnswer.Ok(r.body)
            is RuntimeCall.Http -> ScreenAnswer.Refused(r.status, r.code, r.message)
            RuntimeCall.NoComputer -> throw IOException("Your computer isn't responding. Open Allternit Desktop, then try again.")
            is RuntimeCall.Failed -> throw IOException(r.message)
        }

    override suspend fun open(
        runtimeId: String, path: String, onText: (String) -> Unit, onBinary: (ByteArray) -> Unit, onEnd: () -> Unit,
    ): WebSocket? = (backend.openRuntimeSocket(path, onText, onBinary, onEnd, runtimeId) as? RuntimeSocketOpen.Opened)?.socket
}
