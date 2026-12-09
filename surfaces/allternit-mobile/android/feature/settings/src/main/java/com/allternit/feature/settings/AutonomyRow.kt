package com.allternit.feature.settings

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.padding
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.DeviceAuth
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

/*
 * Privacy > "How much agents do on their own" (Shell IA D2-15k; iOS twin D2-15j). One control, two stored levels: the
 * cloud's (cloud-api GET/PUT /api/v1/kernel/autonomy, flat {ok, level, set_at, consent_receipt_id}) and the paired
 * computer's (same path, over the relay). Changing it needs the phone's fingerprint, face or screen lock first.
 * Scope copy (D2-15d-scope): on the computer, Balanced and Hands-off skip the prompt inside the run's folder and for trusted hosts.
 */

/** One level: the API value and the words the person sees. */
internal data class AutonomyLevel(val api: String, val label: String, val detail: String)

internal object Autonomy {
    val LEVELS = listOf(
        AutonomyLevel("ask_first", "Ask first", "Agents check with you before they act."),
        AutonomyLevel("ask_risky", "Balanced", "Meant for routine work inside the folder an agent is working in."),
        AutonomyLevel("full", "Hands-off", "Meant for agents you trust to work on their own."),
    )

    const val TODAY = "On your computer, Balanced and Hands-off let agents change files in their run's project folder and call hosts you trust without asking. Other file changes and new hosts still ask."
    const val HOSTS_PATH = "/api/v1/kernel/trusted-hosts"
    const val HOSTS_EMPTY = "No trusted hosts yet. Approve a network call and choose Trust this host."
    const val HOSTS_NO_COMPUTER = "Trusted hosts are kept on your computer. Pair a computer to see them."
    const val ALWAYS_ASK = "Deploys, payments, client messages, secrets for a new host and irreversible actions always ask, at every level."
    const val NEEDS_LOCK = "Needs a screen lock on this phone. Set a PIN, pattern or password first, then you can change this."
    const val PATH = "/api/v1/kernel/autonomy"

    fun label(api: String?): String? = LEVELS.firstOrNull { it.api == api }?.label

    /** `level` from the flat reply, only when it is one of the three. */
    fun parseLevel(el: JsonElement?): String? {
        val v = ((el as? JsonObject)?.get("level") as? JsonPrimitive)?.contentOrNull
        return v?.takeIf { x -> LEVELS.any { it.api == x } }
    }

