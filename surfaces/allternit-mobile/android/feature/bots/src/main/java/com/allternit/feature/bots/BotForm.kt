package com.allternit.feature.bots

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.rememberDockOffset
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.LibrarySpinner
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import androidx.compose.runtime.collectAsState
import com.allternit.feature.bots.runtimes.AgentLayersModel
import com.allternit.feature.bots.runtimes.AgentLayersPicker
import com.allternit.feature.bots.runtimes.BUILT_IN_ALLTERNIT
import com.allternit.feature.bots.runtimes.BotChoice
import com.allternit.feature.bots.runtimes.BrainOption
import com.allternit.feature.bots.runtimes.RegistryNotice
import com.allternit.feature.bots.runtimes.RegistryState
import com.allternit.feature.bots.runtimes.RuntimeRegistry
import com.allternit.feature.bots.runtimes.isConnected
import com.allternit.feature.bots.runtimes.vendorName
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/** iOS BotFormData: the fixed choices of the bot form. */
object BotFormData {
    val createAccents = listOf("#B08D6E", "#6366f1", "#8b5cf6", "#ec4899", "#f97316", "#10b981", "#06b6d4", "#3b82f6", "#64748b")
    val editAccents = listOf("#B08D6E", "#6366f1", "#8b5cf6", "#ec4899", "#f43f5e", "#f97316", "#f59e0b", "#10b981", "#06b6d4", "#0ea5e9", "#3b82f6", "#64748b")
    val categories = listOf("research" to "Research", "code" to "Code", "writing" to "Writing", "data" to "Data", "sales" to "Sales", "design" to "Design", "ops" to "Operations", "custom" to "Custom")
    val tools = listOf(
        "web_search" to "Web search", "web_fetch" to "Web fetch", "file_read" to "File read", "file_write" to "File write",
        "code_execution" to "Code execution", "memory" to "Memory", "str_replace_editor" to "Editor", "computer" to "Computer",
    )
    data class DesktopPreset(val id: String, val label: String, val cpu: String, val memory: String, val disk: String) {
        val detail get() = "$cpu vCPU · ${memory.toInt() / 1024} GB RAM · ${disk.toInt() / 1024} GB disk"
    }
    val desktopPresets = listOf(
        DesktopPreset("small", "Small", "2", "4096", "20480"),
        DesktopPreset("medium", "Medium", "4", "8192", "40960"),
        DesktopPreset("large", "Large", "8", "16384", "81920"),
    )
    /**
     * The agent's `harness_config.mode`, from the picked runtime and how its brain is paid for (the
     * layered picker replaced the Cloud/BYOK/Local/Subprocess pills): another runtime runs as a
     * subprocess on the computer; on Allternit, a local brain is local, an API key is BYOK, else cloud.
     */
    fun harnessMode(runtime: String, access: String?): String = when {
        runtime != "allternit" -> "subprocess"
        access == "local" -> "local"
        access == "key" -> "byok"
        else -> "cloud"
    }

    /** iOS BotFormModel.deriveHandle: lowercase, dashes, at most 64. */
    fun deriveHandle(name: String): String = BotModeStore.slugify(name).take(64).ifEmpty { "my-bot" }

    /** iOS BotSetupMaker.plainBody: a bot with no brain yet (it asks for one on its first turn). */
    fun plainBody(name: String, description: String, systemPrompt: String, tagline: String, welcome: String, color: String, makeMain: Boolean): JsonObject {
        var handle = BotModeStore.slugify(name)
        if (handle.length < 3) handle = "${handle.ifEmpty { "my" }}-bot"
        val profile = buildJsonObject {
            put("displayName", name); put("tagline", tagline); put("welcomeMessage", welcome); put("starterPrompts", JsonArray(emptyList()))
            put("accentColor", color); put("groupChatEnabled", true); put("botCategory", "custom")
            if (makeMain) put("chiefOfStaff", true)
        }
        return buildJsonObject {
            put("name", handle); put("description", description); put("type", "worker"); put("model", ""); put("provider", "")
            put("capabilities", JsonArray(emptyList())); put("tools", JsonArray(emptyList())); put("max_iterations", 10); put("temperature", 0.7)
            put("system_prompt", systemPrompt); put("trust_tier", "standard"); put("enabled_modes", JsonArray(listOf(JsonPrimitive("chat"))))
            put("is_bot", true); put("harness_config", buildJsonObject { put("mode", "cloud") }); put("bot_profile", profile)
            put("config", buildJsonObject { put("isBot", true); put("botProfile", profile) })
        }
    }

    /** iOS BotSetupMaker.needsMain: the first bot made becomes the main bot. */
    suspend fun needsMain(): Boolean = BotsApi.listAgents().orNull()?.none { it.isMainBot && it.isBot } ?: false
}

/** A model the pickers list (iOS ModelStore option). */
private data class ModelOption(val id: String, val name: String, val provider: String, val description: String?)

private suspend fun loadModels(host: BotsHost?): Pair<List<ModelOption>, String?> = loadModels(host?.backend)

private suspend fun loadModels(backend: com.allternit.feature.chat.ChatBackend?): Pair<List<ModelOption>, String?> {
    val api = backend?.api ?: return emptyList<ModelOption>() to "Open this bot's chat to change its brain."
    return when (val r = api.listModels()) {
        is ApiResult.Ok -> r.value.map { ModelOption(it.id, it.name, it.provider, it.description) } to null
        else -> emptyList<ModelOption>() to "Couldn't load models. Check your connection and try again."
    }
}

/** New bot (iOS NewBotSheet): the bot form in create mode, with Connected bots, templates and Import. */
@Composable
fun NewBotSheet(
    store: BotModeStore?,
    host: BotsHost? = null,
    onBrowseTemplates: (() -> Unit)?,
    onDismiss: () -> Unit,
    onCreated: (List<String>) -> Unit,
    /** Harness & Bots 2.0: the runtime picked before the form (Connections > Runtimes "New bot on"). */
    initialRuntime: String? = null,
    /** Open with the Runtime · Brain · Bot picker showing (Bots empty state "Pick how your bot works"). */
    openPicker: Boolean = false,
) {
    BotFormSheet(editBotId = null, host = host, onBrowseTemplates = onBrowseTemplates, onDismiss = onDismiss, onDone = onCreated, initialRuntime = initialRuntime, openPicker = openPicker)
}

/** Edit bot (iOS EditBotSheet). */
@Composable
fun EditBotSheet(botId: String, onDismiss: () -> Unit, backend: com.allternit.feature.chat.ChatBackend? = null, onSaved: () -> Unit) {
    BotFormSheet(editBotId = botId, host = null, backend = backend, onBrowseTemplates = null, onDismiss = onDismiss, onDone = { onSaved() })
}

