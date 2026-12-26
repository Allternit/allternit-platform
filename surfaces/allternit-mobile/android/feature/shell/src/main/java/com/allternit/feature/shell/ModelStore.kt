package com.allternit.feature.shell

import android.content.Context
import com.allternit.feature.shell.firstrun.SetupHttp
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.api.gen.ModelThinking
import com.allternit.core.api.gen.RuntimeModel
import com.allternit.core.design.FriendlyErrorMessage
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.contentOrNull

/**
 * One row the "Pick a brain" sheet offers: a computer catalog model (`GET /api/v1/models`) or,
 * with no computer, an Allternit Cloud model from the public `{cloud}/v1/models` catalog as
 * `allternit/<alias>` (iOS ModelStore.cloudChatModels).
 */
internal data class PickerModel(
    val id: String,
    val name: String,
    val provider: String,
    val description: String?,
    val isDefault: Boolean,
    val hidden: Boolean,
    val rank: Long?,
    val thinking: ModelThinking?,
    /** Cloud catalog rows only (iOS SetupModelRow): the serving provider and the per-1M prices. */
    val cloudProvider: String? = null,
    val inputPer1mUsd: Double? = null,
    val outputPer1mUsd: Double? = null,
    /** Allternit Open rows only: `open.access`, `plan` or `research` (CONTRACT-open-tier §5). */
    val openAccess: String? = null,
    /** Server lock state from the picker catalog; null on rows from the older /v1/models path. */
    val access: ModelAccess? = null,
)

private fun RuntimeModel.toPicker() = PickerModel(
    id = id, name = name, provider = provider, description = description,
    isDefault = default == true, hidden = hidden == true, rank = rank, thinking = thinking,
)

/**
 * The composer's model selection (iOS ModelStore): the catalog plus the persisted choice and
 * favourites. One per shell; step 8's chat reads [selectedId] (key `allternit-runtime-model-id`,
 * the iOS UserDefaults key) for `runtimeModelId`. Never picks a model for the person: no
 * selection shows "Pick a brain".
 */
