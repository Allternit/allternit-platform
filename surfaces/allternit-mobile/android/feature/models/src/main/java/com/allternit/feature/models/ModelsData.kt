package com.allternit.feature.models

import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.api.NoComputerRule
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.str
import com.allternit.feature.billing.CloudModelsEntitlement
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import java.math.BigDecimal
import java.math.RoundingMode
import java.net.URLEncoder
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.concurrent.TimeUnit

/*
 * Models data (iOS FreeweightsClient + ComputerModelPullClient + the runtime model list).
 * Freeweights is a public site, so it is read with a plain client that never carries the account token.
 */

/** One catalog row (iOS FreeweightsCatalogRow, the fields the screens show). */
data class FwRow(
    val id: String,
    val displayName: String?,
    val section: String?,
    val license: String?,
    val params: Long?,
    val totalSize: Long?,
    val formats: List<String>,
    val note: String?,
) {
    val name: String get() = displayName?.takeIf { it.isNotBlank() } ?: id.substringAfterLast('/')
    val publisher: String get() = id.substringBefore('/', "")
    val mono: String get() = name.filter { it.isLetterOrDigit() }.take(2).uppercase().ifEmpty { "AI" }
}

sealed interface FwLoad<out T> {
    data class Live<T>(val value: T) : FwLoad<T>
    data class Down(val reason: String) : FwLoad<Nothing>
}

object FreeweightsApi {
    private const val SITE = "https://freeweights.allternit.com"
    private val http: OkHttpClient by lazy { OkHttpClient.Builder().connectTimeout(15, TimeUnit.SECONDS).readTimeout(30, TimeUnit.SECONDS).build() }

    fun pageUrl(id: String) = "$SITE/$id"

    private suspend fun get(url: String): FwLoad<JsonElement> = withContext(Dispatchers.IO) {
        try {
            http.newCall(Request.Builder().url(url).header("Accept", "application/json").build()).execute().use { r ->
                val body = r.body?.string().orEmpty()
                if (r.isSuccessful) FwLoad.Live(Json.parseToJsonElement(body))
                else FwLoad.Down(if (r.code == 404) "Not in the catalog" else "Freeweights answered ${r.code}")
            }
        } catch (e: Exception) {
            FwLoad.Down("Freeweights isn't reachable. Check your connection.")
        }
    }

    /** `GET /api/catalog`: every row in the catalog's own order. */
    suspend fun catalog(): FwLoad<List<FwRow>> = when (val r = get("$SITE/api/catalog")) {
        is FwLoad.Down -> r
        is FwLoad.Live -> FwLoad.Live(r.value.listUnder("models").mapNotNull { o ->
            val id = o.str("id") ?: return@mapNotNull null
            FwRow(
                id = id, displayName = o.str("display_name"), section = o.str("section"), license = o.str("license_id"),
                params = o.num("params")?.toLong(), totalSize = o.num("total_size")?.toLong(),
                formats = (o["formats"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.content }.orEmpty(), note = o.str("note"),
            )
        })
    }

    /** `GET /api/models?sort=rank&search=`: the ranked search (Everything). Returns ids in order. */
    suspend fun search(query: String, limit: Int = 60): FwLoad<List<String>> {
        val q = if (query.isBlank()) "" else "&search=" + URLEncoder.encode(query.trim(), "UTF-8")
        return when (val r = get("$SITE/api/models?sort=rank&limit=$limit$q")) {
            is FwLoad.Down -> r
            is FwLoad.Live -> FwLoad.Live(r.value.listUnder("models", "items").mapNotNull { it.str("id") })
        }
    }
}

/** A pull on the user's computer (iOS ComputerModelStatus). */
data class PullStatus(val id: String, val status: String)

/** iOS ComputerModelPullClient: `local-engine/models/download` and `local-engine/models` on the API origin. */
object ComputerPullApi {
    private fun url(path: String): String = LibraryNet.config.apiBaseUrl.toString().trimEnd('/').removeSuffix("/v1").trimEnd('/') + "/local-engine/" + path

    suspend fun start(repoId: String): Pair<PullStatus?, String?> {
        val body = buildJsonObject { put("repo_id", repoId); put("revision", "main") }
        val req = ApiCall.request("POST", url("models/download").toHttpUrl(), body.toString())
        return when (val r = ApiCall.execute(LibraryNet.okHttp, ApiJson.default, req, JsonElement.serializer())) {
            is ApiResult.Ok -> {
                val o = r.value as? JsonObject
                (o.str("id") ?: o.str("model_id"))?.let { PullStatus(it, o.str("status") ?: "queued") to null } ?: (null to "Your computer didn't start the download.")
            }
            is ApiResult.HttpError -> null to (if (r.status == 428 || r.code == "compute_required") "Connect a computer first: the download goes to it." else r.friendly("send the download"))
            else -> null to r.friendly("send the download")
        }
    }