/**
 * The bot form (iOS BotFormSheet + BotFormModel): name, accent, then "More options" (role,
 * job & tools, computer & runtime, intelligence, advanced) when creating; the editable fields when
 * editing. Create sends the full agent body (createBody); Save sends profile, config and prompt.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BotFormSheet(editBotId: String?, host: BotsHost?, backend: com.allternit.feature.chat.ChatBackend? = host?.backend, onBrowseTemplates: (() -> Unit)?, onDismiss: () -> Unit, onDone: (List<String>) -> Unit, initialRuntime: String? = null, openPicker: Boolean = false) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val editing = editBotId != null
    var displayName by remember { mutableStateOf("") }
    var handle by remember { mutableStateOf("") }
    var tagline by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var systemPrompt by remember { mutableStateOf("") }
    var welcome by remember { mutableStateOf("") }
    var accent by remember { mutableStateOf("#B08D6E") }
    var category by remember { mutableStateOf("custom") }
    val tools = remember { mutableStateListOf<String>() }
    var desktopEnabled by remember { mutableStateOf(false) }
    var desktopPreset by remember { mutableStateOf("small") }
    // Runtime · Brain · Bot (Harness & Bots 2.0): the draft botBrain and agentView the layered picker
    // edits. Saved as config.botBrain (runtime/access/autoSwitchedFrom/modelRef + legacy mode/harness)
    // and config.agentView; on edit, every other stored key is kept.
    var botBrainDraft by remember { mutableStateOf(JsonObject(mapOf("runtime" to JsonPrimitive(initialRuntime ?: "allternit")))) }
    var agentViewDraft by remember { mutableStateOf<JsonObject?>(null) }
    var layersDirty by remember { mutableStateOf(false) }
    var layersNote by remember { mutableStateOf<String?>(null) }
    var layersQuery by remember { mutableStateOf("") }
    var nativeSessionId by remember { mutableStateOf("") }
    var brains by remember { mutableStateOf<List<BrainOption>>(emptyList()) }
    var brainsLoading by remember { mutableStateOf(true) }
    var brainsError by remember { mutableStateOf<String?>(null) }
    // N16: the "pick a brain" line shows only after Create was tapped with nothing picked.
    var triedCreate by remember { mutableStateOf(false) }
    var connectedVendor by remember { mutableStateOf<String?>(null) }
    var connected by remember { mutableStateOf(false) }
    var editRecord by remember { mutableStateOf<BotRecord?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current
    val registry by RuntimeRegistry.state.collectAsState()
    var maxIterations by remember { mutableStateOf(10) }
    var temperature by remember { mutableStateOf(0.7f) }
    var knowledgeBrains by remember { mutableStateOf<List<Pair<String, String>>>(emptyList()) }
    var knowledgeBrainId by remember { mutableStateOf("") }
    var quotaLine by remember { mutableStateOf<String?>(null) }
    var storedProfile by remember { mutableStateOf(JsonObject(emptyMap())) }
    var storedConfig by remember { mutableStateOf(JsonObject(emptyMap())) }
    var loading by remember { mutableStateOf(editing) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var moreOpen by remember { mutableStateOf(openPicker || initialRuntime != null) }
    var advancedOpen by remember { mutableStateOf(false) }
    var vendorOpen by remember { mutableStateOf(false) }
    var importOpen by remember { mutableStateOf(false) }
    val look = remember { BotLookModel() }

    suspend fun loadBot() {
        val id = editBotId ?: return
        loading = true
        loadError = null
        when (val r = BotsApi.getAgent(id)) {
            is BotsResult.Ok -> {
                val b = r.value
                storedProfile = b.profile ?: JsonObject(emptyMap())
                storedConfig = b.config
                handle = b.name
                displayName = b.displayName
                tagline = storedProfile.str("tagline").orEmpty()
                category = storedProfile.str("botCategory") ?: "custom"
                accent = storedProfile.str("accentColor") ?: "#B08D6E"
                welcome = storedProfile.str("welcomeMessage").orEmpty()
                description = b.description.orEmpty()
                systemPrompt = b.systemPrompt.orEmpty()
                tools.clear()
                val allowed = (b.raw["allowed_tools"] as? JsonArray ?: b.raw["tools"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.content }.orEmpty()
                tools.addAll(allowed)
                editRecord = b
                (b.config["botBrain"] as? JsonObject)?.let { botBrainDraft = it }
                agentViewDraft = b.config["agentView"] as? JsonObject
                nativeSessionId = botBrainDraft.str("nativeSessionId") ?: botBrainDraft.str("sessionId").orEmpty()
                connected = b.isConnected
                connectedVendor = VendorGroupTurn.binding(id)?.takeIf { it.isVendor }?.let { connected = true; b.vendorName(it.vendor) } ?: b.vendorName()
                // The Look editor opens on what the bot has saved (iOS formFromBot).
                look.configure(b.config["avatar"], accent, displayName, VendorGroupTurn.binding(id)?.takeIf { it.isVendor }?.vendor)
            }
            is BotsResult.Failed -> loadError = r.message
        }
        loading = false
    }
    // The registry (cached copy first) and the brains the picker lists, default model first.
    LaunchedEffect(Unit) { RuntimeRegistry.load(context) }
    LaunchedEffect(Unit) {
        val (m, e) = loadModels(backend)
        brains = m.filter { !it.provider.startsWith("openrouter") }.map { o ->
            val parts = o.id.split("/", limit = 2)
            BrainOption(o.provider.ifEmpty { parts.first() }, if (parts.size == 2) parts[1] else o.id, o.name)
        }
        brainsError = e
        brainsLoading = false
        // N16: a new bot starts on Allternit Cloud with its default brain (the list is default-first), so the form is valid.
        if (!editing && botBrainDraft.str("runtime") == "allternit" && (botBrainDraft["modelRef"] as? JsonObject).str("modelID").isNullOrEmpty()) {
            brains.firstOrNull()?.let { b ->
                botBrainDraft = JsonObject(botBrainDraft + ("modelRef" to buildJsonObject { put("providerID", b.providerId); put("modelID", b.modelId) }))
            }
        }
    }
    LaunchedEffect(editBotId) {
        if (editing) loadBot() else {
            look.configure(null, accent, "", null)
            // The wizard's load: knowledge brains and the desktop quota (failures leave them empty).
            (LibraryNet.get("brains") as? ApiResult.Ok)?.value?.let { j ->
                knowledgeBrains = j.listUnder("brains").mapNotNull { o ->
                    val id = o.str("brain_id") ?: return@mapNotNull null
                    val clone = o.str("clone_url")?.replace(".git", "")?.split("/")?.takeLast(2)
                    id to (if (clone != null && clone.size == 2) clone.joinToString("/") else if (id.length <= 16) id else "${id.take(8)}…${id.takeLast(8)}")
                }
                if (knowledgeBrainId.isEmpty()) knowledgeBrains.firstOrNull()?.let { knowledgeBrainId = it.first }
            }
            (LibraryNet.get("computers/quota") as? ApiResult.Ok)?.value?.obj?.let { q ->
                quotaLine = if (q.bool("allowed") == false) q.str("reason") ?: "Desktop quota reached — this bot may not be able to provision."
                else (q["active_limit"] as? JsonPrimitive)?.content?.let { limit -> "Your desktop quota: ${(q["active"] as? JsonPrimitive)?.content ?: "0"} of $limit desktops in use" }
            }
        }
    }

    val nameValid = displayName.trim().length >= 2
    val layers = AgentLayersModel(
        botBrain = botBrainDraft, agentView = agentViewDraft, runtimes = registry.runtimes.ifEmpty { listOf(BUILT_IN_ALLTERNIT) }, brains = brains,
        bots = listOfNotNull(editRecord?.let { BotChoice(it, connected, connectedVendor) }), botId = editBotId,
        botName = displayName.trim().ifEmpty { "This bot" }, locked = connected, vendorName = connectedVendor, query = layersQuery,
    )
    val modelRef = layers.current["modelRef"] as? JsonObject
    val modelId = modelRef.str("modelID").orEmpty()
    val provider = modelRef.str("providerID").orEmpty()
    // The native runtime needs a brain to answer; another runtime falls back to its own default model.
    val brainMissing = layers.runtimeId == "allternit" && modelId.isEmpty() && !editing
    val canSave = host?.signedIn != false && nameValid && !saving && !look.busy && !look.blocked && (editing || !brainMissing)

    /** The botBrain to save: the picker's record, with the native session id when one was typed. */
    fun botBrainToSave(): JsonObject {
        val m = layers.current.toMutableMap()
        // Old Android keys: carry them over to the contract names before dropping them.
        if (m["uhpHarnessId"] == null && m["mode"] == JsonPrimitive("uhp_harness")) m["harnessId"]?.let { m["uhpHarnessId"] = it }
        m.remove("sessionId"); m.remove("harnessId") // the contract names are nativeSessionId / uhpHarnessId
        if (m["mode"] == JsonPrimitive("native_harness") && nativeSessionId.isNotBlank()) m["nativeSessionId"] = JsonPrimitive(nativeSessionId.trim()) else m.remove("nativeSessionId")
        return JsonObject(m)
    }
    fun agentViewToSave(): JsonObject = agentViewDraft ?: buildJsonObject { put("view", "allternit"); put("look", layers.look) }

    fun createBody(makeMain: Boolean): JsonObject {
        val name = displayName.trim()
        val base = BotFormData.deriveHandle(name)
        val h = if (base.length >= 3) base else "$base-bot"
        val about = description.trim()
        val profile = buildJsonObject {
            put("displayName", name); put("tagline", tagline.trim()); put("welcomeMessage", welcome); put("starterPrompts", JsonArray(emptyList()))
            put("accentColor", accent); put("groupChatEnabled", true); put("botCategory", category)
            if (makeMain) put("chiefOfStaff", true)
        }
        val botBrain = botBrainToSave()
        val preset = BotFormData.desktopPresets.first { it.id == desktopPreset }
        val vm = buildJsonObject {
            put("enabled", desktopEnabled)
            if (desktopEnabled) { put("cpu", preset.cpu); put("memory", preset.memory); put("disk", preset.disk); put("persistent", true) }
        }
        val config = buildJsonObject {
            // The Look editor's avatar; the wizard's Gizzi default when the looks couldn't load.
            put("avatar", look.avatar ?: buildJsonObject { put("type", "mascot"); put("mascotTemplate", "gizzi") })
            put("isBot", true); put("botProfile", profile); put("botBrain", botBrain); put("agentView", agentViewToSave()); put("vmOperator", vm)
            if (knowledgeBrainId.isNotEmpty()) put("brainId", knowledgeBrainId)
        }
        return buildJsonObject {
            put("name", h)
            put("description", tagline.trim().ifEmpty { about.ifEmpty { "$name is a custom Allternit bot." } })
            put("type", "worker"); put("model", modelId); put("provider", provider)
            put("capabilities", JsonArray(emptyList())); put("system_prompt", systemPrompt); put("tools", JsonArray(emptyList()))
            put("max_iterations", maxIterations); put("temperature", (temperature * 10).toInt() / 10.0)
            put("config", config); put("trust_tier", "standard")
            put("harness_config", buildJsonObject { put("mode", BotFormData.harnessMode(layers.runtimeId, botBrain.str("access"))) })
            put("enabled_modes", JsonArray(listOf(JsonPrimitive("chat")))); put("allowed_skills", JsonArray(emptyList()))
            put("allowed_tools", JsonArray(tools.map { JsonPrimitive(it) })); put("category", "general"); put("tags", JsonArray(emptyList()))
            put("data_classification", "internal"); put("write_scope", "workspace"); put("is_bot", true); put("bot_profile", profile); put("vm_operator", vm)
        }
    }

    fun submit() {
        if (!canSave) {
            if (brainMissing) { triedCreate = true; moreOpen = true }
            error = when {
                !nameValid -> "Add a display name (at least 2 characters) to continue."
                brainMissing -> "Pick a brain first."
                else -> null
            }
            return
        }
        saving = true
        error = null
        scope.launch {
            if (editBotId != null) {
                val profile = JsonObject(storedProfile + mapOf(
                    "displayName" to JsonPrimitive(displayName.trim()), "tagline" to JsonPrimitive(tagline), "welcomeMessage" to JsonPrimitive(welcome),
                    "accentColor" to JsonPrimitive(accent), "botCategory" to JsonPrimitive(category),
                ))
                val body = buildJsonObject {
                    put("system_prompt", systemPrompt); put("allowed_tools", JsonArray(tools.map { JsonPrimitive(it) }))
                    // An untouched look stays as saved.
                    val lookAvatar = look.avatar?.takeIf { look.dirty }
                    // Runtime/brain/view only when the picker changed them: an untouched record stays as saved.
                    val layerKeys = if (layersDirty) mapOf("botBrain" to botBrainToSave(), "agentView" to agentViewToSave()) else emptyMap()
                    put("bot_profile", profile); put("config", JsonObject(storedConfig + ("botProfile" to profile) + layerKeys + (if (lookAvatar != null) mapOf("avatar" to lookAvatar) else emptyMap())))
                    if (layersDirty && modelId.isNotEmpty() && provider.isNotEmpty()) { put("model", modelId); put("provider", provider) }
                    (tagline.trim().ifEmpty { description.trim() }).takeIf { it.isNotEmpty() }?.let { put("description", it) }
                }
                when (val r = BotsApi.updateAgent(editBotId, body)) {
                    is BotsResult.Ok -> onDone(listOf(editBotId))
                    is BotsResult.Failed -> error = "Failed to update bot. ${r.message}"
                }
            } else {
                val makeMain = BotFormData.needsMain()
                when (val r = BotsApi.createAgent(createBody(makeMain))) {
                    is BotsResult.Ok -> { look.syncAsset(r.value); onDone(listOf(r.value)) }
                    is BotsResult.Failed -> if (r.status == 428 || isNoComputerMessage(r.message)) {
                        // No computer: save the bot to the account; it runs when a computer connects.
                        val brief = description.trim().ifEmpty { systemPrompt.trim() }
                        when (val a = BotsApi.saveAccountBot(displayName.trim(), brief)) {
                            is BotsResult.Ok -> onDone(emptyList())
                            is BotsResult.Failed -> error = "Couldn’t save the bot: ${a.message}"
                        }
                    } else error = "Couldn’t create the bot: ${r.message}"
                }
            }
            saving = false
        }
    }

    @Composable
    fun AgentPicker() {
        AgentLayersPicker(
            model = layers, query = layersQuery, onQuery = { layersQuery = it },
            onChange = { ch ->
                botBrainDraft = ch.botBrain
                agentViewDraft = ch.agentView
                layersNote = ch.note
                layersDirty = true
            },
            note = layersNote,
            runtimesLoading = registry is RegistryState.Loading,
            registryNotice = when (val st = registry) {
                is RegistryState.Stale -> RegistryNotice("Couldn't load the latest runtimes. Showing the saved list.") { scope.launch { RuntimeRegistry.load(context, force = true) } }
                is RegistryState.Error -> RegistryNotice("Couldn't load the runtimes. ${st.message}") { scope.launch { RuntimeRegistry.load(context, force = true) } }
                else -> null
            },
            brainsLoading = brainsLoading, brainsError = brainsError.takeIf { brains.isEmpty() },
            onOpenConnections = host?.openConnections,
            botFace = editRecord?.let { rec -> @Composable { size: androidx.compose.ui.unit.Dp -> BotAvatar(rec, size) } },
        )
    }

    val formScroll = rememberScrollState()
    LibrarySheet(
        dockScroll = rememberDockOffset(formScroll),
        title = if (editing) "Edit bot" else "Create bot", testTag = if (editing) "editBotSheet" else "newBotSheet", onDismiss = onDismiss,
        leading = LibrarySheetAction("Cancel", enabled = !saving, testTag = "botFormCancel", onClick = onDismiss),
        trailing = LibrarySheetAction(if (editing) (if (saving) "Saving…" else "Save bot") else (if (saving) "Creating…" else "Create"), enabled = canSave || !saving, bold = true, testTag = "botFormSave", onClick = ::submit),
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 680.dp).verticalScroll(formScroll).imePadding().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            if (host?.signedIn == false) Text(if (editing) "Sign in to edit this bot." else "Sign in to make a bot.", color = c.textSecondary, fontSize = 14.sp)
            (error ?: look.error)?.let { ErrorLine(it, Modifier.padding(horizontal = 0.dp)) }
            when {
                loading -> LibrarySpinner("Loading the bot")
                loadError != null -> ListState(false, loadError, true, "Couldn't load this bot", "") { scope.launch { loadBot() } }
                else -> {
                    LibraryField("", displayName, "Name your bot", "botFormName") { displayName = it; look.push(displayName = it) }
                    if (editing && handle.isNotEmpty()) Text("Handle: @$handle", color = c.textTertiary, fontSize = 12.sp)
                    AccentRow(if (editing) BotFormData.editAccents else BotFormData.createAccents, accent) { accent = it; look.push(accent = it) }
                    Label("Look")
                    BotLookEditor(look)
                    if (editing) {
                        LibraryField("Tagline", tagline, "What it does, in a line", "botFormTagline") { tagline = it }
                        LibraryField("Welcome message", welcome, "Shown at the top of a fresh chat", "botFormWelcome", singleLine = false, minHeight = 64) { welcome = it }
                        LibraryField("Job instructions", systemPrompt, "Your job: …", "botFormPrompt", singleLine = false, minHeight = 140) { systemPrompt = it }
                        ToolsChips(tools)
                        SectionTitle("Runtime, brain and bot", "How it works, how it thinks and who it is.")
                        AgentPicker()
                    } else {
                        Row(Modifier.clickable { moreOpen = !moreOpen }.testTag("botFormMore").padding(vertical = 6.dp)) {
                            Text("More options", color = c.textSecondary, fontSize = 14.sp)
                            Text(" · role, runtime, brain, computer", color = c.textTertiary, fontSize = 14.sp)
                        }
                        if (moreOpen) Column(verticalArrangement = Arrangement.spacedBy(18.dp)) {
                            Label("What it does")
                            PillRow(BotFormData.categories, BotFormData.categories.first { it.first == category }, { it.second }, { "botFormCategory${it.first}" }) { category = it.first }
                            LibraryField("", description, "e.g. Works out unit economics and pricing, and runs the monthly close. Reads Stripe and our sheets. Never moves money or emails customers.", "botFormDescription", singleLine = false, minHeight = 80) { description = it }
                            Note("We draft its instructions and tools from this. You can edit both later.")
                            SectionTitle("Job & Tools", "What this bot does, and what it is allowed to use. Saved with the bot when you create it.")
                            LibraryField("Job instructions", systemPrompt, "Your job: …\n\nYou do:\n- …\n\nYou do not:\n- …", "botFormPrompt", singleLine = false, minHeight = 160) { systemPrompt = it }
                            Note("This becomes the bot's system prompt. State the job plainly — what it does and what it does not do. Optional: the platform adds identity and computer context at runtime.")
                            ToolsChips(tools)
                            SectionTitle("Computer & Runtime", "Your bot gets its own always-on desktop in Computer Cloud. Files, tools, and browser state persist between sessions.")
                            ToggleRow("Persistent desktop", "Provisioned when you create the bot, bound to it by id. The same computer is reused every time you open the bot.", desktopEnabled, "botFormDesktop") { desktopEnabled = it }
                            if (desktopEnabled) {
                                Label("Size")
                                Note("Bigger desktops cost more disk on the host — each bot's allocation counts against how many bots the machine can hold. Start small and resize later if the bot outgrows it.")
                                BotFormData.desktopPresets.forEach { p -> ChoiceRow(p.label, p.detail, desktopPreset == p.id, "botFormDesktop${p.id}") { desktopPreset = p.id } }
                                quotaLine?.let { Note(it) }
                                Note("The desktop starts provisioning when you hit Create bot. You can watch its status here and on the bot card.")
                            }
                            SectionTitle("Runtime, brain and bot", "How it works, how it thinks and who it is. Allternit keeps the policy, approvals, memory and record.")
                            AgentPicker()
                            if (brainMissing && triedCreate) ErrorLine("Pick a runtime and brain to create this bot", Modifier.padding(0.dp))
                            Label("Gizzi knowledge")
                            if (knowledgeBrains.isEmpty()) Text("No Gizzi knowledge brains found. The bot uses the brain picked above.", color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.testTag("botFormNoKnowledge"))
                            else PillRow(listOf("" to "Platform model") + knowledgeBrains, (listOf("" to "Platform model") + knowledgeBrains).first { it.first == knowledgeBrainId }, { it.second }, { "botFormKnowledge${it.first}" }) { knowledgeBrainId = it.first }
                            Text(if (advancedOpen) "▾ Advanced" else "▸ Advanced", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, modifier = Modifier.clickable { advancedOpen = !advancedOpen }.testTag("botFormAdvanced"))
                            if (advancedOpen) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text("Max iterations: $maxIterations", color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                                    Pill("−", "botFormIterLess", enabled = maxIterations > 1) { maxIterations-- }
                                    Pill("+", "botFormIterMore", enabled = maxIterations < 50) { maxIterations++ }
                                }
                                Note("Tool calls a bot may take on one task.")
                                if (layers.runtimeId != "allternit") {
                                    LibraryField("Native session id", nativeSessionId, "Leave empty to bind on first start", "botFormNativeSession") { nativeSessionId = it }
                                    Note("Resumes this ${layers.runtimeName} session. Does not fall back to cloud.")
                                }
                                Text("Temperature: ${String.format(java.util.Locale.US, "%.1f", temperature)}", color = c.textPrimary, fontSize = 14.sp)
                                Slider(temperature, { temperature = (it * 10).toInt() / 10f }, valueRange = 0f..2f, steps = 19, modifier = Modifier.testTag("botFormTemperature").semantics { contentDescription = "Temperature" })
                            }
                            RowGroup(Modifier.padding(horizontal = 0.dp)) {
                                NavRow("Bring a Connected bot instead", DesignR.drawable.ph_plugs_connected, null, "botFormVendor", last = false) { vendorOpen = true }
                                NavRow("Import a bot", DesignR.drawable.ph_upload_simple, null, "botFormImport", last = onBrowseTemplates == null) { importOpen = true }
                                if (onBrowseTemplates != null) NavRow("Browse team templates", com.allternit.core.design.R.drawable.ph_squares_four, null, "botFormTemplates") { onBrowseTemplates() }
                            }
                        }
                    }
                }
            }
            Gap(12.dp)
        }
    }
    if (vendorOpen) VendorConnectSheet(offerMain = false, onDismiss = { vendorOpen = false }) { first, main ->
        vendorOpen = false
        onDone(listOfNotNull(main ?: first))
    }
    if (importOpen) ImportBotSheet(onDismiss = { importOpen = false }, backend = host?.backend) { ids -> importOpen = false; onDone(ids) }
}