    /** Plain words for a failed change (nothing changed). */
    fun failure(status: Int, code: String?): String = when {
        code == "person_required" -> "Only you can change this, signed in on this phone."
        code == "presence_invalid" || code == "presence_not_confirmed" -> "Allternit couldn't confirm it's you. Try again."
        status == 401 -> "Your sign-in ran out. Sign in again, then try again."
        status == 403 -> "Only you can change this, signed in on this phone."
        else -> "That didn't go through. Nothing changed."
    }
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

/** One trusted host (GET /api/v1/kernel/trusted-hosts `hosts[]`). */
internal data class TrustedHost(val host: String, val addedAt: String?)

internal fun parseTrustedHosts(el: JsonElement?): List<TrustedHost> =
    (((el as? JsonObject)?.get("hosts")) as? kotlinx.serialization.json.JsonArray).orEmpty().mapNotNull { e ->
        val o = e as? JsonObject ?: return@mapNotNull null
        val h = (o["host"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
        TrustedHost(h, (o["added_at"] as? JsonPrimitive)?.contentOrNull)
    }

/** The Privacy row. */
@Composable
internal fun AutonomyRow(host: SettingsHost) {
    val context = LocalContext.current
    val activity = context.findActivity()
    val scope = rememberCoroutineScope()
    val secure = DeviceAuth.isDeviceSecure(context)
    var cloud by remember { mutableStateOf<String?>(null) }
    var computer by remember { mutableStateOf<String?>(null) }
    var computerPaired by remember { mutableStateOf(false) }
    var loaded by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var hosts by remember { mutableStateOf<List<TrustedHost>>(emptyList()) }
    var hostsMessage by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        val r = Net.cloud("GET", Autonomy.PATH)
        cloud = (r as? ApiResult.Ok)?.let { Autonomy.parseLevel(it.value) }
        if (r !is ApiResult.Ok) message = "Couldn't read this setting. Check your connection and try again."
        computerPaired = host.backend.relay.activeRuntimeId != null
        if (computerPaired) {
            computer = (host.backend.runtimeJson("GET", Autonomy.PATH) as? RuntimeCall.Ok)?.let { Autonomy.parseLevel(it.body) }
            when (val h = host.backend.runtimeJson("GET", Autonomy.HOSTS_PATH)) {
                is RuntimeCall.Ok -> hosts = parseTrustedHosts(h.body)
                else -> hostsMessage = "Couldn't read your trusted hosts. Try again in a moment."
            }
        }
        loaded = true
    }

    fun removeHost(h: TrustedHost) {
        val a = activity ?: return
        hostsMessage = null
        busy = true
        DeviceAuth.confirm(a, "Confirm it's you", "Stop trusting ${h.host}") { ok ->
            if (!ok) { busy = false; return@confirm }
            scope.launch {
                val path = Autonomy.HOSTS_PATH + "/" + java.net.URLEncoder.encode(h.host, "UTF-8")
                when (val r = host.backend.runtimeJson("DELETE", path)) {
                    is RuntimeCall.Ok -> hosts = hosts.filterNot { it.host == h.host }
                    RuntimeCall.NoComputer -> hostsMessage = "Your computer isn't connected. Nothing changed."
                    is RuntimeCall.Http -> hostsMessage = Autonomy.failure(r.status, r.code)
                    is RuntimeCall.Failed -> hostsMessage = "Your computer couldn't be reached. Nothing changed."
                }
                busy = false
            }
        }
    }

    fun change(to: AutonomyLevel) {
        val a = activity ?: return
        message = null
        busy = true
        DeviceAuth.confirm(a, "Confirm it's you", "Change how much agents do on their own to ${to.label}") { ok ->
            if (!ok) { busy = false; return@confirm }  // cancelled: no change
            scope.launch {
                val body = buildJsonObject { put("level", to.api) }
                // Cloud first. If it fails nothing changed, so the computer is left alone.
                when (val r = Net.cloud("PUT", Autonomy.PATH, body)) {
                    is ApiResult.HttpError -> message = Autonomy.failure(r.status, r.code)
                    is ApiResult.Ok -> {
                        cloud = Autonomy.parseLevel(r.value) ?: to.api
                        if (!computerPaired) {
                            message = "Saved for your Allternit Cloud. No computer is paired, so only the cloud level changed."
                        } else {
                            when (val c = host.backend.runtimeJson("PUT", Autonomy.PATH, body.toString())) {
                                is RuntimeCall.Ok -> { computer = Autonomy.parseLevel(c.body) ?: to.api; message = null }
                                RuntimeCall.NoComputer -> message = "Saved for your Allternit Cloud. Your computer isn't connected, so it still says ${Autonomy.label(computer) ?: "its old level"}."
                                is RuntimeCall.Http -> message = "Saved for your Allternit Cloud. Your computer didn't take it: ${Autonomy.failure(c.status, c.code)}"
                                is RuntimeCall.Failed -> message = "Saved for your Allternit Cloud. Your computer couldn't be reached, so it still says ${Autonomy.label(computer) ?: "its old level"}."
                            }
                        }
                    }
                    else -> message = "You're offline or Allternit couldn't be reached. Nothing changed."
                }
                busy = false
            }
        }
    }

    SLabel("How much agents do on their own")
    SCard {
        Autonomy.LEVELS.forEach { lv ->
            SRow(
                lv.label, "privacy_autonomy_${lv.api}",
                detail = lv.detail,
                value = if (cloud == lv.api) "On" else null,
                chevron = false,
                enabled = secure && loaded && !busy && activity != null && cloud != lv.api,
                onClick = { change(lv) },
            )
        }
    }
    SNote(Autonomy.TODAY, Modifier.padding(top = 4.dp))
    SNote(Autonomy.ALWAYS_ASK)
    if (!secure) SNote(Autonomy.NEEDS_LOCK)
    if (loaded && computerPaired && computer != null && computer != cloud) {
        SNote("Cloud: ${Autonomy.label(cloud) ?: "unknown"}. Your computer: ${Autonomy.label(computer)}.")
    }
    message?.let { SNote(it) }

    SLabel("Trusted hosts")
    if (!computerPaired) {
        if (loaded) SNote(Autonomy.HOSTS_NO_COMPUTER)
    } else if (loaded && hosts.isEmpty() && hostsMessage == null) {
        SNote(Autonomy.HOSTS_EMPTY)
    } else {
        SCard {
            hosts.forEach { h ->
                SRow(
                    h.host, "privacy_trusted_host_${h.host}",
                    detail = h.addedAt?.take(10),
                    value = "Remove",
                    chevron = false,
                    destructive = true,
                    enabled = secure && !busy && activity != null,
                    onClick = { removeHost(h) },
                )
            }
        }
    }
    hostsMessage?.let { SNote(it) }
}
