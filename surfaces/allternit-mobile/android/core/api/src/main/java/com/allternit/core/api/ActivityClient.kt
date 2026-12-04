package com.allternit.core.api

import android.app.Activity
import android.app.Application
import android.os.Bundle
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import okhttp3.HttpUrl
import okhttp3.OkHttpClient
import java.time.Instant

/**
 * Product activity (CONTRACT: handoffs/admin-console-split-2026-12-04, sections 1-3). Which features the
 * signed-in person uses, never what they write: fixed event names, fixed prop keys, short ids only.
 *
 * Rules, all enforced here:
 *  - Nothing is kept or sent until [attach] (signed in). [detach] flushes once, then clears the queue.
 *  - Nothing is kept or sent while `share_usage` is false (GET /api/v1/me/usage-prefs, cached 1 h, default true).
 *  - Names and prop keys are checked against the catalog; string values must match `^[a-z0-9._:-]+$` (64 max).
 *  - Batches of up to 50, every 30 s and when the app goes to the background; dropped after 3 failed tries.
 *  - [track] only appends to a list: it never blocks the UI thread or touches the network.
 */
object ActivityClient {
    private const val SURFACE = "android"
    private const val BATCH = 50
    private const val QUEUE_CAP = 500
    private const val FLUSH_EVERY_MS = 30_000L
    private const val PREFS_TTL_MS = 60 * 60 * 1000L
    private const val AWAY_MS = 30 * 60 * 1000L
    private val VALUE = Regex("^[a-z0-9._:-]+$")

    private val PROP_KEYS = setOf("step", "model_id", "count", "kind", "template_id", "decision", "harness", "command", "connector_id", "error_code", "plan_id", "limit_id", "link", "target_id")
    private val EVENTS = setOf(
        "signed_in", "app.opened", "onboarding.step", "onboarding.skipped", "chat.sent", "model.switched", "attachment.added",
        "bot.created", "bot.run", "routine.created", "approval.answered", "code.session_started", "gizzi.command", "computer.started",
        "aci.task_run", "artifact.created", "connector.connected", "connector.failed", "voice.session", "phone.linked", "meeting.joined",
        "plan.viewed", "checkout.started", "limit.reached", "error.shown", "deeplink.opened",
    )

    private class Event(val name: String, val at: String, val props: Map<String, Any>)

    private val lock = Any()
    private val queue = ArrayList<Event>()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile private var http: OkHttpClient? = null
    @Volatile private var base: HttpUrl? = null
    @Volatile private var version: String = "0"
    @Volatile private var sharing: Boolean = true
    @Volatile private var prefsAt: Long = 0L
    private var loop: Job? = null
    private var app: Application? = null
    private var started = 0
    private var lastOpenedAt = 0L
    private val callbacks = object : Application.ActivityLifecycleCallbacks {
        override fun onActivityStarted(activity: Activity) {
            synchronized(lock) { started++ }
            val now = System.currentTimeMillis()
            if (now - lastOpenedAt > AWAY_MS) { lastOpenedAt = now; track("app.opened") }
        }
        override fun onActivityStopped(activity: Activity) {
            val last = synchronized(lock) { started = (started - 1).coerceAtLeast(0); started == 0 }
            if (last) flush()
        }
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
        override fun onActivityResumed(activity: Activity) = Unit
        override fun onActivityPaused(activity: Activity) = Unit
        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
        override fun onActivityDestroyed(activity: Activity) = Unit
    }

    /** Signed in: start collecting. Safe to call again for the same session. */
    fun attach(application: Application, okHttp: OkHttpClient, cloudBaseUrl: HttpUrl, appVersion: String) {
        synchronized(lock) {
            http = okHttp
            base = cloudBaseUrl
            version = appVersion.lowercase().filter { it.isLetterOrDigit() || it == '.' || it == '-' }.ifEmpty { "0" }.take(32)
            if (app == null) {
                app = application
                application.registerActivityLifecycleCallbacks(callbacks)
                // The activity that is already on screen has been started before this call.
                started = 1
            }
            if (loop?.isActive != true) loop = scope.launch {
                refreshPrefs(force = true)
                while (true) { delay(FLUSH_EVERY_MS); flushNow() }
            }
        }
        val now = System.currentTimeMillis()
        if (now - lastOpenedAt > AWAY_MS) { lastOpenedAt = now; track("app.opened") }
    }

