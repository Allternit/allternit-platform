package com.allternit.core.api

import android.os.SystemClock
import java.time.Instant
import java.time.OffsetDateTime
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.*
import okhttp3.OkHttpClient
import okhttp3.Request

/** Only a complete server receipt grants Undo. The original request pins the owning runtime/account route. */
data class DeleteReceipt(val id: String, val kind: String, val name: String, val windowMillis: Long) {
    companion object {
        fun parse(body: String): DeleteReceipt? {
            val o = runCatching { ApiJson.default.parseToJsonElement(body) as? JsonObject }.getOrNull() ?: return null
            fun str(k: String) = (o[k] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() }
            fun time(k: String): Long? = str(k)?.let { raw ->
                raw.toLongOrNull()?.let { if (it < 10_000_000_000L) it * 1000 else it }
                    ?: runCatching { Instant.parse(raw).toEpochMilli() }.getOrNull()
                    ?: runCatching { OffsetDateTime.parse(raw).toInstant().toEpochMilli() }.getOrNull()
            }
            val id = str("id") ?: return null
            val kind = str("kind")?.takeIf { it in setOf("project", "thread", "session", "chat", "bot", "file", "artifact", "routine", "template", "pad_tile_template", "space") } ?: return null
            val deleted = time("deleted_at") ?: return null
            val until = time("undo_until") ?: return null
            if ((time("purge_at") ?: return null) <= deleted || until <= deleted) return null
            return DeleteReceipt(id, kind, str("name") ?: kind, (until - deleted).coerceAtMost(10_000))
        }
    }
}

data class UndoDeletion(val token: String, val receipt: DeleteReceipt, val deadline: Long, val restoring: Boolean = false, val error: String? = null)

/** App-owned jobs survive navigation. Nothing is scheduled to delete later; a receipt is already server-deleted. */
object DeletionReceipts {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val state = MutableStateFlow<List<UndoDeletion>>(emptyList())
    val pending = state.asStateFlow()
    private val changes = MutableStateFlow(0L)
    val revision = changes.asStateFlow()
    private val activeDeletes = mutableSetOf<String>()
    private val deletingState = MutableStateFlow(0)
    val deleting = deletingState.asStateFlow()
    fun begin(request: Request): String? {
        if (request.method != "DELETE" && request.tag(NativeDeleteRequest::class.java) == null) return null
        return synchronized(this) { UUID.randomUUID().toString().also { activeDeletes += it; deletingState.value = activeDeletes.size } }
    }
    @Synchronized fun finish(token: String?) { if (token != null) { activeDeletes.remove(token); deletingState.value = activeDeletes.size } }
    private val restores = mutableMapOf<String, suspend () -> ApiResult<Unit>>()

    private var accountEpoch = 0L
    @Synchronized fun epoch() = accountEpoch
    @Synchronized fun clear() { accountEpoch++; state.value = emptyList(); restores.clear(); activeDeletes.clear(); deletingState.value = 0 }
    @Synchronized fun changed() { changes.value += 1 }

    /** Called only for successful responses. Never treats 204, malformed JSON or a guessed kind/id as a receipt. */
    fun observe(client: OkHttpClient, request: Request, body: String, expectedEpoch: Long) {
        val receipt = DeleteReceipt.parse(body) ?: return
        val restore = DeleteRestoreRequest.from(request, receipt) ?: return
        if (request.tag(DeferredDeleteConfirmed::class.java) != null) {
            // This UI already supplied its one ten-second pre-commit cancellation window.
            // Retention comes from this real receipt; restoration remains in Recently deleted, without another timed Undo.
            synchronized(this) { if (accountEpoch == expectedEpoch) changes.value += 1 }
            return
        }
        val token = UUID.randomUUID().toString()
        synchronized(this) {
            if (accountEpoch != expectedEpoch) return
            restores[token] = { ApiCall.executeUnit(client, ApiJson.default, restore) }
            state.value = state.value.filter { old ->
                val keep = old.restoring || old.deadline > SystemClock.elapsedRealtime()
                if (!keep) restores.remove(old.token)
                keep
            } + UndoDeletion(token, receipt, SystemClock.elapsedRealtime() + receipt.windowMillis)
            changes.value += 1
        }
    }

    fun restore(token: String) {
        val expectedEpoch = epoch()
        val action = synchronized(this) {
            val item = state.value.firstOrNull { it.token == token } ?: return
            if (item.restoring || (item.error == null && SystemClock.elapsedRealtime() > item.deadline)) return
            val action = restores[token] ?: return
            state.value = state.value.map { if (it.token == token) it.copy(restoring = true, error = null) else it }
            action
        }
        scope.launch {
            if (epoch() != expectedEpoch) return@launch
            val result = action()
            synchronized(this@DeletionReceipts) {
                if (accountEpoch != expectedEpoch) return@synchronized
                if (result is ApiResult.Ok) {
                    restores.remove(token); state.value = state.value.filterNot { it.token == token }; changes.value += 1
                } else state.value = state.value.map { if (it.token == token) it.copy(restoring = false, error = "Couldn't restore. Check your connection and retry, or open Recently deleted.") else it }
            }
        }
    }

    @Synchronized fun dismiss(token: String) {
        if (state.value.any { it.token == token && it.restoring }) return
        restores.remove(token); state.value = state.value.filterNot { it.token == token }
    }
}
