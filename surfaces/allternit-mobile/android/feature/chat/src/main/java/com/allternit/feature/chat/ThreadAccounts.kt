package com.allternit.feature.chat

import androidx.compose.runtime.*
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import java.io.IOException
import java.time.Instant
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.*
import okhttp3.HttpUrl

/** One login of a subscription tool (accounts contract). */
data class AccountInfo(
    val id: String,
    val label: String,
    val identity: String?,
    val authenticated: Boolean,
    val plan: String?,
    val usageState: String,
    val windows: List<AccountWindow>,
    val observedAt: Instant?,
    val source: String?,
) {
    val name: String get() = identity ?: label
}

data class AccountWindow(val id: String, val label: String, val usedRatio: Double, val resetAt: Instant?)

/** `GET agent-sessions/:id/accounts`, or the old `/subscriptions` shape mapped onto it. */
data class ThreadAccounts(
    val kind: String,
    val provider: String?,
    val tool: String,
    val canAdd: Boolean,
    val canSwitch: Boolean,
    val blocked: String?,
    val current: String?,
    val revision: String?,
    val paused: Boolean,
    val approaching: Boolean,
    val resetAt: Long?,
    val accounts: List<AccountInfo>,
    /** The server has no `/accounts` route yet. */
    val legacy: Boolean = false,
) {
    val currentAccount: AccountInfo? get() = accounts.firstOrNull { it.id == current }
    val others: List<AccountInfo> get() = accounts.filter { it.id != current && it.authenticated }
    val toolName: String get() = when (tool.removeSuffix("-cli")) {
        "claude" -> "Claude Code"
        "codex" -> "Codex"
        "kimi" -> "Kimi Code"
        "grok" -> "Grok"
        "qwen", "qwen-cli" -> "Qwen Code"
        else -> tool.replaceFirstChar { it.uppercase() }
    }
}

private const val UPDATE_NEEDED = "Update Allternit on that computer first."

/** Bumped by every switch, so the composer chip and the bot sheet read the same account. */
private val accountChanges = mutableIntStateOf(0)