    /** Sign-out: send what is queued while the token still works, then forget everything. */
    suspend fun detach() {
        if (http != null) runCatching { flushNow() }
        synchronized(lock) {
            queue.clear()
            loop?.cancel(); loop = null
            http = null; base = null
            app?.unregisterActivityLifecycleCallbacks(callbacks); app = null
            started = 0
            prefsAt = 0L; sharing = true; lastOpenedAt = 0L
        }
    }

    /** An id made safe for a prop value: lowercase, `/` and other odd characters become `-`, 64 max. Ids only, never text. */
    fun id(raw: String?): String? = raw?.lowercase()?.replace(Regex("[^a-z0-9._:-]"), "-")?.trim('-')?.take(64)?.takeIf { it.isNotEmpty() }

    /** A catalog event with fixed props (strings, ints, booleans). Anything else is dropped. */
    fun track(event: String, vararg pairs: Pair<String, Any>) {
        val props = pairs.toMap()
        if (http == null || !sharing || event !in EVENTS) return
        val clean = HashMap<String, Any>()
        for ((k, v) in props) {
            if (k !in PROP_KEYS) continue
            when (v) {
                is Int, is Long, is Boolean -> clean[k] = v
                is String -> v.lowercase().takeIf { it.length <= 64 && VALUE.matches(it) }?.let { clean[k] = it }
            }
        }
        synchronized(lock) {
            if (queue.size >= QUEUE_CAP) queue.removeAt(0)
            queue += Event(event, Instant.now().toString().substringBefore('.').removeSuffix("Z") + "Z", clean)
        }
    }

    /** Starts a send now (background). */
    fun flush() { if (http != null) scope.launch { runCatching { flushNow() } } }

    /** Settings changed the switch: the cache follows, and turning it off empties the queue. */
    fun setSharing(on: Boolean) {
        sharing = on
        prefsAt = System.currentTimeMillis()
        if (!on) synchronized(lock) { queue.clear() }
    }

    private suspend fun refreshPrefs(force: Boolean = false) {
        val client = http ?: return
        val root = base ?: return
        if (!force && System.currentTimeMillis() - prefsAt < PREFS_TTL_MS) return
        val url = root.newBuilder().addPathSegments("api/v1/me/usage-prefs").build()
        val r = ApiCall.execute(client, ApiJson.default, ApiCall.request("GET", url, null), JsonElement.serializer())
        val on = ((r as? ApiResult.Ok)?.value as? JsonObject)?.get("share_usage")
        if (r is ApiResult.Ok) {
            sharing = (on as? JsonPrimitive)?.booleanOrNull ?: true
            prefsAt = System.currentTimeMillis()
            if (!sharing) synchronized(lock) { queue.clear() }
        }
    }

    private suspend fun flushNow() {
        refreshPrefs()
        val client = http ?: return
        val root = base ?: return
        val url = root.newBuilder().addPathSegments("api/v1/activity").build()
        while (sharing) {
            val batch = synchronized(lock) { queue.take(BATCH) }
            if (batch.isEmpty()) return
            val body = JsonObject(
                mapOf(
                    "surface" to JsonPrimitive(SURFACE),
                    "app_version" to JsonPrimitive(version),
                    "events" to JsonArray(batch.map { e ->
                        JsonObject(
                            mapOf(
                                "event" to JsonPrimitive(e.name),
                                "at" to JsonPrimitive(e.at),
                                "props" to JsonObject(e.props.mapValues { (_, v) ->
                                    when (v) { is Boolean -> JsonPrimitive(v); is Number -> JsonPrimitive(v); else -> JsonPrimitive(v.toString()) }
                                }),
                            ),
                        )
                    }),
                ),
            ).toString()
            var sent = false
            var tries = 0
            while (!sent && tries < 3) {
                sent = ApiCall.executeUnit(client, ApiJson.default, ApiCall.request("POST", url, body)) is ApiResult.Ok
                if (!sent) { tries++; if (tries < 3) delay(2_000L * tries) }
            }
            // Sent, or dropped after 3 tries (the contract never retries forever).
            synchronized(lock) { repeat(batch.size.coerceAtMost(queue.size)) { queue.removeAt(0) } }
            if (!sent) return
        }
    }
}