@Composable private fun Label(t: String) = Text(t, color = AllternitTheme.colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
@Composable private fun Note(t: String) = Text(t, color = AllternitTheme.colors.textTertiary, fontSize = 12.sp)

@Composable
private fun SectionTitle(title: String, sub: String) = Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
    Text(title, color = AllternitTheme.colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    Text(sub, color = AllternitTheme.colors.textSecondary, fontSize = 12.5.sp)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AccentRow(colors: List<String>, selected: String, onPick: (String) -> Unit) {
    val c = AllternitTheme.colors
    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        colors.forEach { hex ->
            val on = hex.equals(selected, ignoreCase = true)
            Box(
                Modifier.size(30.dp).clip(CircleShape).background(hexColor(hex)).border(if (on) 3.dp else 0.dp, c.textPrimary, CircleShape)
                    .testTag("botFormAccent$hex").clickable(role = Role.RadioButton) { onPick(hex) }.semantics { contentDescription = "Accent $hex" + if (on) ", selected" else "" },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ToolsChips(tools: MutableList<String>) {
    val c = AllternitTheme.colors
    Label("Tools")
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        BotFormData.tools.forEach { (id, label) ->
            val on = id in tools
            Text(
                (if (on) "✓ " else "") + label, color = if (on) c.bgPrimary else c.textPrimary, fontSize = 13.sp,
                modifier = Modifier.clip(CircleShape).background(if (on) c.textPrimary else c.fillNeutral).testTag("botFormTool$id")
                    .clickable(role = Role.Checkbox) { if (on) tools.remove(id) else tools.add(id) }.padding(horizontal = 12.dp, vertical = 7.dp),
            )
        }
    }
    val extra = tools.count { id -> BotFormData.tools.none { it.first == id } }
    Note(when {
        tools.isEmpty() -> "No tools — chat only"
        extra > 0 -> "Also on from the template: $extra more tool${if (extra == 1) "" else "s"}."
        else -> "What this bot is allowed to use. Saved with the bot when you create it."
    })
}

@Composable
private fun ChoiceRow(title: String, detail: String?, on: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPanel).border(BorderStroke(if (on) 1.5.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle), RoundedCornerShape(12.dp))
            .testTag(testTag).clickable(role = Role.RadioButton, onClick = onClick).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            detail?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
        }
        if (on) Text("✓", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Bold)
    }
}

/** The model list grouped by provider (iOS BotFormSheet modelPicker / BotBrainPickerSheet list). */
@Composable
private fun ModelPickerSheet(host: BotsHost?, title: String, currentId: String?, saving: Boolean = false, saveError: String? = null, onSave: ((ModelOption) -> Unit)? = null, onDismiss: () -> Unit, onPick: (ModelOption) -> Unit) {
    val c = AllternitTheme.colors
    var models by remember { mutableStateOf<List<ModelOption>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var selection by remember { mutableStateOf(currentId) }
    LaunchedEffect(Unit) {
        val (m, e) = loadModels(host)
        models = m; error = e; loading = false
    }
    LibrarySheet(
        title = title, testTag = "botModelPicker", onDismiss = onDismiss,
        leading = LibrarySheetAction(if (onSave != null) "Cancel" else "Close", onClick = onDismiss),
        trailing = onSave?.let { save -> LibrarySheetAction(if (saving) "Saving…" else "Save", enabled = !saving && selection != currentId && models.any { it.id == selection }, bold = true, testTag = "botModelSave") { models.firstOrNull { it.id == selection }?.let(save) } },
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 600.dp).verticalScroll(rememberScrollState()).padding(bottom = 20.dp)) {
            when {
                loading -> LibrarySpinner("Loading models")
                error != null && models.isEmpty() -> Text(error ?: "", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(20.dp))
                models.isEmpty() -> com.allternit.core.design.InlineEmpty("No models yet. Connect a model provider in Settings.", Modifier.padding(horizontal = 20.dp), art = com.allternit.core.design.EmptyArtKind.Model)
                else -> models.groupBy { it.provider }.forEach { (prov, list) ->
                    SectionHeader(prov)
                    RowGroup {
                        list.forEachIndexed { i, m ->
                            Row(
                                Modifier.fillMaxWidth().testTag("botModel${m.id}").clickable { selection = m.id; if (onSave == null) onPick(m) }.padding(horizontal = 16.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(Modifier.weight(1f)) {
                                    Text(m.name, color = c.textPrimary, fontSize = 15.sp)
                                    m.description?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 2) }
                                }
                                if (selection == m.id) Text("✓", color = c.textPrimary, fontWeight = FontWeight.Bold)
                            }
                            if (i < list.lastIndex) Hairline()
                        }
                    }
                }
            }
            saveError?.let { ErrorLine(it) }
        }
    }
}