    suspend fun status(id: String): PullStatus? {
        val req = ApiCall.request("GET", url("models").toHttpUrl(), null)
        val r = ApiCall.execute(LibraryNet.okHttp, ApiJson.default, req, JsonElement.serializer())
        return (r as? ApiResult.Ok)?.value.listUnder("models").firstOrNull { it.str("id") == id }?.let { PullStatus(id, it.str("status").orEmpty()) }
    }

    fun label(status: String): String = when (status) {
        "ready", "completed", "done" -> "Ready on your computer"
        "failed", "error" -> "The download failed"
        "queued" -> "Waiting to start"
        else -> "Downloading"
    }
}

/** A model the runtime lists (`GET /api/v1/models`, the composer's source). */
data class RuntimeModelRow(val id: String, val name: String)

suspend fun runtimeModels(): List<RuntimeModelRow> =
    (LibraryNet.get("models") as? ApiResult.Ok)?.value.listUnder("models", "items").mapNotNull { o ->
        val id = o.str("id") ?: return@mapNotNull null
        RuntimeModelRow(id, o.str("name") ?: o.str("displayName") ?: id)
    }

// MARK: - Models & providers: what each model costs, and who pays for it

internal const val CLOUD_PROVIDER = "allternit"

/** Shown for a value nobody reported. Never a zero. */
internal const val NOT_KNOWN = "–"

/** US dollars per 1 million tokens: 3.0 is `$3.00`, 0.075 is `$0.075`, 0.11249999999999999 is `$0.1125`. */
internal fun formatUsdPer1M(value: Double?): String {
    if (value == null || !value.isFinite() || value < 0) return NOT_KNOWN
    if (value == 0.0) return "$0.00"
    if (value < 0.00005) return "<$0.0001"
    if (value >= 1) return String.format(Locale.US, "$%.2f", value)
    var text = BigDecimal.valueOf(value).setScale(4, RoundingMode.HALF_UP).toPlainString()
    while (text.endsWith('0') && text.length - text.indexOf('.') > 3) text = text.dropLast(1)
    return "$$text"
}

internal fun formatContext(tokens: Long?): String = tokens?.takeIf { it > 0 }?.let { String.format(Locale.US, "%,d", it) } ?: NOT_KNOWN

internal enum class CostKind(val subLabel: String) {
    Cloud("Credits"), Subscription("Subscription"), ApiKey("API key"), Local("Your computer")
}

internal data class CostModelRow(
    /** `<provider>/<model>`, the id a chat uses. */
    val id: String,
    val name: String,
    val context: Long? = null,
    val inputPer1M: Double? = null,
    val outputPer1M: Double? = null,
    /** Cloud rows: the model's maker ("Anthropic") when the catalog names it. */
    val vendor: String? = null,
    /** Cloud rows: the catalog provider the credits lock is keyed on. */
    val catalogProvider: String? = null,
    val isDefault: Boolean = false,
) {
    val isPriced: Boolean get() = inputPer1M != null && outputPer1M != null && !(inputPer1M == 0.0 && outputPer1M == 0.0)

    fun isPick(selected: String?, provider: String): Boolean = selected != null && (selected == id || selected == "$provider/$id")
}

internal data class CostProvider(
    val id: String,
    val name: String,
    val kind: CostKind,
    /** Null when the sign-in check didn't answer. */
    val authenticated: Boolean? = null,
    /** `auth/status` status: ok, missing, unknown, not_required, not_installed. */
    val status: String? = null,
    /** Null when the provider list didn't load, which is not the same as having no models. */
    val models: List<CostModelRow>? = null,
    val inUse: Boolean = false,
)

internal val CloudCostProvider = CostProvider(CLOUD_PROVIDER, "Allternit Cloud", CostKind.Cloud, inUse = true)

/** `GET {cloud}/v1/models`: public, so it loads signed out and with no computer. Retail prices only. */
internal fun parseCloudCostRows(body: JsonObject): List<CostModelRow> = body.list("data").mapNotNull { o ->
    val alias = o.str("id")?.trim()?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
    if (o.bool("hidden") == true || o.str("lane") == "open") return@mapNotNull null
    // The catalog names a model "Anthropic: Claude Sonnet 5.5".
    val full = o.str("name")?.takeIf { it.isNotBlank() } ?: alias
    val pricing = o.child("pricing")
    CostModelRow(
        id = "$CLOUD_PROVIDER/$alias", name = full.substringAfter(": "), context = o.num("context_length")?.toLong(),
        inputPer1M = pricing.num("input_per_1m_usd"), outputPer1M = pricing.num("output_per_1m_usd"),
        vendor = full.substringBefore(": ", "").takeIf { it.isNotEmpty() }, catalogProvider = o.str("provider"), isDefault = o.bool("default") == true,
    )
}.distinctBy { it.id }

/** Null when the catalog couldn't be read or has no rows. */
internal suspend fun loadCloudCostRows(): List<CostModelRow>? {
    val url = LibraryNet.config.cloudBaseUrl.newBuilder().addPathSegments("v1/models").build()
    val r = withTimeoutOrNull(20_000) { ApiCall.execute(LibraryNet.okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonObject.serializer()) }
    return (r as? ApiResult.Ok)?.value?.let { parseCloudCostRows(it) }?.takeIf { it.isNotEmpty() }
}

internal data class CloudCredits(val balanceUsd: Double, val cloudModels: CloudModelsEntitlement?)

/** Null when the answer carries no balance, so a bad read never shows as "None left". */
internal fun parseCloudCredits(body: JsonElement?): CloudCredits? {
    val o = body as? JsonObject ?: return null
    val balance = o.num("balance_usd")?.takeIf { it.isFinite() } ?: return null
    val gate = o.child("cloud_models")?.let { g ->
        CloudModelsEntitlement(
            allowed = g.bool("allowed") ?: true, reason = g.str("reason"),
            byokProviders = (g["byok_providers"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.content },
        )
    }
    return CloudCredits(balance, gate)
}

internal suspend fun loadCloudCredits(): CloudCredits? =
    parseCloudCredits((withTimeoutOrNull(20_000) { LibraryNet.cloud("GET", "billing/credits") } as? ApiResult.Ok)?.value)

/** What the paired computer reports about its providers. */
internal sealed interface ComputerCost {
    data object Loading : ComputerCost
    data object NoComputer : ComputerCost
    data object Failed : ComputerCost
    data class Ready(val providers: List<CostProvider>) : ComputerCost
}

/** Local engines whose models `GET providers` leaves out: each has its own list. */
private val localLists = mapOf("ollama" to "provider/ollama/models", "allternit-sidecar" to "local-brain/models")

/** `{"models":[{"name"} or {"tag"}]}`. Empty when the engine didn't answer. */
internal fun parseLocalModels(provider: String, body: JsonElement?): List<CostModelRow> =
    (body as? JsonObject).list("models").mapNotNull { m ->
        val name = (m.str("name") ?: m.str("tag"))?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
        CostModelRow(id = "$provider/$name", name = name)
    }

/** Names only, by provider, from the model list the composer uses. Empty when it didn't answer. */
private suspend fun runtimeCostRows(): Map<String, List<CostModelRow>> =
    (withTimeoutOrNull(20_000) { LibraryNet.get("models") } as? ApiResult.Ok)?.value.listUnder("models", "items").mapNotNull { o ->
        val id = o.str("id") ?: return@mapNotNull null
        val provider = o.str("provider") ?: id.substringBefore('/', "").ifEmpty { return@mapNotNull null }
        if (o.bool("hidden") == true) return@mapNotNull null
        provider to CostModelRow(id = if (id.startsWith("$provider/")) id else "$provider/$id", name = o.str("name") ?: o.str("displayName") ?: id)
    }.groupBy({ it.first }, { it.second })

/** The provider list and the sign-in check are read apart: either one alone still fills the tabs. */
internal suspend fun loadComputerCost(): ComputerCost = coroutineScope {
    val listCall = async { withTimeoutOrNull(25_000) { LibraryNet.get("providers") } }
    val authCall = async { withTimeoutOrNull(25_000) { LibraryNet.get("providers/auth/status") } }
    val localCalls = localLists.map { (id, path) ->
        async { id to parseLocalModels(id, (withTimeoutOrNull(8_000) { LibraryNet.get(path) } as? ApiResult.Ok)?.value) }
    }
    val listResult = listCall.await()
    val authResult = authCall.await()
    // With no paired runtime the cloud answers `GET providers` itself, with a bare array of hosting companies.
    // The sign-in check still comes from the computer, so the tabs are built from it and the model list.
    val hosts = (listResult as? ApiResult.Ok)?.value is JsonArray
    val listed = if (hosts) null else (listResult as? ApiResult.Ok)?.value?.listUnder("providers", "all")
    val auth = (authResult as? ApiResult.Ok)?.value?.listUnder("providers")
    when {
        listed != null || auth != null -> {
            val named: Map<String, List<CostModelRow>> = if (listed == null) runtimeCostRows() else emptyMap()
            ComputerCost.Ready(buildCostProviders(listed, auth, named + localCalls.awaitAll().toMap().filterValues { it.isNotEmpty() }))
        }
        listOf(listResult, authResult).any { it is ApiResult.HttpError && NoComputerRule.isGate(it) } -> ComputerCost.NoComputer
        else -> ComputerCost.Failed
    }
}

/** Names for a provider only the sign-in check lists (the catalog's own names, cli-catalog.json). */
private val providerNames = mapOf(
    "claude-cli" to "Claude Code", "codex-cli" to "Codex", "kimi-cli" to "Kimi Code", "qwen-cli" to "Qwen Code", "grok" to "Grok Build",
    "antigravity" to "Antigravity", "opencode" to "OpenCode", "ollama" to "Ollama", "omlx" to "oMLX", "allternit-sidecar" to "Local Brain", "zai" to "Z.ai",
)

private fun fallbackName(id: String): String =
    providerNames[id] ?: id.split('-', '_').filter { it.isNotEmpty() }.joinToString(" ") { w -> w.replaceFirstChar { it.uppercase() } }.ifEmpty { id }

/** Joins `GET providers` and `GET providers/auth/status`. Null means that call failed. */
internal fun buildCostProviders(
    listed: List<JsonObject>?,
    auth: List<JsonObject>?,
    /** Models from elsewhere, for providers whose own row lists none. */
    otherModels: Map<String, List<CostModelRow>> = emptyMap(),
): List<CostProvider> {
    val listById = listed.orEmpty().mapNotNull { o -> o.str("id")?.let { it to o } }.toMap()
    val authById = auth.orEmpty().mapNotNull { o -> o.str("provider_id")?.let { it to o } }.toMap()
    return (listById.keys + authById.keys).filter { it != CLOUD_PROVIDER }.map { id ->
        val row = listById[id]
        val check = authById[id]
        val kind = when (check.child("details").str("provider_type") ?: row.str("provider_type")) {
            "subprocess" -> CostKind.Subscription
            "local" -> CostKind.Local
            else -> CostKind.ApiKey
        }
        val keySet = row.bool("api_key_set") == true
        val status = check.str("status")
        // Without the check, a saved key is known from the list; a CLI's sign-in and a running engine are not.
        val authenticated = if (check != null) check.bool("authenticated") == true else if (kind == CostKind.ApiKey) keySet else null
        CostProvider(
            id = id, name = row.str("name")?.takeIf { it.isNotBlank() && it != id } ?: fallbackName(id), kind = kind,
            authenticated = authenticated, status = status,
            models = row.list("models").mapNotNull { m -> costModelRow(id, m) }
                .ifEmpty { otherModels[id].orEmpty() }
                .takeIf { listed != null || it.isNotEmpty() },
            inUse = if (check != null) authenticated == true || (kind == CostKind.Subscription && status != "not_installed") else auth == null && keySet,
        )
    }
}

/** Older runtimes send only `id` and `name`; the rest then reads as unknown. */
private fun costModelRow(provider: String, m: JsonObject): CostModelRow? {
    val id = m.str("id")?.takeIf { it.isNotBlank() } ?: return null
    return CostModelRow(
        id = if (id.startsWith("$provider/")) id else "$provider/$id", name = m.str("name")?.takeIf { it.isNotBlank() } ?: id,
        context = m.num("context_window")?.toLong(), inputPer1M = m.num("input_per_1m_usd"), outputPer1M = m.num("output_per_1m_usd"),
    )
}

private val subscriptionOrder = listOf("claude-cli", "codex-cli", "kimi-cli", "qwen-cli", "grok", "antigravity", "opencode")

/**
 * Cloud first, then the providers in use and the current pick's: subscriptions, API keys, local engines. Never the whole catalog.
 * The sign-in check calls `ollama` and `allternit-sidecar` ready on every computer, so a local engine counts only once it lists a model.
 */
internal fun costTabs(providers: List<CostProvider>, selectedModelId: String?): List<CostProvider> {
    val pick = selectedModelId?.substringBefore('/', "")
    val rows = providers.filter { it.id != CLOUD_PROVIDER && (it.id == pick || (it.inUse && (it.kind != CostKind.Local || !it.models.isNullOrEmpty()))) }.sortedWith(
        compareBy<CostProvider>(
            { it.kind.ordinal },
            { p -> if (p.kind == CostKind.Subscription) subscriptionOrder.indexOf(p.id).let { if (it < 0) subscriptionOrder.size else it } else 0 },
            { it.name.lowercase() },
        ),
    )
    return listOf(CloudCostProvider) + rows
}

internal fun filterCostTabs(tabs: List<CostProvider>, query: String): List<CostProvider> {
    val q = query.trim()
    return if (q.isEmpty()) tabs else tabs.filter { it.name.contains(q, ignoreCase = true) || it.id.contains(q, ignoreCase = true) }
}

/** The tapped tab, else the current pick's, else Cloud; the first match when a search hides it. */
internal fun selectedCostTab(tabs: List<CostProvider>, shown: List<CostProvider>, tapped: String?, selectedModelId: String?): CostProvider? {
    val wanted = tapped ?: selectedModelId?.substringBefore('/', "")
    val id = if (tabs.any { it.id == wanted }) wanted else CLOUD_PROVIDER
    return shown.firstOrNull { it.id == id } ?: shown.firstOrNull()
}

internal fun cloudRowStatus(row: CostModelRow, signedIn: Boolean, credits: CloudCredits?, selectedModelId: String?): String = when {
    !signedIn -> "Not signed in"
    credits == null -> "Not checked"
    credits.cloudModels?.isLocked(row.catalogProvider) == true -> "Needs credits"
    else -> if (row.isPick(selectedModelId, CLOUD_PROVIDER)) "In use" else "Ready"
}

internal fun providerRowStatus(p: CostProvider, row: CostModelRow, selectedModelId: String?): String = when {
    p.kind == CostKind.Subscription && p.status == "not_installed" -> "Not installed"
    p.kind == CostKind.Subscription && p.status == "unknown" -> "Not checked"
    p.authenticated == null -> "Not checked"
    p.authenticated == false -> when (p.kind) {
        CostKind.Local -> "Stopped"
        CostKind.ApiKey -> "Needs key"
        else -> "Not signed in"
    }
    else -> if (row.isPick(selectedModelId, p.id)) "In use" else "Ready"
}

/** The person's current pick when it is a Cloud model, else the catalog's default. */
internal fun cloudDefaultName(rows: List<CostModelRow>, selectedModelId: String?): String {
    val name = rows.firstOrNull { it.isPick(selectedModelId, CLOUD_PROVIDER) }?.name
        ?: selectedModelId?.takeIf { it.startsWith("$CLOUD_PROVIDER/") }?.substringAfter('/')?.takeIf { it.isNotEmpty() }
        ?: rows.firstOrNull { it.isDefault }?.name
    return name?.removePrefix("Claude ") ?: NOT_KNOWN
}

internal fun creditsText(signedIn: Boolean, credits: CloudCredits?): String = when {
    !signedIn -> "Sign in to see"
    credits == null -> NOT_KNOWN
    credits.balanceUsd <= 0 -> "None left"
    credits.balanceUsd < 0.01 -> "<$0.01"
    else -> String.format(Locale.US, "$%,.2f", credits.balanceUsd)
}

internal fun costFacts(p: CostProvider, cloudRows: List<CostModelRow>, signedIn: Boolean, credits: CloudCredits?, selectedModelId: String?): List<Pair<String, String>> = when (p.kind) {
    CostKind.Cloud -> listOf("Billing" to "Credits, per token", "Credits" to creditsText(signedIn, credits), "Default" to cloudDefaultName(cloudRows, selectedModelId))
    CostKind.Subscription -> listOf(
        "Billing" to "Included in plan", "Runs in" to p.name,
        "Sign-in" to when {
            p.authenticated == null || p.status == "unknown" -> "Not checked"
            p.authenticated == true -> "Signed in"
            else -> "Not signed in"
        },
    )
    CostKind.ApiKey -> listOf("Billing" to "Your API key", "Key" to if (p.authenticated == true) "Saved" else "Needed")
    CostKind.Local -> listOf("Billing" to "Free", "Runs on" to "Your computer")
}

private val planNames = mapOf(
    "claude-cli" to "your Claude plan", "codex-cli" to "your ChatGPT plan", "kimi-cli" to "your Kimi plan", "qwen-cli" to "your Qwen account",
    "grok" to "your Grok plan", "antigravity" to "your Google plan", "opencode" to "the account set in OpenCode",
)

internal fun costCaption(p: CostProvider, left: PlanLeft?): String = when (p.kind) {
    CostKind.Cloud -> "US dollars per 1 million tokens."
    CostKind.Subscription -> "Covered by ${planNames[p.id] ?: "your ${p.name} plan"}, up to its limits." + left?.let { " " + it.sentence() }.orEmpty()
    CostKind.ApiKey ->
        if (p.models.orEmpty().any { it.isPriced }) "${p.name}'s list prices, US dollars per 1 million tokens. ${p.name} bills your key." else "${p.name} bills your key."
    CostKind.Local -> "Runs on your computer. Nothing to pay."
}

/** The labelled values under a model's name, in column order. [anyPriced]: some row of this provider has a price. */
internal fun costCells(p: CostProvider, row: CostModelRow, anyPriced: Boolean): List<Pair<String, String>> {
    val context = "Context" to formatContext(row.context)
    fun prices(show: Boolean) = listOf(context, "Input" to formatUsdPer1M(row.inputPer1M.takeIf { show }), "Output" to formatUsdPer1M(row.outputPer1M.takeIf { show }))
    return when (p.kind) {
        CostKind.Cloud -> prices(true)
        CostKind.Subscription -> listOf(context, "Cost" to "Included")
        CostKind.ApiKey -> if (anyPriced) prices(row.isPriced) else listOf(context, "Cost" to "Billed by ${p.name}")
        CostKind.Local -> listOf(context, "Cost" to "Free")
    }
}

/** The plan window closest to its limit. */
internal data class PlanLeft(val label: String, val percent: Int, val resetAt: Long) {
    fun sentence(now: Long = System.currentTimeMillis()): String =
        "$label: $percent% left" + (resetText(resetAt, now)?.let { ", resets $it" }.orEmpty()) + "."
}

/** "4:10 PM" today, "Sat 9:00 AM" this week, else "Oct 3, 9:00 AM"; null when unknown or already past. */
internal fun resetText(at: Long, now: Long): String? {
    if (at <= now) return null
    val zone = ZoneId.systemDefault()
    val time = Instant.ofEpochMilli(at).atZone(zone)
    val pattern = when {
        time.toLocalDate() == Instant.ofEpochMilli(now).atZone(zone).toLocalDate() -> "h:mm a"
        at - now < 6 * 86_400_000L -> "EEE h:mm a"
        else -> "MMM d, h:mm a"
    }
    return time.format(DateTimeFormatter.ofPattern(pattern, Locale.getDefault()))
}

/** `GET providers/:id/quota`. Null unless the provider reported a window: a failed read never shows a percentage. */
internal fun parsePlanLeft(body: JsonElement?): PlanLeft? {
    val o = body as? JsonObject ?: return null
    if ((o.str("status") ?: "ok") != "ok") return null
    val windows = o.child("quota").list("windows").mapNotNull { w ->
        val used = (w.num("usedRatio") ?: w.num("used_ratio"))?.takeIf { it.isFinite() } ?: return@mapNotNull null
        Triple(w, used.coerceIn(0.0, 1.0), parseTime(w.str("resetAt") ?: w.str("reset_at")))
    }
    val (w, used, resetAt) = windows.maxWithOrNull(compareBy<Triple<JsonObject, Double, Long>>({ it.second }, { it.third })) ?: return null
    val id = w.str("id").orEmpty()
    val label = w.str("label")?.takeIf { it.isNotBlank() } ?: id
    val base = when {
        id == "5h" -> "5-hour"
        id.startsWith("7d") -> "Weekly"
        id.startsWith("month") -> "Monthly"
        else -> label.ifEmpty { "Plan" }
    }
    val family = listOf("opus", "sonnet", "haiku", "fable").firstOrNull { "$id $label".lowercase().contains(it) }
    return PlanLeft(
        label = if (family == null) base else "$base · ${family.replaceFirstChar { it.uppercase() }}",
        percent = Math.round((1 - used) * 100).toInt(), resetAt = resetAt,
    )
}

internal suspend fun loadPlanLeft(provider: String): PlanLeft? =
    parsePlanLeft((withTimeoutOrNull(20_000) { LibraryNet.get("providers/${LibraryNet.escape(provider)}/quota") } as? ApiResult.Ok)?.value)