internal class ModelStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    var models by mutableStateOf<List<PickerModel>>(emptyList())
        private set
    var cloudModels by mutableStateOf<List<PickerModel>>(emptyList())
        private set
    /** Allternit Open rows of the Cloud catalog; shown only by [chatModels] once terms are accepted. */
    var openCloudModels by mutableStateOf<List<PickerModel>>(emptyList())
        private set
    var isLoading by mutableStateOf(false)
        private set
    var loadError by mutableStateOf<String?>(null)
        private set
    var selectedId by mutableStateOf(prefs.getString(KEY_SELECTED, null))
        private set
    var effort by mutableStateOf(prefs.getString(KEY_EFFORT, null) ?: "medium")
        private set
    var favorites by mutableStateOf(prefs.getString(KEY_FAVORITES, null)?.split('\n')?.filter { it.isNotEmpty() } ?: emptyList())
        private set

    /** The computer's catalog, or with no computer the Allternit Cloud catalog (iOS chatModels). */
    val chatModels: List<PickerModel> get() = models.ifEmpty { cloudModels + visibleOpenModels } + phoneModels + freeKeys

    private var freeKeys by mutableStateOf<List<PickerModel>>(emptyList())
    suspend fun refreshFreeKeys() {
        freeKeys = emptyList()
        try {
            val result = SetupHttp.cloud("GET", "api/v1/inference/free-keys") as? JsonObject ?: return
            freeKeys = (result["providers"] as? JsonArray).orEmpty().mapNotNull { item ->
                val row = item as? JsonObject ?: return@mapNotNull null
                val id = (row["model"] as? JsonPrimitive)?.contentOrNull ?: return@mapNotNull null
                if (!id.startsWith("free-key/")) return@mapNotNull null
                val name = (row["name"] as? JsonPrimitive)?.contentOrNull ?: return@mapNotNull null
                PickerModel(id, name, "free-key", "Your free key · text chat only", false, false, null, null)
            }
        } catch (e: kotlinx.coroutines.CancellationException) { throw e }
        catch (_: Exception) { /* Other model groups remain available. */ }
    }

    /** Open rows the account may see: after web terms only, research rows only with the flag. No `open_models` field = none (today). */
    val visibleOpenModels: List<PickerModel>
        get() = openCloudModels.filter { com.allternit.feature.billing.OpenModelsGate.showsRow(it.openAccess) }

    /** True when the list should offer "Accept terms on the web" in place of open rows. */
    val showsOpenTermsRow: Boolean
        get() = models.isEmpty() && openCloudModels.isNotEmpty() && com.allternit.feature.billing.OpenModelsGate.needsTerms()

    /** Gap run GS-D: the models downloaded to this phone (iOS "On this iPhone" group), `ondevice/<id>#<quant>`. */
    var phoneModels by mutableStateOf<List<PickerModel>>(emptyList())
        private set

    init {
        com.allternit.ondevice.PhoneModels.init(context)
    }

    /** Reads the installed list from disk (no native code). */
    suspend fun refreshPhone() {
        phoneModels = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            com.allternit.ondevice.PhoneModels.installed().map { m ->
                PickerModel(
                    id = com.allternit.ondevice.PhoneModels.chatId(m.key), name = "${m.name} ${m.quant}", provider = "ondevice",
                    description = "On this phone · works offline", isDefault = false, hidden = false, rank = null, thinking = null,
                )
            }
        }
    }

    val selected: PickerModel? get() = chatModels.firstOrNull { it.id == selectedId }

    /** The chip's text (iOS ComposerModelLabel): the name without a trailing "(…)", else the id's tail. */
    val chipLabel: String
        get() {
            val id = selectedId?.takeIf { it.isNotEmpty() } ?: return "Pick a brain"
            selected?.name?.takeIf { it.isNotEmpty() }?.let { name ->
                val trimmed = name.replace(Regex("""\s*\([^)]*\)\s*$"""), "")
                return trimmed.ifEmpty { name }
            }
            return id.substringAfter('/', id)
        }

    var onBrainSelection: ((String, String) -> Unit)? = null
    fun select(id: String?) {
        val previous = selectedId
        if (id != null && id != selectedId) com.allternit.core.api.ActivityClient.id(id.substringAfter('/'))?.let { com.allternit.core.api.ActivityClient.track("model.switched", "model_id" to it) }
        selectedId = id
        if (id != null && previous != null && id != previous) onBrainSelection?.invoke(previous, id)
        prefs.edit().putString(KEY_SELECTED, id).apply()
    }

    fun chooseEffort(level: String) {
        effort = level
        prefs.edit().putString(KEY_EFFORT, level).apply()
    }

    fun toggleFavorite(id: String) {
        favorites = if (id in favorites) favorites - id else favorites + id
        prefs.edit().putString(KEY_FAVORITES, favorites.joinToString("\n")).apply()
    }

    /** The level shown for [model]: the picked one when it takes it, else its default. */
    fun level(model: PickerModel): String? = model.thinking?.let { t ->
        if (t.levels.any { it.id == effort }) effort else t.default
    }

    /**
     * Loads both catalogs (iOS fetchModelsIfNeeded + fetchCloudCatalogIfNeeded). A computer
     * catalog failure is only shown when there is nothing to pick from.
     */
    suspend fun load(force: Boolean = false) {
        refreshPhone()
        if (isLoading) return
        if (!force && models.isNotEmpty()) return
        isLoading = true
        loadError = null
        try {
            if (force || cloudModels.isEmpty()) loadCloud()
            when (val r = ShellApi.api.listModels()) {
                is ApiResult.Ok -> {
                    models = r.value.map { it.toPicker() }
                    // A persisted id the computer catalog no longer lists is a dead end.
                    val id = selectedId
                    if (id != null && !id.startsWith(com.allternit.ondevice.PhoneModels.CHAT_PREFIX) && models.isNotEmpty() && models.none { it.id == id }) select(null)
                }
                is ApiResult.HttpError -> if (!isNoComputer(r) && r.status != 503) {
                    loadError = statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "load models")
                } else if (cloudModels.isEmpty()) {
                    loadError = NoComputerCopy.DETAIL
                }
                is ApiResult.Network -> loadError = "Could not connect to the server. Check your connection and try again."
                is ApiResult.Decode -> loadError = FriendlyErrorMessage.FALLBACK
            }
        } finally {
            isLoading = false
        }
    }

    /** `{cloud}/v1/models` (iOS SetupAPI.cloudModelCatalog): standard rows, and open-lane rows kept apart in [openCloudModels]. */
    private suspend fun loadCloud() {
        // Step 45: the server picker catalog carries the lock state; any failure (404 before the route ships) falls back.
        val catUrl = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("api/v1/picker-catalog").build()
        val cat = ApiCall.execute(ShellApi.okHttp, ApiJson.default, ApiCall.request("GET", catUrl, null), JsonObject.serializer())
        if (cat is ApiResult.Ok) {
            val parsed = parsePickerCatalogCloud(cat.value)
            if (parsed.isNotEmpty()) { cloudModels = parsed; openCloudModels = emptyList(); return }
        }
        val url = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("v1/models").build()
        val r = ApiCall.execute(ShellApi.okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonObject.serializer())
        if (r !is ApiResult.Ok) return
        val openRows = mutableListOf<PickerModel>()
        val rows = (r.value["data"] as? JsonArray).orEmpty().mapNotNull { item ->
            val o = item as? JsonObject ?: return@mapNotNull null
            fun str(key: String) = (o[key] as? JsonPrimitive)?.contentOrNull
            fun bool(key: String) = (o[key] as? JsonPrimitive)?.booleanOrNull == true
            val alias = str("id")?.trim()?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            if (bool("hidden")) return@mapNotNull null
            if (str("lane") == "open") {
                val pricing = o["pricing"] as? JsonObject
                openRows += PickerModel(
                    id = CLOUD_PREFIX + alias, name = (str("name") ?: alias).ifEmpty { alias }, provider = "allternit",
                    description = com.allternit.feature.billing.OpenModelsCopy.SUBTITLE, isDefault = false,
                    hidden = false, rank = null, thinking = null,
                    cloudProvider = str("provider"),
                    inputPer1mUsd = (pricing?.get("input_per_1m_usd") as? JsonPrimitive)?.doubleOrNull,
                    outputPer1mUsd = (pricing?.get("output_per_1m_usd") as? JsonPrimitive)?.doubleOrNull,
                    openAccess = (((o["open"] as? JsonObject)?.get("access")) as? JsonPrimitive)?.contentOrNull ?: "plan",
                )
                return@mapNotNull null
            }
            val extraName = ((o["extra"] as? JsonObject)?.get("name") as? JsonPrimitive)?.contentOrNull
            val name = (str("name") ?: extraName ?: alias).ifEmpty { alias }
            PickerModel(
                id = CLOUD_PREFIX + alias, name = name, provider = "allternit",
                description = "Allternit Cloud · no computer needed", isDefault = bool("default"),
                hidden = false, rank = null, thinking = null,
                cloudProvider = str("provider"),
                inputPer1mUsd = (o["pricing"] as? JsonObject)?.get("input_per_1m_usd")?.let { (it as? JsonPrimitive)?.doubleOrNull },
                outputPer1mUsd = (o["pricing"] as? JsonObject)?.get("output_per_1m_usd")?.let { (it as? JsonPrimitive)?.doubleOrNull },
            )
        }
        if (rows.isNotEmpty()) cloudModels = rows
        openCloudModels = openRows
    }

    companion object {
        private const val FILE = "allternit_shell"
        const val KEY_SELECTED = "allternit-runtime-model-id"
        private const val KEY_EFFORT = "allternit-model-effort"
        private const val KEY_FAVORITES = "allternit:model-favorites"
        const val CLOUD_PREFIX = "allternit/"
    }
}