/** Pick a Brain (iOS BotBrainPickerSheet): saves the bot's model and provider. */
@Composable
fun BotBrainPickerSheet(bot: BotRecord, host: BotsHost?, onDismiss: () -> Unit, onSaved: () -> Unit) {
    val scope = rememberCoroutineScope()
    var saving by remember { mutableStateOf(false) }
    var saveError by remember { mutableStateOf<String?>(null) }
    val current = if (bot.model.isNotEmpty() && bot.provider.isNotEmpty()) "${bot.provider}/${bot.model}" else null
    ModelPickerSheet(host, "Pick a Brain", current, saving, saveError, onSave = { m ->
        saving = true
        saveError = null
        scope.launch {
            val short = m.id.substringAfter('/')
            when (val r = BotsApi.updateAgent(bot.id, buildJsonObject { put("model", short); put("provider", m.provider) })) {
                is BotsResult.Ok -> onSaved()
                is BotsResult.Failed -> saveError = r.message
            }
            saving = false
        }
    }, onDismiss = onDismiss, onPick = {})
}

/**
 * The bot's Model row (FEEDBACK 94): runtime · brain, opening the same Runtime · Brain · Bot sheet the composer chip
 * opens ([com.allternit.feature.bots.runtimes.RuntimeSheet]), scoped to this bot. A pick saves to the bot like the chips do.
 */
