package com.allternit.feature.shell.look

import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiConfig
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.feature.shell.ShellApi
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.longOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody

/** Why something is "Saved on this device" only. [StorageFull] and [Photo] concern photos; settings are saved. */
internal enum class LookDeviceReason { SignedOut, Offline, Unavailable, StorageFull, Photo }

internal sealed interface LookSyncState {
    data object Saved : LookSyncState
    data object Saving : LookSyncState
    data class OnDevice(val reason: LookDeviceReason) : LookSyncState
}

/**
 * Copies the Look between this phone and the account (allternit-ai look-sync.ts).
 *
 * - `GET  /api/v1/account/look`: the document or null.
 * - `PUT  /api/v1/account/look` `{ baseRev, doc }`: the saved document; 409's body is the current
 *   one (or null): merge and send again.
 * - `POST /api/v1/account/look/photos` (JPEG): `{ id }`; `GET` and `DELETE …/:id`.
 *
 * Nothing is uploaded until the person changes something. When the account cannot be reached, or
 * has no such route, the look keeps working here and goes up later ([state] says so).
 * [scope] runs on the main thread.
 */
internal class LookSync(private val store: LookStore, private val scope: CoroutineScope) {
    var state: LookSyncState by mutableStateOf(LookSyncState.Saved)
        private set
    /** Goes up each time the phone gets a connection, so a photo that failed to load can try again. */
    var connections: Int by mutableIntStateOf(0)
        private set

    private class Answer(val status: Int, val body: ByteArray) {
        val ok: Boolean get() = status in 200..299
        /** null when the body is not JSON. */
        fun json(): JsonElement? = runCatching { Json.parseToJsonElement(body.decodeToString()) }.getOrNull()
    }

    /** Ends a run. A null reason means the person changed, so nothing is reported. */
    private class Stop(val reason: LookDeviceReason?) : Exception("look sync stopped")

    private val client by lazy {
        // The shared client waits forever for a stream; these are short requests.
        ShellApi.okHttp.newBuilder().readTimeout(30, TimeUnit.SECONDS).callTimeout(90, TimeUnit.SECONDS).build()
    }
    private val who: String? get() = (store.user as? LookStore.User.Known)?.id
    private fun check(owner: String) { if (who != owner) throw Stop(null) }

    private suspend fun call(owner: String, method: String, path: String, body: RequestBody? = null): Answer {
        check(owner)
        val answer = try {
            withContext(Dispatchers.IO) {
                val url = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("api/v1/account/look$path").build()
                val token = AllternitAuth.tokenProvider.bearerToken() ?: throw Stop(LookDeviceReason.Unavailable)
                // The token must be this person's: read it first, then see who is signed in.
                if ((AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId != owner) throw Stop(null)
                val request = Request.Builder().url(url).header("Authorization", "Bearer $token").method(method, body).build()
                client.newCall(request).execute().use { Answer(it.code, it.body?.bytes() ?: ByteArray(0)) }
            }
        } catch (e: IOException) {
            check(owner)
            throw Stop(LookDeviceReason.Offline)
        }
        check(owner)
        return answer
    }

    /** The document in an answer; null when the account has none. A document this app cannot read stops the run, so it is never overwritten. */
    private fun document(answer: Answer): LookDoc? {
        val json = answer.json()
        if (json is JsonNull) return null
        val version = ((json as? JsonObject)?.get("v") as? JsonPrimitive)?.longOrNull
        if (version != 1L) throw Stop(LookDeviceReason.Unavailable)
        return LookDoc.from(json)
    }

    /** Photos the account refused in this session; tried again once a stored one is deleted. */
    private val refused = mutableMapOf<String, LookDeviceReason>()

    private suspend fun readFile(owner: String?, id: String): ByteArray? = withContext(Dispatchers.IO) { store.photos.get(owner, id) }

    /** Upload the photos only this phone has. True when one now has an account id. */
    private suspend fun uploadPhotos(owner: String): Boolean {
        var sent = false
        for (id in store.stored?.doc?.photos.orEmpty().mapNotNull { it.photoId }) {
            if (!isDevicePhoto(id) || id in refused) continue
            val jpeg = readFile(owner, id)
            check(owner)
            if (jpeg == null) {
                refused[id] = LookDeviceReason.Photo
                continue
            }
            val answer = call(owner, "POST", "/photos", jpeg.toRequestBody("image/jpeg".toMediaType()))
            if (!answer.ok) {
                refused[id] = when (answer.status) {
                    413, 409, 507 -> LookDeviceReason.StorageFull
                    400 -> LookDeviceReason.Photo
                    else -> throw Stop(LookDeviceReason.Unavailable)
                }
                continue
            }
            val stored = ((answer.json() as? JsonObject)?.get("id") as? JsonPrimitive)?.contentOrNull?.takeIf(::isPlainPhotoId)
                ?: throw Stop(LookDeviceReason.Unavailable)
            // False: removed here while it was uploading.
            if (store.photoUploaded(id, stored)) sent = true else call(owner, "DELETE", "/photos/$stored")
        }
        return sent
    }

    /**
     * Delete stored photos that left the list. Only once the account's own document no longer lists
     * them: another device may still show one until then.
     */
    private suspend fun deleteDropped(owner: String) {
        val stored = store.stored ?: return
        val listed = stored.before.photos.mapNotNull { it.photoId }.toSet()
        for (id in stored.drop) {
            if (id in listed) continue
            if (!isPlainPhotoId(id)) { store.forgetDropped(id); continue }
            val answer = call(owner, "DELETE", "/photos/$id")
            // Anything else stays on the list for the next run.
            if (!answer.ok && answer.status != 404) continue
            store.forgetDropped(id)
            refused.clear()
        }
    }

    private suspend fun push(owner: String) {
        val start = store.stored ?: return
        val known = start.before.photos.mapNotNull { it.photoId }.toSet()
        // Photos taken over from a signed-out look wait for the first real change.
        val changed = start.hasUnsentSettings || start.doc.photos.any { isDevicePhoto(it.photoId) && it.photoId !in known }
        repeat(6) {
            val stored = store.stored ?: return
            if (stored.hasUnsentSettings) {
                val base = stored.before
                val sent = lookToSend(stored.doc, base)
                val body = JsonObject(mapOf("baseRev" to JsonPrimitive(base.rev), "doc" to sent.toJson())).toString()
                val answer = call(owner, "PUT", "", body.toRequestBody("application/json; charset=utf-8".toMediaType()))
                when {
                    answer.status == 409 -> store.applyAccount(document(answer))
                    !answer.ok -> throw Stop(LookDeviceReason.Unavailable)
                    // Merged against what was sent: a change made meanwhile is kept and goes next.
                    else -> store.applyAccount(document(answer) ?: sent.copy(rev = base.rev + 1), against = sent)
                }
            } else {
                if (!LOOK_PHOTOS_SYNC) return
                deleteDropped(owner)
                if (!changed || !uploadPhotos(owner)) return
            }
        }
        // Other devices kept changing it. Whatever is left goes up next time.
        if (store.stored?.hasUnsentSettings == true) throw Stop(LookDeviceReason.Unavailable)
    }

    private suspend fun runOnce(pull: Boolean) {
        val owner = when (val user = store.user) {
            LookStore.User.Unknown -> return
            is LookStore.User.Known -> user.id ?: run { state = LookSyncState.OnDevice(LookDeviceReason.SignedOut); return }
        }
        try {
            if (pull) {
                val answer = call(owner, "GET", "")
                if (!answer.ok) throw Stop(LookDeviceReason.Unavailable)
                store.applyAccount(document(answer))
            }
            push(owner)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e !is Stop) Log.w("LookSync", "sync failed", e)
            val reason = if (e is Stop) e.reason else LookDeviceReason.Unavailable
            if (reason != null && who == owner) state = LookSyncState.OnDevice(reason)
            return
        }
        if (who != owner) return
        val waiting = store.stored?.doc?.photos.orEmpty().mapNotNull { it.photoId }.firstOrNull { isDevicePhoto(it) }
        state = when {
            waiting != null -> LookSyncState.OnDevice(refused[waiting] ?: LookDeviceReason.Photo)
            // Changed again while this ran: the next run is already waiting.
            saveJob?.isActive == true -> LookSyncState.Saving
            else -> LookSyncState.Saved
        }
    }

