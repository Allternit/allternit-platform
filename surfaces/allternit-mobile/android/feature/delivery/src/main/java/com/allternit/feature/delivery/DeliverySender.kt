package com.allternit.feature.delivery

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.BroadcastReceiver
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Telephony
import android.telephony.SmsManager
import android.telephony.SubscriptionManager
import androidx.core.content.ContextCompat
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiClients
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.*
import org.json.JSONObject

/** Only compiled through :feature:delivery into nativeapp. No agent/RPC entry point and no generic SMS method. */
object DeliverySender {
    private var loop: Job? = null
    private val mutex = Mutex()
    private var generation = 0L
    private var receiver: BroadcastReceiver? = null
    private val recipients = mutableSetOf<String>() // enabled memory only
    private var recipientsAt = 0L
    private var enabled = false
    private var onShutdown: (() -> Unit)? = null
    private var store: DeliverySenderStore? = null
    private var app: Context? = null
    private var config: JSONObject? = null
    private val http by lazy { ApiClients.okHttp(AllternitAuth.tokenProvider).newBuilder().retryOnConnectionFailure(false).callTimeout(30, java.util.concurrent.TimeUnit.SECONDS).build() }
    var workspaceId: String? = null
        private set

    internal suspend fun api(method: String, path: String, body: JsonObject? = null, sender: Boolean = false, workspace: String? = workspaceId): ApiResult<JsonElement> {
        val requestGeneration = generation
        val url = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("api/v2/delivery").addPathSegments(path.substringBefore('?')).apply {
            if ('?' in path) encodedQuery(path.substringAfter('?'))
        }.build()
        val request = ApiCall.request(method, url, body?.toString()).newBuilder().apply {
            workspace?.let { header("X-Delivery-Workspace", it) }
            if (sender) {
                val c = config ?: return ApiResult.Network(java.io.IOException("Sender unavailable"))
                header("X-Delivery-Device-Id", c.getString("device"))
                header("X-Delivery-Sender-Token", c.getString("token"))
            }
        }.build()
        val response = ApiCall.executeJson(http, request)
        if (sender && requestGeneration == generation && response is ApiResult.HttpError && (response.status == 401 || (response.status in listOf(403,404) && !path.endsWith("/result")))) {
            DeliveryOutboxPoll.stop(); unlisten(); recipients.clear(); onShutdown?.invoke()
        }
        return response
    }
    internal fun start(context: Context, scope: CoroutineScope, shutdown: () -> Unit) {
        if (loop?.isActive == true) return
        val run = ++generation
        enabled = true
        onShutdown = shutdown
        app = context.applicationContext
        store = DeliverySenderStore(context.applicationContext)
        DeliveryOutboxPoll.onJobs = { jobs -> dispatch(jobs) }
        loop = scope.launch {
            try {
                while (isActive && enabled) {
                    val state = AllternitAuth.state.value as? AuthState.SignedIn
                    if (state == null) { clearLocal(); shutdown(); return@launch }
                    val saved = store!!.read()
                    if (saved.optString("user") != state.account.userId) { clearLocal(); shutdown(); return@launch }
                    if (!permitted(context, Manifest.permission.SEND_SMS) || !permitted(context, Manifest.permission.READ_PHONE_STATE) || !DeliveryBusinessSenderService.canNotify(context)) { shutdown(); return@launch }
                    if (config == null) config = saved
                    workspaceId = config!!.optString("workspace").takeIf { it.isNotEmpty() }
                    val ws = workspaceId
                    if (ws == null || saved.optString("token").isEmpty()) { shutdown(); return@launch }
                    if (ws != null && saved.optString("token").isNotEmpty()) {
                        val membership = DeliveryApi.workspaces()
                        if (generation != run || !enabled) return@launch
                        if (membership is ApiResult.Ok && membership.value.none { it.id == ws && it.role == "owner" }) {
                            clearLocal(); shutdown(); return@launch
                        }
                        if (membership is ApiResult.HttpError && membership.status in listOf(401,403,404)) { clearLocal(); shutdown(); return@launch }
                        if (membership is ApiResult.Ok) {
                            if (!selectedSimExists(config!!.getInt("sim"), sims(context).map { it.first })) { shutdown(); return@launch }
                            mutex.withLock { reconcile() }
                            DeliveryOutboxPoll.start(this)
                            if (!refreshRecipients()) { recipients.clear(); recipientsAt = 0 }
                            listen()
                        } else DeliveryOutboxPoll.stop()
                    }
                    delay(30_000)
                }
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { if (generation == run) shutdown() }
            finally { if (generation == run) { DeliveryOutboxPoll.stop(); unlisten(); recipients.clear(); config = null } }
        }
    }
    fun signOut(context: Context) { DeliveryBusinessSenderService.disable(context); stop(); DeliverySenderStore(context).clear(); OwnTexts.turnOff(context) }
    fun stop() { generation++; enabled = false; DeliveryOutboxPoll.stop(); loop?.cancel(); loop = null; unlisten(); recipients.clear(); config = null; workspaceId = null }
    private fun unlisten() { receiver?.let { runCatching { app?.unregisterReceiver(it) } }; receiver = null }
    private fun clearLocal() { DeliveryOutboxPoll.stop(); unlisten(); recipients.clear(); config = null; workspaceId = null; store?.clear() }
    internal suspend fun remove(context: Context): Boolean {
        val local = DeliverySenderStore(context)
        val ws = local.read().optString("workspace").takeIf(String::isNotEmpty)
        DeliveryBusinessSenderService.disable(context)
        stop()
        val r = api("DELETE", "sender-phone", workspace = ws)
        local.clear()
        return r is ApiResult.Ok
    }
    internal fun save(context: Context, user: String, workspace: String, device: String, sim: Int, token: String) {
        require(token.startsWith("dlsend_") && token.length == 71)
        DeliverySenderStore(context).write(JSONObject().put("user", user).put("workspace", workspace).put("device", device).put("sim", sim).put("token", token).put("journal", JSONObject()))
    }
    internal fun permitted(context: Context, permission: String) = ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED
    @SuppressLint("MissingPermission")
    internal fun sims(context: Context): List<Pair<Int, String>> {
        if (!permitted(context, Manifest.permission.READ_PHONE_STATE)) return emptyList()
        val manager = context.getSystemService(SubscriptionManager::class.java) ?: return emptyList()
        if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY_MESSAGING)) return emptyList()
        return runCatching { manager.activeSubscriptionInfoList.orEmpty().filter { info ->
            @Suppress("DEPRECATION")
            context.getSystemService(android.telephony.TelephonyManager::class.java)?.createForSubscriptionId(info.subscriptionId)?.isSmsCapable == true
        }.map { it.subscriptionId to "${it.displayName} (SIM ${it.simSlotIndex + 1})" } }.getOrDefault(emptyList())
    }
    private fun valid(c: JSONObject): Boolean = enabled && (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId == c.optString("user") && config === c
    private suspend fun result(id: String, outcome: String, code: String? = null): Boolean {
        val r = api("POST", "outbox/$id/result", buildJsonObject { put("outcome", outcome); code?.let { put("code", it) } }, true)
        val terminal = listOf("submitted", "failed", "unknown", "expired", "cancelled", "denied")
        if (r is ApiResult.Ok) return (r.value as? JsonObject)?.str("status") in terminal
        if (r is ApiResult.HttpError && r.status in listOf(403,409)) {
            // A claim request lost before reaching the server was reserved locally too.
            // Retire it only when an authenticated read confirms a terminal state.
            val read = api("GET", "messages/$id")
            return read is ApiResult.Ok && (read.value as? JsonObject)?.str("status") in terminal
        }
        return false
    }
    private suspend fun reconcile() {
        val c = config ?: return
        val journal = c.optJSONObject("journal") ?: JSONObject().also { c.put("journal", it) }
        DeliveryJournal.retireAcknowledged(journal, System.currentTimeMillis())
        for (id in journal.keys().asSequence().toList()) {
            val value = journal.optString(id)
            if (value == "done" || value.startsWith("done:")) continue
            val outcome = if (value == "submitted") "submitted" else "failed"
            val code = if (value.startsWith("failed:")) value.substringAfter(':') else "restart_ambiguous"
            if (!valid(c)) return
            if (result(id, outcome, if (outcome == "failed") code else null) && valid(c)) { journal.put(id, "done:${System.currentTimeMillis()}"); store!!.write(c) }
        }
    }
    @SuppressLint("MissingPermission")
    private suspend fun dispatch(jobs: List<OutboxJobRef>) {
      mutex.withLock {
        val context = app ?: return
        val c = config ?: return
        val journal = c.getJSONObject("journal")
        for (ref in jobs) {
            if (!valid(c) || !permitted(context, Manifest.permission.SEND_SMS)) { onShutdown?.invoke(); return }
            val sim = c.getInt("sim")
            val inventory = sims(context).map { it.first }
            if (!selectedSimExists(sim, inventory)) { onShutdown?.invoke(); return }
            // Durable BEFORE claim: losing the HTTP response is ambiguous too.
            if (!DeliveryJournal.reserve(journal, ref.id)) {
                if (journal.length() >= 5000) { onShutdown?.invoke(); return }
                continue
            }
            store!!.write(c)
            val claim = api("POST", "outbox/${ref.id}/claim", buildJsonObject {
                put("device_id", c.getString("device")); put("sim_subscription_id", sim)
                put("available_sims", buildJsonArray { inventory.take(16).forEach { id -> add(buildJsonObject { put("subscription_id", id); put("sms_capable", true) }) } })
            }, true)
            if (!valid(c)) return
            if (claim !is ApiResult.Ok) continue // never reclaim, even on HTTP/network failure
            val job = claim.value as? JsonObject ?: continue
            if (job.str("id") != ref.id || job["sim_subscription_id"]?.jsonPrimitive?.intOrNull != sim) continue
            var code: String? = when {
                !valid(c) || !permitted(context, Manifest.permission.SEND_SMS) -> "permission_denied"
                !selectedSimExists(sim, sims(context).map { it.first }) -> "sim_unavailable"
                job.str("to")?.matches(Regex("\\+[1-9][0-9]{7,14}")) != true -> "invalid_recipient"
                job.str("body").isNullOrBlank() || job.str("body_hash").isNullOrBlank() || !runCatching { java.time.Instant.parse(job.str("expires_at")).isAfter(java.time.Instant.now()) }.getOrDefault(false) -> "service_unavailable_before_submit"
                else -> null
            }
            if (code == null) {
                // No suspension from final guards through invocation + durable result. Any exception is unknown.
                try {
                    @Suppress("DEPRECATION") val manager = SmsManager.getSmsManagerForSubscriptionId(sim)
                    val parts = manager.divideMessage(job.str("body")!!)
                    manager.sendMultipartTextMessage(job.str("to")!!, null, parts, null, null)
                    journal.put(ref.id, "submitted") // submitted to service, never claims delivered
                } catch (_: Exception) { journal.put(ref.id, "unknown") }
            } else journal.put(ref.id, "failed:$code")
            store!!.write(c)
            // Reconciliation reports the persisted outcome. Never repeats SMS if reporting fails.
            reconcile()
        }
    }
    }
    private suspend fun refreshRecipients(): Boolean {
        val c = config ?: return false
        val nextSet = mutableSetOf<String>()
        var after: String? = null
        repeat(50) { // max 10,000; incomplete pages fail closed
            val suffix = after?.let { "?after=" + java.net.URLEncoder.encode(it, "UTF-8") }.orEmpty()
            val r = api("GET", "outbox/recipients$suffix", sender = true)
            if (!valid(c) || r !is ApiResult.Ok) return false
            val body = r.value as? JsonObject ?: return false
            (body["recipients"] as? JsonArray).orEmpty().forEach { value -> (value as? JsonPrimitive)?.content?.let { nextSet.add(it) } }
            val cursor = body.str("next")
            if (cursor == null) { recipients.clear(); recipients.addAll(nextSet); recipientsAt = System.currentTimeMillis(); return true }
            if (cursor == after) return false
            after = cursor
        }
        return false
    }
    /** Normalize on-device using the selected SIM country; unknown sources never leave the phone. */
    @SuppressLint("MissingPermission")
    internal fun inboundNumber(context: Context, raw: String, sim: Int): String? {
        if (raw.matches(Regex("\\+[1-9][0-9]{7,14}"))) return raw
        return runCatching {
            val phone = context.getSystemService(android.telephony.TelephonyManager::class.java)?.createForSubscriptionId(sim) ?: return@runCatching null
            val country = phone.simCountryIso.orEmpty().ifBlank { phone.networkCountryIso.orEmpty() }.uppercase(java.util.Locale.ROOT)
            country.takeIf { it.length == 2 }?.let { android.telephony.PhoneNumberUtils.formatNumberToE164(raw, it) }
        }.getOrNull()
    }
    private fun listen() {
        val context = app ?: return
        if (receiver != null || !permitted(context, Manifest.permission.RECEIVE_SMS)) return
        receiver = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context, intent: Intent) {
                if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION) return
                val c = config ?: return
                if (!permitted(ctx, Manifest.permission.RECEIVE_SMS)) return
                if (!valid(c) || System.currentTimeMillis() - recipientsAt > 60_000) return
                val sub = intent.getIntExtra("android.telephony.extra.SUBSCRIPTION_INDEX", intent.getIntExtra("subscription", SubscriptionManager.INVALID_SUBSCRIPTION_ID))
                if (sub != c.optInt("sim", -1)) return
                val parts = Telephony.Sms.Intents.getMessagesFromIntent(intent)
                val raw = parts.firstOrNull()?.originatingAddress ?: return
                val from = inboundNumber(ctx, raw, sub) ?: return
                // Exact E.164 match only. No unknown source is ever uploaded to ask for a match.
                if (from !in recipients || parts.any { it.originatingAddress?.let { address -> inboundNumber(ctx, address, sub) } != from }) return
                val kind = classifyDeliveryReply(parts.joinToString("") { it.messageBody.orEmpty() })
                val receivedAt = java.time.Instant.ofEpochMilli(parts.maxOf { it.timestampMillis }).toString()
                val pending = goAsync()
                val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
                scope.launch {
                    try {
                        if (valid(c)) api("POST", "outbox/inbound", buildJsonObject {
                            put("from_e164", from); put("kind", kind); put("at", receivedAt)
                        }, true)
                    } finally { pending.finish(); scope.cancel() }
                }
            }
        }
        ContextCompat.registerReceiver(context, receiver, IntentFilter(Telephony.Sms.Intents.SMS_RECEIVED_ACTION), "android.permission.BROADCAST_SMS", null, ContextCompat.RECEIVER_EXPORTED)
    }
}