@Composable
internal fun BotModelRow(bot: BotRecord, backend: com.allternit.feature.chat.ChatBackend?, nav: BotNavigator, onChanged: () -> Unit, testTag: String, last: Boolean = true, onOpenConnections: (() -> Unit)? = null) {
    val agent = com.allternit.feature.bots.runtimes.rememberBotAgentState(bot) { id -> nav.open(BotRoute.Page(id)) }
    val registry by RuntimeRegistry.state.collectAsState()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var brains by remember { mutableStateOf<List<BrainOption>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var open by remember { mutableStateOf(false) }
    LaunchedEffect(bot.id) {
        brains = loadModels(backend).first.filter { !it.provider.startsWith("openrouter") }
            .map { m -> BrainOption(m.provider, if (m.provider == "ondevice" || '/' !in m.id) m.id else m.id.substringAfter('/'), m.name.ifEmpty { m.id }) }
            .distinctBy { it.key }
        loading = false
    }
    val model = AgentLayersModel(
        botBrain = agent.botBrain, agentView = agent.agentView, runtimes = registry.runtimes.ifEmpty { listOf(BUILT_IN_ALLTERNIT) }, brains = brains,
        bots = agent.bots, botId = bot.id, botName = bot.displayName, locked = agent.connected, vendorName = agent.vendor,
    )
    val summary = listOf(model.runtimeName, model.brainName).filter { it.isNotBlank() }.joinToString(" · ").ifEmpty { if (bot.model.isEmpty()) "Default" else bot.modelShort }
    NavRow("Model", com.allternit.core.design.R.drawable.ph_cpu, summary, testTag, last = last) { open = true }
    if (open) {
        val notice = when (val s = registry) {
            is RegistryState.Stale -> RegistryNotice("Couldn't load the latest runtimes. Showing the saved list. ${s.message}") { scope.launch { RuntimeRegistry.load(context, force = true) } }
            is RegistryState.Error -> RegistryNotice("Couldn't load the runtimes. ${s.message}") { scope.launch { RuntimeRegistry.load(context, force = true) } }
            else -> null
        }
        com.allternit.feature.bots.runtimes.RuntimeSheet(
            model, onDismiss = { open = false; onChanged() }, onChange = { ch -> agent.apply(ch) },
            note = agent.note, registryNotice = notice, brainsLoading = loading, onOpenConnections = onOpenConnections,
            onPickBot = { open = false; agent.onOpenBot(bot.id) },
        )
    }
}

/** New from Template (iOS AgentTemplateSheet): pick one, confirm, create with the default model. */
@Composable
fun AgentTemplateSheet(onDismiss: () -> Unit, teamStarter: TeamTemplateStarter? = null, preselectIds: List<String> = emptyList(), onConfirm: (AgentTemplate) -> Unit) {
    val c = AllternitTheme.colors
    val catalog = BundledTemplates.get(LocalContext.current)
    var openTeam by remember { mutableStateOf<TeamTemplate?>(null) }
    val scope = rememberCoroutineScope()
    var templates by remember { mutableStateOf<List<AgentTemplate>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var error by remember { mutableStateOf<String?>(null) }
    var pending by remember { mutableStateOf<AgentTemplate?>(null) }
    suspend fun load() {
        loading = true
        when (val r = BotsApi.listTemplates()) {
            is BotsResult.Ok -> { templates = r.value; error = null }
            is BotsResult.Failed -> error = r.message
        }
        loading = false
    }
    LaunchedEffect(Unit) { load() }
    // A gift-email link: the first id the bundled catalog knows is set up ready to confirm; none known leaves the gallery.
    LaunchedEffect(preselectIds) {
        val b = preselectIds.firstNotNullOfOrNull { id -> catalog.bots.firstOrNull { it.id == id } }
        if (b != null) pending = AgentTemplate(BundledTemplates.ID_PREFIX + b.id, b.name, b.tagline, b.category)
        else preselectIds.firstNotNullOfOrNull { id -> catalog.teams.firstOrNull { it.id == id } }?.let { openTeam = it }
    }
    LibrarySheet(title = "New from Template", testTag = "agentTemplateSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Close", onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 600.dp).verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
            BundledTemplatesSection(catalog, onPickBot = { b -> pending = AgentTemplate(BundledTemplates.ID_PREFIX + b.id, b.name, b.tagline, b.category) }, onPickTeam = { openTeam = it })
            if (!ListState(loading, error, templates.isEmpty(), "Couldn't load templates", "No templates yet.", com.allternit.core.design.EmptyArtKind.Sheets) { scope.launch { load() } }) {
                RowGroup {
                    templates.forEachIndexed { i, t ->
                        Column(Modifier.fillMaxWidth().testTag("agentTemplate${t.id}").clickable { pending = t }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                            Text(t.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                            if (t.description.isNotEmpty()) Text(t.description, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2)
                        }
                        if (i < templates.lastIndex) Hairline()
                    }
                }
            }
        }
    }
    openTeam?.let { t -> TeamTemplateSheet(t, catalog, teamStarter, onDismiss = { openTeam = null }) }
    pending?.let { t ->
        LibrarySheet(title = "Create ${t.name}?", testTag = "agentTemplateConfirm", onDismiss = { pending = null }, leading = LibrarySheetAction("Cancel") { pending = null }, trailing = LibrarySheetAction("Create", bold = true, testTag = "agentTemplateCreate") { pending = null; onConfirm(t) }) {
            Text("This creates a new agent from the template with your default model.", color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.padding(20.dp))
        }
    }
}

/** A vendor product (iOS ConnectProduct, `gateway/connect`). */
private data class ConnectProduct(val product: String, val name: String, val offers: String, val connected: Boolean, val bots: List<Pair<String, String>>, val signInText: String, val terms: String?, val verifiedLive: Boolean)

/**
 * Which product of the Connect list a runtime of a pack points at: the product id is the runtime id (`grok-bot`) or the runtime id
 * without its `meta-` prefix (`meta-muse` is product `muse`). Null when none match, so the list stays up.
 */
internal fun connectProductIndexFor(productIds: List<String>, runtimeIds: List<String>): Int? {
    for (rid in runtimeIds) {
        val i = productIds.indexOfFirst { it == rid || it == rid.removePrefix("meta-") }
        if (i >= 0) return i
    }
    return null
}

private fun connectProduct(o: JsonObject): ConnectProduct? {
    val id = o.str("product") ?: o.str("id") ?: return null
    return ConnectProduct(
        id, o.str("name") ?: id, o.str("offers").orEmpty(), o.str("status") == "ready" || o.bool("connected") == true,
        o.list("bots").mapNotNull { b -> (b.str("botId") ?: return@mapNotNull null) to (b.str("name") ?: "Bot") },
        o.str("signIn") ?: o.str("signInText") ?: "Sign in on your computer", o.str("terms"), o.bool("verifiedLive") == true,
    )
}

/**
 * Bring a Connected bot (iOS VendorConnectView + VendorProductView): the products your computer can
 * connect, then one-step connect with sign-in polling, consent, extra fields and "Make it my main bot".
 */
@Composable
fun VendorConnectSheet(offerMain: Boolean, onDismiss: () -> Unit, focusRuntimeIds: List<String> = emptyList(), onConnected: (firstBotId: String?, mainBotId: String?) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var products by remember { mutableStateOf<List<ConnectProduct>?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var unsupported by remember { mutableStateOf(false) }
    var open by remember { mutableStateOf<ConnectProduct?>(null) }
    suspend fun load() {
        loadError = null
        when (val r = LibraryNet.get("gateway/connect")) {
            is ApiResult.Ok -> products = r.value.obj.list("products").mapNotNull(::connectProduct)
            is ApiResult.HttpError -> if (r.status == 404) unsupported = true else loadError = r.friendly("connect a bot")
            else -> loadError = r.friendly("connect a bot")
        }
    }
    LaunchedEffect(Unit) { load() }
    // An `allternit://connect/<pack>` link names runtimes of that pack: open the matching product's sign-in once the list is in.
    var focused by remember { mutableStateOf(false) }
    LaunchedEffect(products) {
        val list = products ?: return@LaunchedEffect
        if (focused || focusRuntimeIds.isEmpty()) return@LaunchedEffect
        focused = true
        connectProductIndexFor(list.map { it.product }, focusRuntimeIds)?.let { open = list[it] }
    }
    val p = open
    if (p != null) { VendorProductSheet(p, offerMain, onDismiss = { open = null }, onConnected = onConnected); return }
    LibrarySheet(title = "Add a Connected bot", testTag = "vendorConnectSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Close", onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
            val list = products
            when {
                unsupported -> Text("One-step connect needs a newer Allternit on your computer. Update it, then try again.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
                loadError != null -> ListState(false, "Connected bots connect through it. $loadError", true, "Couldn’t reach your computer", "") { scope.launch { load() } }
                list == null -> LibrarySpinner("Loading")
                else -> {
                    RowGroup {
                        list.forEachIndexed { i, prod ->
                            Row(Modifier.fillMaxWidth().testTag("vendor${prod.product}").clickable { open = prod }.padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            com.allternit.core.design.AppLogo(prod.name, id = prod.product, size = 40.dp)
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                Text(prod.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                                Text(prod.offers, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2)
                                Text(if (prod.connected) "Connected · ${prod.bots.size} bot${if (prod.bots.size == 1) "" else "s"}" else prod.signInText, color = c.textTertiary, fontSize = 12.sp)
                            }
                            }
                            if (i < list.lastIndex) Hairline()
                        }
                    }
                    Text("Use a subscription you already pay for. Connect once and every chat, GPT, Project, Gem or bot you have there becomes an Allternit bot.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(20.dp))
                }
            }
        }
    }
}

@Composable
private fun VendorProductSheet(p: ConnectProduct, offerMain: Boolean, onDismiss: () -> Unit, onConnected: (String?, String?) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var result by remember { mutableStateOf<JsonObject?>(null) }
    var busy by remember { mutableStateOf(false) }
    var waiting by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var makeMain by remember { mutableStateOf(offerMain) }
    val fields = remember { mutableStateOf(mapOf<String, String>()) }
    val status = result.str("status")
    val extras: List<Triple<String, String, Boolean>> = when {
        p.product == "claude-managed-agents" && status != "ready" -> listOf(Triple("apiKey", "Anthropic API key", true))
        p.product == "muse" && status != "ready" -> listOf(Triple("agentAddress", "Muse WhatsApp number", false), Triple("phoneNumberId", "WhatsApp phone number ID", false), Triple("accessToken", "WhatsApp access token", true), Triple("appSecret", "Meta app secret", true))
        else -> emptyList()
    }
    val bots = result.list("bots").mapNotNull { b -> (b.str("botId") ?: return@mapNotNull null) to (b.str("name") ?: "Bot") }.ifEmpty { p.bots }
    fun run(acceptTerms: Boolean = false, polls: Int = 0) {
        busy = true
        error = null
        scope.launch {
            val body = buildJsonObject {
                put("product", p.product)
                if (acceptTerms) put("acceptTerms", true)
                if (makeMain) put("makeMain", true)
                fields.value.filterValues { it.isNotBlank() }.takeIf { it.isNotEmpty() }?.let { f -> put("fields", buildJsonObject { f.forEach { (k, v) -> put(k, v) } }) }
            }
            when (val r = LibraryNet.send("POST", "gateway/connect", body)) {
                is ApiResult.Ok -> {
                    val o = r.value.obj
                    result = o
                    when (o.str("status")) {
                        "ready" -> { waiting = false; val ids = o.list("bots").mapNotNull { it.str("botId") }; onConnected(ids.firstOrNull(), if (makeMain) o.str("mainBotId") ?: ids.firstOrNull() else null) }
                        "needs_sign_in" -> if (polls < 100) { waiting = true; busy = false; delay(3_000); run(polls = polls + 1); return@launch }
                    }
                }
                else -> error = r.friendly("connect ${p.name}")
            }
            busy = false
        }
    }
    LibrarySheet(
        title = p.name, testTag = "vendorProductSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Close", onClick = onDismiss),
        trailing = LibrarySheetAction(if (status == "needs_consent") "Agree & connect" else if (busy) "Connecting…" else "Connect", enabled = !busy && status != "ready", bold = true, testTag = "vendorConnect") { run(acceptTerms = status == "needs_consent") },
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(p.offers, color = c.textSecondary, fontSize = 14.sp)
            if (!p.verifiedLive) Note("Not yet verified live — no real account has been run through this connection yet.")
            result?.let { r ->
                Label(r.str("statusText") ?: (status ?: "").replace('_', ' ').replaceFirstChar { it.uppercase() })
                val msg = if (status == "needs_sign_in") "A ${p.name} window is open on your computer. Sign in there; this checks again on its own." else r.str("message").orEmpty()
                if (msg.isNotEmpty()) Text(msg, color = c.textSecondary, fontSize = 13.sp)
                if (status != "ready") (r["steps"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.content }?.forEachIndexed { i, s -> Note("${i + 1}. $s") }
                if (waiting) LibrarySpinner("Waiting for sign-in")
            }
            if (status == "needs_consent") (result.str("terms") ?: p.terms)?.let { Label("Before you connect"); Note(it) }
            extras.forEach { (key, label, _) -> LibraryField(label, fields.value[key].orEmpty(), label, "vendorField$key") { fields.value = fields.value + (key to it) } }
            if (bots.isNotEmpty()) { Label("Bots"); bots.forEach { Text("• ${it.second}", color = c.textPrimary, fontSize = 14.sp) } }
            if (offerMain && status != "ready") ToggleRow("Make it my main bot", null, makeMain, "vendorMakeMain") { makeMain = it }
            error?.let { ErrorLine(it, Modifier.padding(0.dp)) }
        }
    }
}

/** A bot from a team file (iOS ImportedBotSpec). */
private data class ImportedBot(val name: String, val description: String, val systemPrompt: String, val tagline: String, val welcome: String, val color: String)

/** iOS TeamFileParser.parse: openmaus package / team, `{bots}`, or a single bot. */
private fun parseTeam(text: String): Pair<String, List<ImportedBot>> {
    val json = runCatching { com.allternit.core.api.ApiJson.default.parseToJsonElement(text) as? JsonObject }.getOrNull() ?: throw IllegalArgumentException("This isn't a team file or bot package.")
    fun s(o: JsonObject?, k: String) = o.str(k)?.trim().orEmpty()
    fun member(m: JsonObject): ImportedBot? {
        val name = s(m, "displayName").ifEmpty { s(m, "name") }.ifEmpty { return null }
        val title = s(m, "title")
        val color = s(m.child("appearance"), "color").ifEmpty { s(m, "accentColor").ifEmpty { "#B08D6E" } }
        return ImportedBot(name, s(m, "description").ifEmpty { title }, s(m, "systemPrompt"), s(m, "tagline").ifEmpty { title }, s(m, "welcomeMessage"), color)
    }
    val format = s(json, "format")
    val (name, bots) = when {
        format == "openmaus.package" && json.child("package") != null -> s(json.child("package"), "name") to json.child("package").list("agents").mapNotNull(::member)
        format == "openmaus.team" && json.child("team") != null -> s(json.child("team"), "name") to json.child("team").list("members").mapNotNull(::member)
        json["bots"] is JsonArray -> s(json, "name") to json.list("bots").mapNotNull(::member)
        else -> member(json)?.let { it.name to listOf(it) } ?: throw IllegalArgumentException("This file has no bots in it.")
    }
    if (bots.isEmpty()) throw IllegalArgumentException("This team file has no bots in it.")
    if (bots.size > 200) throw IllegalArgumentException("A team file can have at most 200 bots.")
    return name.ifEmpty { "Imported team" } to bots
}

/**
 * Import a bot (iOS ImportBotSheet): an Allternit team file (.json) or a bot package (.zip), from a
 * file or a link. Team bots are created like plain bots; a package's memory, skills, tasks and docs
 * are copied to the computer (BotZip). The first bot becomes the main bot when the account has none.
 */
@Composable
fun ImportBotSheet(onDismiss: () -> Unit, backend: com.allternit.feature.chat.ChatBackend? = null, onImported: (List<String>) -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var source by remember { mutableStateOf("file") }
    var link by remember { mutableStateOf("") }
    var team by remember { mutableStateOf<Pair<String, List<ImportedBot>>?>(null) }
    var pkg by remember { mutableStateOf<BotZip.Package?>(null) }
    var pkgWarnings by remember { mutableStateOf<List<String>>(emptyList()) }
    var reading by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val made = remember { mutableStateListOf<String>() }
    val failures = remember { mutableStateListOf<String>() }

    fun read(bytes: ByteArray?, name: String) {
        team = null; pkg = null; pkgWarnings = emptyList()
        if (bytes == null) { error = "Couldn't read the file."; return }
        if (BotZip.looksLikeZip(bytes) || name.endsWith(".zip", ignoreCase = true)) {
            try { pkg = BotZip.load(bytes); error = null } catch (e: BotZipException) { error = e.message }
            return
        }
        try { team = parseTeam(bytes.decodeToString()); error = null } catch (e: IllegalArgumentException) { error = e.message }
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        reading = true
        scope.launch {
            val bytes = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                runCatching { context.contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
            }
            read(bytes, uri.lastPathSegment.orEmpty())
            reading = false
        }
    }
    fun fetchLink() {
        val url = link.trim()
        reading = true
        scope.launch {
            val bytes = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                runCatching { okhttp3.OkHttpClient().newCall(okhttp3.Request.Builder().url(url).build()).execute().use { if (it.isSuccessful) it.body?.bytes() else null } }.getOrNull()
            }
            if (bytes == null) error = "Couldn't download that file. Check the link and try again." else read(bytes, url.substringBefore('?'))
            reading = false
        }
    }
    fun runImport() {
        busy = true
        error = null
        failures.clear()
        val p = pkg
        if (p != null) {
            scope.launch {
                try {
                    val (id, warnings) = BotZip.importPackage(p, backend, BotFormData.needsMain())
                    pkgWarnings = warnings
                    busy = false
                    if (warnings.isEmpty()) onImported(listOf(id)) else { made.add(id) }
                } catch (e: BotZipException) {
                    error = e.message
                    busy = false
                }
            }
            return
        }
        val t = team ?: run { busy = false; return }
        scope.launch {
            val ids = mutableListOf<String>()
            var needsMain = BotFormData.needsMain()
            for (b in t.second) {
                if (b.name in made) continue
                when (val r = BotsApi.createAgent(BotFormData.plainBody(b.name, b.description, b.systemPrompt, b.tagline, b.welcome, b.color, needsMain))) {
                    is BotsResult.Ok -> { ids.add(r.value); made.add(b.name); needsMain = false }
                    is BotsResult.Failed -> failures.add("${b.name}: ${r.message}")
                }
            }
            busy = false
            if (ids.isNotEmpty()) onImported(ids) else if (failures.isEmpty()) onDismiss()
        }
    }
    val pkgDone = pkg != null && made.isNotEmpty()
    LibrarySheet(
        title = "Import a bot", testTag = "importBotSheet", onDismiss = onDismiss,
        leading = LibrarySheetAction("Cancel", enabled = !busy, onClick = onDismiss),
        trailing = when {
            pkgDone -> LibrarySheetAction("Done", bold = true, testTag = "importBotDone") { onImported(made.toList()) }
            team != null || pkg != null -> LibrarySheetAction(if (busy) "Importing…" else if (failures.isEmpty()) "Import" else "Retry", enabled = !busy, bold = true, testTag = "importBotRun", onClick = ::runImport)
            else -> null
        },
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            PillRow(listOf("file" to "From a file", "url" to "From a link"), if (source == "file") "file" to "From a file" else "url" to "From a link", { it.second }, { "importSource${it.first}" }) { source = it.first }
            if (source == "file") Pill("Choose a team file or bot package", "importChooseFile", enabled = !busy && !reading) { picker.launch(arrayOf("application/json", "text/plain", "application/zip")) }
            else {
                LibraryField("", link, "https://github.com/…/team.json or bot.zip", "importLink") { link = it }
                Pill("Read the file", "importReadLink", enabled = !busy && link.trim().startsWith("http")) { fetchLink() }
            }
            if (reading) LibrarySpinner("Reading the file…")
            Note("Bring in bots you already have: an Allternit team file (.json), or a bot package (.zip) exported from Allternit.")
            team?.let { (name, bots) ->
                Label("$name · ${bots.size} bot${if (bots.size == 1) "" else "s"}")
                bots.forEach { b ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(b.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                            if (b.tagline.isNotEmpty()) Text(b.tagline, color = c.textSecondary, fontSize = 12.sp, maxLines = 2)
                        }
                        if (b.name in made) Text("✓", color = com.allternit.core.design.AllternitStatic.StatusSuccess, fontWeight = FontWeight.Bold)
                        else if (failures.any { it.startsWith(b.name + ":") }) Text("!", color = com.allternit.core.design.AllternitStatic.StatusError, fontWeight = FontWeight.Bold)
                    }
                }
            }
            pkg?.let { p ->
                val pv = p.preview
                Column(Modifier.fillMaxWidth().testTag("importPackagePreview"), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Label(pv.name.ifEmpty { "Bot package" } + (pv.category?.let { " · $it" } ?: ""))
                    if (pv.description.isNotEmpty()) Text(pv.description, color = c.textSecondary, fontSize = 13.sp, maxLines = 4)
                    if (pv.contents.isNotEmpty()) Note(pv.contents.joinToString(" · "))
                    Note("${pv.fileCount} file${if (pv.fileCount == 1) "" else "s"} go to your computer")
                    pv.warnings.forEach { Note(it) }
                    if (pkgDone) Text("✓ Imported", color = com.allternit.core.design.AllternitStatic.StatusSuccess, fontWeight = FontWeight.Bold)
                }
            }
            if (pkgWarnings.isNotEmpty()) { Label("Imported with problems"); pkgWarnings.forEach { ErrorLine(it, Modifier.padding(0.dp)) } }
            if (failures.isNotEmpty()) { Label("Not imported"); failures.forEach { ErrorLine(it, Modifier.padding(0.dp)) } }
            error?.let { ErrorLine(it, Modifier.padding(0.dp)) }
        }
    }
}

@Suppress("unused") private fun JsonElement?.asObj() = this as? JsonObject