    // MARK: When it runs

    private val oneAtATime = Mutex()
    private var saveJob: Job? = null
    private var checkedAt = 0L

    /** Sync now, after any run already going. */
    fun sync(pull: Boolean = true) {
        scope.launch { oneAtATime.withLock { runOnce(pull) } }
    }

    /** A change was made here: send it once the person pauses. */
    fun edited() {
        if (who == null) { state = LookSyncState.OnDevice(LookDeviceReason.SignedOut); return }
        state = LookSyncState.Saving
        saveJob?.cancel()
        saveJob = scope.launch {
            delay(SAVE_DELAY_MS)
            // Not part of this job, so a later change cannot cancel a request on its way.
            sync(pull = false)
        }
    }

    /** The app may be about to close: do not wait out the delay. */
    fun flush() {
        if (saveJob?.isActive != true) return
        saveJob?.cancel()
        sync(pull = false)
    }

    /** The person changed, or the app is in front again. [force] skips the 30 second pause between checks. */
    fun recheck(force: Boolean) {
        val now = android.os.SystemClock.elapsedRealtime()
        if (!force && checkedAt != 0L && now - checkedAt < RECHECK_MS) return
        checkedAt = now
        sync()
    }

    fun connected() {
        connections++
        if (state == LookSyncState.OnDevice(LookDeviceReason.Offline)) recheck(force = true)
    }

    /** A new person: nothing refused before counts for them. */
    fun userChanged() {
        saveJob?.cancel()
        refused.clear()
        recheck(force = true)
    }

    // MARK: Showing a photo

    /** A photo in the list, from this phone or the account. Null when it cannot be had now. */
    suspend fun loadPhoto(id: String): ByteArray? {
        val known = store.user as? LookStore.User.Known ?: return null
        val local = readFile(known.id, id)
        val owner = known.id
        if (local != null || !LOOK_PHOTOS_SYNC || owner == null || isDevicePhoto(id) || !isPlainPhotoId(id)) return local
        return try {
            val answer = call(owner, "GET", "/photos/$id")
            if (!answer.ok) return null
            withContext(Dispatchers.IO) { store.photos.put(owner, id, answer.body) }
            check(owner)
            answer.body
        } catch (e: Stop) {
            null
        }
    }

    private companion object {
        const val SAVE_DELAY_MS = 800L
        const val RECHECK_MS = 30_000L
    }
}