class ThreadAccountsState internal constructor(
    private val backend: ChatBackend,
    private val sessionId: String,
    private val scope: CoroutineScope,
) {
    var view by mutableStateOf<ThreadAccounts?>(null)
        private set
    var loading by mutableStateOf(true)
        private set
    var failed by mutableStateOf(false)
        private set
    var switching by mutableStateOf(false)
        private set
    var switchError by mutableStateOf<String?>(null)
        private set

    /** Why the last read failed, when the server said something the person can act on. */
    var loadError by mutableStateOf<String?>(null)
        private set

    /** A switch answered 403: this is not a personal computer of the person's. */
    var forbidden by mutableStateOf(false)
        private set

    private fun url(leaf: String): HttpUrl = backend.v1("agent-sessions", sessionId, leaf)

    private suspend fun get(url: HttpUrl) =
        ApiCall.execute(backend.authedHttp, backend.mcpJson, ApiCall.request("GET", url, null), JsonObject.serializer())

    suspend fun load() {
        loading = true
        val result = get(url("accounts"))
        val next = when {
            result is ApiResult.Ok -> parseAccounts(result.value)
            result is ApiResult.HttpError && result.status == 404 -> loadLegacy()
            else -> null
        }
        loadError = if ((result as? ApiResult.HttpError)?.code == "gizzi_update_needed") UPDATE_NEEDED else null
        failed = next == null
        if (next != null) view = next
        loading = false
    }

    /** Old server: names only, and one quota reading, which belongs to the stock login ("main"). */
    private suspend fun loadLegacy(): ThreadAccounts? {
        val data = (get(url("subscriptions")) as? ApiResult.Ok)?.value ?: return null
        val provider = data.accountText("provider")
        val current = data.accountText("current")
        val names = (data["accounts"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
        val quota = if (provider != null && current == "main") {
            (get(backend.v1("providers", provider, "quota")) as? ApiResult.Ok)?.value?.get("quota") as? JsonObject
        } else null
        val accounts = names.map { name ->
            val own = quota?.takeIf { name == current }
            val windows = parseWindows(own)
            AccountInfo(
                id = name, label = name, identity = null, authenticated = true, plan = own?.accountText("plan"),
                usageState = if (windows.isEmpty()) "unavailable" else "ok", windows = windows, observedAt = null, source = null,
            )
        }
        return ThreadAccounts(
            kind = if (accounts.isEmpty()) "none" else "cli", provider = provider, tool = data.accountText("tool").orEmpty(),
            canAdd = false, canSwitch = accounts.size > 1, blocked = null, current = current, revision = data.accountText("revision"),
            paused = data.flag("paused"), approaching = data.flag("approaching"),
            resetAt = (data["resetAt"] as? JsonPrimitive)?.longOrNull, accounts = accounts, legacy = true,
        )
    }

    fun reload() {
        scope.launch { load() }
    }

    /** The status and body, because a 409 says why in `reason`, which [ApiResult] does not carry. Status 0 = no answer. */
    private suspend fun post(url: HttpUrl, body: String): Pair<Int, JsonObject?> = withContext(Dispatchers.IO) {
        try {
            backend.authedHttp.newCall(ApiCall.request("POST", url, body)).execute().use { response ->
                response.code to runCatching { backend.mcpJson.parseToJsonElement(response.body?.string().orEmpty()) as? JsonObject }.getOrNull()
            }
        } catch (e: IOException) {
            0 to null
        }
    }

    /** Moves this thread only. Never retried; a refusal reads the server again. */
    fun pick(id: String) {
        val shown = view ?: return
        val revision = shown.revision ?: return
        if (switching || forbidden || !shown.canSwitch || shown.blocked != null || id == shown.current) return
        switching = true
        switchError = null
        scope.launch {
            try {
                val body = buildJsonObject {
                    put(if (shown.legacy) "name" else "account", id)
                    put("revision", revision)
                    put("shareRecentText", true)
                }
                val (status, reply) = post(url(if (shown.legacy) "subscriptions" else "accounts"), body.toString())
                when {
                    status in 200..299 -> accountChanges.intValue += 1
                    status == 403 -> forbidden = true
                    else -> switchError = when {
                        reply?.accountText("error") == "gizzi_update_needed" -> UPDATE_NEEDED
                        reply?.accountText("reason") == "busy" -> "Wait for the reply to finish"
                        reply?.accountText("reason") == "stale_revision" -> "The list changed. Choose again."
                        reply?.accountText("reason") == "account_unavailable" -> "Sign in to that account again."
                        status == 0 || status == 502 || status == 503 -> "Couldn't reach that computer. Try again."
                        else -> "Could not switch. Check the login and try again."
                    }
                }
                load()
            } finally {
                switching = false
            }
        }
    }
}

/** Null for anything but a real thread. Reads again when a reply starts or ends and after a switch. */
@Composable
fun rememberThreadAccounts(backend: ChatBackend, sessionId: String?, busy: Boolean): ThreadAccountsState? {
    val scope = rememberCoroutineScope()
    val state = remember(backend, sessionId) {
        if (sessionId != null && sessionId.startsWith("ses_")) ThreadAccountsState(backend, sessionId, scope) else null
    }
    val changes = accountChanges.intValue
    LaunchedEffect(state, busy, changes) { state?.load() }
    return state
}

private fun JsonObject.accountText(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotEmpty() }
private fun JsonObject.flag(key: String): Boolean = (this[key] as? JsonPrimitive)?.booleanOrNull == true
private fun instant(text: String?): Instant? = text?.let { runCatching { Instant.parse(it) }.getOrNull() }

private fun parseWindows(source: JsonObject?): List<AccountWindow> =
    (source?.get("windows") as? JsonArray).orEmpty().mapNotNull { element ->
        val w = element as? JsonObject ?: return@mapNotNull null
        val ratio = (w["usedRatio"] as? JsonPrimitive)?.doubleOrNull ?: return@mapNotNull null
        val id = w.accountText("id").orEmpty()
        AccountWindow(id, w.accountText("label") ?: id, ratio.coerceIn(0.0, 1.0), instant(w.accountText("resetAt")))
    }

private fun parseAccounts(data: JsonObject): ThreadAccounts? {
    val kind = data.accountText("kind") ?: return null
    val accounts = (data["accounts"] as? JsonArray).orEmpty().mapNotNull { element ->
        val a = element as? JsonObject ?: return@mapNotNull null
        val id = a.accountText("id") ?: return@mapNotNull null
        val usage = a["usage"] as? JsonObject
        AccountInfo(
            id = id, label = a.accountText("label") ?: id, identity = a.accountText("identity"), authenticated = a.flag("authenticated"),
            plan = a.accountText("plan"), usageState = usage?.accountText("state") ?: "unavailable", windows = parseWindows(usage),
            observedAt = instant(usage?.accountText("observedAt")), source = usage?.accountText("source"),
        )
    }
    return ThreadAccounts(
        kind = kind, provider = data.accountText("provider"), tool = data.accountText("tool").orEmpty(), canAdd = data.flag("can_add"),
        canSwitch = data.flag("can_switch"), blocked = data.accountText("blocked"), current = data.accountText("current"),
        revision = data.accountText("revision"), paused = data.flag("paused"), approaching = data.flag("approaching"),
        resetAt = (data["resetAt"] as? JsonPrimitive)?.longOrNull, accounts = accounts,
    )
}