/** Provider names and order (iOS ModelProviderNames): Allternit Cloud first, local last. */
internal object ModelProviderNames {
    private val names = mapOf(
        "allternit" to "Allternit Cloud", "anthropic" to "Anthropic", "openai" to "OpenAI",
        "google" to "Google", "gemini" to "Google", "moonshot" to "Moonshot", "kimi" to "Moonshot",
        "deepseek" to "DeepSeek", "xai" to "xAI", "mistral" to "Mistral", "groq" to "Groq",
        "openrouter" to "OpenRouter", "ollama" to "Ollama", "omlx" to "oMLX",
        "local-brain" to "Local Brain", "allternit-sidecar" to "Local Brain",
        "qwen" to "Qwen", "zai" to "ZAI", "meta" to "Meta",
    )
    val local = setOf("ollama", "omlx", "allternit-sidecar", "local-brain")

    fun name(pid: String): String = if (pid == "free-key") "Your free key" else names[pid] ?: pid.replaceFirstChar { it.uppercase() }

    fun rank(pid: String): Int = if (pid == "allternit") 0 else if (pid in local) 2 else 1

    fun mark(pid: String): String = name(pid).take(1)

    /** Upstream vendor of a Cloud model (iOS inferVendor, web inferVendor). */
    fun inferVendor(m: PickerModel): String {
        val s = "${m.id} ${m.name}".lowercase()
        val table = listOf(
            "anthropic" to listOf("claude", "anthropic", "opus", "sonnet", "haiku"),
            "openai" to listOf("gpt", "openai", "codex"),
            "google" to listOf("gemini", "gemma", "google"),
            "xai" to listOf("grok", "xai"),
            "deepseek" to listOf("deepseek"),
            "mistral" to listOf("mistral", "mixtral", "codestral", "magistral"),
            "kimi" to listOf("kimi", "moonshot"),
            "qwen" to listOf("qwen", "qwq"),
            "zai" to listOf("glm", "zhipu", "z-ai"),
            "meta" to listOf("llama"),
        )
        return table.firstOrNull { (_, keys) -> keys.any { s.contains(it) } }?.first ?: "other"
    }
}
