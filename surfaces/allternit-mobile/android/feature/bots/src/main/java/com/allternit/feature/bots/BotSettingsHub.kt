package com.allternit.feature.bots

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.InlineEmpty
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibrarySearchField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.PillRow
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/*
 * Bot settings as hub rows (Shell IA M1, allternit-ai BotSettingsHub.tsx, #1676): Behavior, Memory, Abilities,
 * Triggers, Knowledge and files, Limits, Runs on, Look. Each row opens its page; back returns to the hub.
 * The pages hold the bot's existing Android controls (moved here, none removed) plus the 12-05 routes:
 *   GET      /api/v1/bots/:id/triggers   (platform #3757)  Schedule, Webhook, Connector event
 *   GET|PUT  /api/v1/bots/:id/abilities  (platform #3760)  connectors, MCP servers, skills, plugins, tools, permission level
 *   GET|PUT  /api/v1/agents/:id/behavior (platform #3762)  Warmth, Enthusiasm, Headers and lists, Emoji + instructions
 * Every load ends in one plain state: ready, signed out (401), not on this runtime yet (404/428 from an older
 * runtime or no computer), or failed.
 */

// MARK: - Data

internal sealed interface BotLoad<out T> {
    data object Loading : BotLoad<Nothing>
    data class Ready<T>(val data: T) : BotLoad<T>
    data object SignedOut : BotLoad<Nothing>
    data object Unavailable : BotLoad<Nothing>
    data class Failed(val message: String) : BotLoad<Nothing>
}

internal enum class TriggerKind(val wire: String, val label: String, val icon: Int, val empty: String, val art: EmptyArtKind, val add: String) {
    Schedule("schedule", "Schedule", DesignR.drawable.ph_calendar_blank, "No schedule yet. A routine wakes this bot at set times.", EmptyArtKind.Calendar, "Add a schedule"),
    Webhook("webhook", "Webhook", DesignR.drawable.ph_webhooks_logo, "No webhook yet. Another service can wake this bot by posting to a link.", EmptyArtKind.Network, "Add a webhook"),
    ConnectorEvent("connector_event", "Connector event", DesignR.drawable.ph_plugs, "No connector event yet. A connected app that offers events can wake this bot.", EmptyArtKind.Apps, "Watch an app event"),
}

internal data class BotTrigger(
    val kind: TriggerKind, val id: String, val name: String, val status: String, val lastFiredAt: String?, val errorReason: String?,
    val cron: String?, val nextRunAt: String?, val source: String?, val event: String?,
) {
    companion object {
        fun parse(o: JsonObject): BotTrigger? {
            fun s(camel: String, snake: String = camel) = o.str(camel) ?: o.str(snake)
            val kind = TriggerKind.entries.firstOrNull { it.wire == o.str("kind") } ?: return null
            return BotTrigger(
                kind, o.str("id") ?: return null, o.str("name").orEmpty(), o.str("status") ?: "active",
                s("lastFiredAt", "last_fired_at"), s("errorReason", "error_reason"), o.str("cron"), s("nextRunAt", "next_run_at"),
                o.str("source"), o.str("event"),
            )
        }
    }
}

internal enum class PermissionLevel(val wire: String, val label: String, val line: String) {
    Ask("ask", "Ask every time", "Safest. Every send, change and run waits for you."),
    LowRisk("low_risk", "Allow low-risk", "Searching, reading and drafting run on their own. Sending, paying, deleting and running code ask first."),
    All("all", "Allow all", "Nothing asks. Use on a bot that works in its own sandbox."),
    ;
    companion object {
        /** A bot with no stored level runs at low_risk, which is how every bot ran before levels. */
        val DEFAULT = LowRisk
        fun of(wire: String?) = entries.firstOrNull { it.wire == wire } ?: DEFAULT
    }
}

internal data class NamedId(val id: String, val name: String, val detail: String? = null)

internal data class BotAbilities(
    val connectors: List<NamedId>, // the MCP connectors bound to the bot (status in detail)
    val mcpServers: List<NamedId>,
    val connectorBindings: Int,
    val skills: List<String>,
    val plugins: List<String>,
    val toolsAllowed: List<String>,
    val toolPermissions: Set<String>,
    val permissionLevel: PermissionLevel,
) {
    val addedCount: Int get() = connectors.size + skills.size + plugins.size + toolsAllowed.size + connectorBindings
    companion object {
        fun parse(o: JsonObject?): BotAbilities {
            fun strings(e: JsonElement?) = (e as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull } ?: emptyList()
            fun objs(key: String) = (o?.get(key) as? JsonArray)?.mapNotNull { it as? JsonObject } ?: emptyList()
            val tools = o?.child("tools")
            return BotAbilities(
                connectors = objs("connectors").mapNotNull { c -> c.str("id")?.let { NamedId(it, c.str("name") ?: it, c.str("status")) } },
                mcpServers = objs("mcp_servers").mapNotNull { c -> c.str("id")?.let { NamedId(it, c.str("name") ?: it, c.str("url")?.removePrefix("https://")?.removePrefix("http://")) } },
                connectorBindings = (o?.get("connector_bindings") as? JsonArray)?.size ?: 0,
                skills = strings(o?.get("skills")), plugins = strings(o?.get("plugins")),
                toolsAllowed = strings(tools?.get("allowed")), toolPermissions = tools?.child("permissions")?.keys ?: emptySet(),
                permissionLevel = PermissionLevel.of(o?.str("permission_level")),
            )
        }
    }
}

/** The four three-stop controls in the web words (MemoryBehaviorView BEHAVIOR_CONTROLS, M8); short = the status line. */
internal enum class BehaviorField(val wire: String, val label: String, val less: String, val more: String, val lessShort: String, val moreShort: String) {
    Warmth("warmth", "Warmth", "Cooler", "Warmer", "Cooler", "Warmer"),
    Enthusiasm("enthusiasm", "Enthusiasm", "Calmer", "Livelier", "Calmer", "Livelier"),
    Headers("headers", "Headers and lists", "Fewer", "More", "Fewer lists", "More lists"),
    Emoji("emoji", "Emoji", "Less", "More", "No emoji", "More emoji"),
}

private val STOPS = listOf("less", "default", "more")

internal data class BotBehavior(val stops: Map<BehaviorField, String>, val instructions: String) {
    companion object {
        fun parse(o: JsonObject?): BotBehavior {
            val e = o?.child("effective")
            return fromStyle(e)
        }

        /** A `style` object (agent-preferences `style`, or a bot's `effective`): missing or unknown stops read as default. */
        fun fromStyle(e: JsonObject?): BotBehavior =
            BotBehavior(BehaviorField.entries.associateWith { f -> e?.str(f.wire)?.takeIf { it in STOPS } ?: "default" }, e?.str("instructions").orEmpty())
    }
}

/** The 12-05 bot settings routes, relative to `/api/v1` (allternit-ai bot-settings-api.ts). */
internal object BotSettingsApi {
    private fun <T> ApiResult<JsonElement>.toLoad(doing: String, map: (JsonElement) -> T): BotLoad<T> = when (this) {
        is ApiResult.Ok -> BotLoad.Ready(map(value))
        is ApiResult.HttpError -> when {
            status == 401 -> BotLoad.SignedOut
            status == 404 || status == 428 || (status == 503 && code == "runtime_unavailable") -> BotLoad.Unavailable
            else -> BotLoad.Failed(friendly(doing))
        }
        else -> BotLoad.Failed(friendly(doing))
    }

    suspend fun triggers(botId: String): BotLoad<List<BotTrigger>> =
        LibraryNet.get("bots/${LibraryNet.escape(botId)}/triggers").toLoad("load this bot's triggers") { j -> j.listUnder("triggers").mapNotNull(BotTrigger::parse) }

    suspend fun abilities(botId: String): BotLoad<BotAbilities> =
        LibraryNet.get("bots/${LibraryNet.escape(botId)}/abilities").toLoad("load this bot's abilities") { j -> BotAbilities.parse(j.obj?.child("abilities")) }

    suspend fun saveAbilities(botId: String, patch: JsonObject): BotLoad<BotAbilities> =
        LibraryNet.send("PUT", "bots/${LibraryNet.escape(botId)}/abilities", patch).toLoad("save this bot's abilities") { j -> BotAbilities.parse(j.obj?.child("abilities")) }

    suspend fun behavior(botId: String): BotLoad<BotBehavior> =
        LibraryNet.get("agents/${LibraryNet.escape(botId)}/behavior").toLoad("load Behavior") { j -> BotBehavior.parse(j.obj) }

    suspend fun saveBehavior(botId: String, style: JsonObject): BotLoad<BotBehavior> =
        LibraryNet.send("PUT", "agents/${LibraryNet.escape(botId)}/behavior", buildJsonObject { put("style", style) }).toLoad("save Behavior") { j -> BotBehavior.parse(j.obj) }

    /** The Catalog list (`connections/catalog`, the same list as Settings › Catalog): id, name, blurb, group. */
    suspend fun catalog(q: String): BotLoad<List<Pair<String?, NamedId>>> {
        val query = "sort=popular&limit=100" + (q.trim().takeIf { it.isNotEmpty() }?.let { "&q=" + LibraryNet.escape(it.take(64)) } ?: "")
        return LibraryNet.get("connections/catalog?$query").toLoad("load the Catalog") { j ->
            j.listUnder("entries").mapNotNull { o -> o.str("id")?.let { id -> o.str("group") to NamedId((o.str("app_id") ?: id).removePrefix("mcp:").lowercase(), o.str("name") ?: id, o.str("blurb")) } }
        }
    }

    /** The plain line for a failed save (web loadFailure wording). */
    fun saveError(l: BotLoad<*>, what: String): String? = when (l) {
        BotLoad.SignedOut -> "Sign in to change $what."
        BotLoad.Unavailable -> "This computer's runtime can't save $what yet."
        is BotLoad.Failed -> "Couldn't save: ${l.message}"
        else -> null
    }
}

/** The list with [id] added to or removed from an allow list where empty means "every one is on" (web nextAllowList). */
internal fun nextAllowList(all: List<String>, current: List<String>, id: String, on: Boolean): List<String> = when {
    current.isEmpty() && on -> current
    current.isEmpty() -> all.filter { it != id }
    on -> (current + id).distinct()
    else -> current.filter { it != id }
}

// MARK: - Hub

internal enum class BotSettingsPage(val title: String, val icon: Int, val tag: String) {
    Behavior("Behavior", DesignR.drawable.ph_chat_text, "behavior"),
    Memory("Memory", DesignR.drawable.ph_brain, "memory"),
    Abilities("Abilities", DesignR.drawable.ph_puzzle_piece, "abilities"),
    CanUse("Can use", DesignR.drawable.ph_key, "canUse"),
    Triggers("Triggers", DesignR.drawable.ph_lightning, "triggers"),
    Knowledge("Knowledge and files", DesignR.drawable.ph_folder, "knowledge"),
    Limits("Limits", DesignR.drawable.ph_shield_check, "limits"),
    RunsOn("Runs on", DesignR.drawable.ph_cpu, "runsOn"),
    Look("Look", DesignR.drawable.ph_paint_brush, "look"),
}

/**
 * The bot's settings (Bot › Settings tab, the bot page's Workspace pill, the chief dock's link): the eight hub
 * rows, then Publish to Marketplace. Replaces the flat AgentDetailView list; every control it had lives on a page.
 * [openPage] opens straight on one page (the bot Memory tab's Files and Behavior tiles); with [onPageClosed] set,
 * leaving a page calls it instead of showing the hub rows.
 */
@Composable
internal fun BotSettingsHubView(
    bot: BotRecord,
    store: BotModeStore,
    nav: BotNavigator,
    host: BotsHost?,
    openPage: BotSettingsPage? = null,
    onPageClosed: (() -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    var page by remember(bot.id, openPage) { mutableStateOf(openPage) }
    val closePage: () -> Unit = { if (onPageClosed != null) onPageClosed() else { page = null } }
    var abilities by remember(bot.id) { mutableStateOf<BotLoad<BotAbilities>>(BotLoad.Loading) }
    var triggers by remember(bot.id) { mutableStateOf<BotLoad<List<BotTrigger>>>(BotLoad.Loading) }
    var abilitiesTick by remember { mutableIntStateOf(0) }
    var publishOpen by remember { mutableStateOf(false) }
    val signedIn = host?.signedIn != false
    LaunchedEffect(bot.id, abilitiesTick, signedIn) { abilities = if (signedIn) BotSettingsApi.abilities(bot.id) else BotLoad.SignedOut }
    LaunchedEffect(bot.id, page == null, signedIn) { if (page == null) triggers = if (signedIn) BotSettingsApi.triggers(bot.id) else BotLoad.SignedOut }

    val current = page
    if (current != null) {
        BackHandler(onBack = closePage)
        Column(Modifier.fillMaxSize().testTag("botSettingsPage_${current.tag}")) {
            Row(
                Modifier.padding(horizontal = 8.dp).heightIn(min = 44.dp).clip(CircleShape).clickable(role = Role.Button, onClick = closePage).padding(horizontal = 8.dp).testTag("botSettingsBack"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                com.allternit.core.design.BotNameText(bot.displayName, color = c.textSecondary, fontSize = 15.sp)
            }
            Text(current.title, color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when (current) {
                    BotSettingsPage.Memory -> BotMemoryView(
                        bot, nav, host?.backend, signedIn = signedIn,
                        onOpenBehavior = { page = BotSettingsPage.Behavior }, onOpenFiles = { page = BotSettingsPage.Knowledge },
                        onOpenDrive = { host?.openSettingsPage("memory-drive") },
                        onAddComputer = host?.openComputers,
                    )
                    else -> Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 32.dp)) {
                        when (current) {
                            BotSettingsPage.Behavior -> BehaviorPage(bot, store, signedIn)
                            BotSettingsPage.Abilities -> AbilitiesPage(bot, store, host, abilities, onChange = { abilities = it }, reload = { abilitiesTick++ })
                            BotSettingsPage.CanUse -> CanUsePage(bot, host, signedIn)
                            BotSettingsPage.Triggers -> TriggersPage(bot, nav, signedIn, host?.openConnections)
                            BotSettingsPage.Knowledge -> KnowledgePage(bot, nav)
                            BotSettingsPage.Limits -> LimitsPage(bot, abilities, signedIn, onSaved = { abilities = it }, onOpenQuietHours = host?.let { h -> { h.openSettingsPage("notifications") } })
                            BotSettingsPage.RunsOn -> RunsOnPage(bot, store, nav, host)
                            BotSettingsPage.Look -> LookPage(bot, store, host)
                            BotSettingsPage.Memory -> Unit
                        }
                    }
                }
            }
        }
        return
    }

    Column(Modifier.fillMaxSize().verticalScroll(com.allternit.core.design.rememberDockSourceScrollState()).padding(vertical = 8.dp).testTag("agentDetail")) {
        Row(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BotAvatar(bot, 52.dp)
            Column(Modifier.weight(1f)) {
                com.allternit.core.design.BotNameText(bot.displayName, color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                Text(bot.tagline, color = c.textSecondary, fontSize = 13.sp, maxLines = 2)
            }
        }
        val a = (abilities as? BotLoad.Ready)?.data
        val t = (triggers as? BotLoad.Ready)?.data
        fun valueOf(p: BotSettingsPage): String? = when (p) {
            BotSettingsPage.Abilities -> a?.let { if (it.addedCount == 0) "No limits" else "${it.addedCount} added" }
            BotSettingsPage.Triggers -> t?.let { list -> "${list.count { it.status == "active" }} on" }
            BotSettingsPage.Limits -> a?.permissionLevel?.label
            BotSettingsPage.RunsOn -> bot.model.takeIf { it.isNotEmpty() } ?: "Default brain"
            else -> null
        }
        RowGroup(Modifier.padding(top = 8.dp).testTag("botSettingsHub")) {
            BotSettingsPage.entries.forEachIndexed { i, p ->
                NavRow(p.title, p.icon, valueOf(p), "botSettingsRow_${p.tag}", last = i == BotSettingsPage.entries.lastIndex) { page = p }
            }
        }
        SectionHeader("Marketplace")
        RowGroup { NavRow("Publish to Marketplace", DesignR.drawable.ph_upload_simple, null, "agentPublish") { publishOpen = true } }
        Text("Shares a snapshot of this agent so others can install their own copy.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    }
    if (publishOpen) PublishAgentSheet(bot, onDismiss = { publishOpen = false })
}

/** Loading / signed out / older runtime / failed, in the web's words (parts.tsx LoadState). True when it drew. */
@Composable
private fun <T> LoadStateBlock(state: BotLoad<T>, what: String, art: EmptyArtKind, onRetry: (() -> Unit)?): Boolean {
    val c = AllternitTheme.colors
    @Composable fun block(title: String, body: String, action: (() -> Unit)? = null) =
        Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            com.allternit.core.design.EmptyArt(art, size = 72.dp)
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text(body, color = c.textSecondary, fontSize = 13.5.sp)
            if (action != null) Pill("Try again", "botSettingsRetry", onClick = action)
        }
    when (state) {
        BotLoad.Loading -> Box(Modifier.fillMaxWidth().padding(vertical = 40.dp), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(Modifier.size(24.dp).semantics { contentDescription = "Loading" }, strokeWidth = 2.dp, color = c.textSecondary)
        }
        BotLoad.SignedOut -> block("Sign in to see this", "Sign in to your Allternit account to see and change $what.")
        BotLoad.Unavailable -> block("Not on this computer yet", "The computer this bot runs on has an older Allternit runtime without $what. Update it, then come back.")
        is BotLoad.Failed -> block("Couldn't load $what", state.message, onRetry)
        is BotLoad.Ready -> return false
    }
    return true
}

@Composable
private fun SubRow(title: String, sub: String?, icon: Int?, value: String? = null, testTag: String? = null, iconTint: androidx.compose.ui.graphics.Color? = null, subLines: Int = 2, trailing: (@Composable () -> Unit)? = null, onClick: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().then(if (testTag != null) Modifier.testTag(testTag) else Modifier)
            .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .heightIn(min = 52.dp).padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) Icon(painterResource(icon), null, tint = iconTint ?: c.textSecondary, modifier = Modifier.size(18.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (!sub.isNullOrEmpty()) Text(sub, color = c.textSecondary, fontSize = 12.5.sp, maxLines = subLines, overflow = TextOverflow.Ellipsis)
        }
        if (value != null) Text(value, color = c.textSecondary, fontSize = 13.5.sp, maxLines = 1)
        trailing?.invoke()
    }
}

// MARK: - Behavior

@Composable
private fun BehaviorPage(bot: BotRecord, store: BotModeStore, signedIn: Boolean) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var tick by remember { mutableIntStateOf(0) }
    var state by remember(bot.id) { mutableStateOf<BotLoad<BotBehavior>>(BotLoad.Loading) }
    var draft by remember(bot.id) { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var saved by remember { mutableStateOf(false) }
    var promptOpen by remember { mutableStateOf(false) }
    var greetingOpen by remember { mutableStateOf(false) }
    LaunchedEffect(bot.id, tick, signedIn) { state = if (signedIn) BotSettingsApi.behavior(bot.id) else BotLoad.SignedOut }

    fun save(style: JsonObject, optimistic: BotBehavior) {
        val before = (state as? BotLoad.Ready)?.data ?: return
        error = null; saved = false
        state = BotLoad.Ready(optimistic)
        scope.launch {
            when (val r = BotSettingsApi.saveBehavior(bot.id, style)) {
                is BotLoad.Ready -> { state = r; saved = true }
                else -> { state = BotLoad.Ready(before); error = BotSettingsApi.saveError(r, "Behavior") }
            }
        }
    }

    if (!LoadStateBlock(state, "${bot.displayName}'s Behavior", EmptyArtKind.Model) { tick++ }) {
        val b = (state as BotLoad.Ready).data
        BehaviorControls(b, "botBehavior", Modifier.padding(top = 8.dp).testTag("botSettingsBehavior")) { f, stop ->
            save(buildJsonObject { put(f.wire, stop) }, b.copy(stops = b.stops + (f to stop)))
        }
        SectionHeader("Instructions")
        Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            val text = draft ?: b.instructions
            LibraryField("", text, "Anything ${bot.displayName} should always do or avoid when it answers", "botBehaviorInstructions", singleLine = false, minHeight = 110) { draft = it.take(4000) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Saved in ${bot.displayName}'s SOUL.md. Anything left at Default follows your own Behavior.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.weight(1f))
                if (draft != null && draft != b.instructions) {
                    Spacer(Modifier.width(8.dp))
                    Pill("Save", "botBehaviorInstructionsSave", primary = true) {
                        val d = draft.orEmpty()
                        draft = null
                        save(buildJsonObject { put("instructions", d) }, b.copy(instructions = d))
                    }
                }
            }
        }
        val err = error
        if (err != null) ErrorLine(err)
        else if (saved) Text("Saved", color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    }
    // The bot's prompts (moved from the old settings list's Identity group).
    SectionHeader("Identity")
    RowGroup {
        NavRow("System prompt", DesignR.drawable.ph_file_text, if (bot.systemPrompt.isNullOrEmpty()) "Add" else "Edit", "agentSystemPrompt", last = false) { promptOpen = true }
        NavRow("Greeting", DesignR.drawable.ph_hand, if (bot.greeting.isNullOrEmpty()) "Add" else "Edit", "agentGreeting") { greetingOpen = true }
    }
    Text("Both prompt sources are active: the platform layers the persona and instruction files with the system prompt — neither overrides the other.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    if (promptOpen) TextEditSheet("System Prompt", bot.systemPrompt.orEmpty(), "agentPromptSheet", onDismiss = { promptOpen = false }) { text ->
        val r = BotsApi.updateAgent(bot.id, buildJsonObject { put("system_prompt", text) })
        if (r is BotsResult.Ok) { promptOpen = false; store.refreshAgents() }
        (r as? BotsResult.Failed)?.message
    }
    if (greetingOpen) GreetingEditorSheet(bot, onDismiss = { greetingOpen = false }) { greetingOpen = false; scope.launch { store.refreshAgents() } }
}

/** The four three-stop sliders (Less / Default / More), shared by a bot's Behavior page and Settings › Memory › Behavior. */
@Composable
internal fun BehaviorControls(b: BotBehavior, tagPrefix: String, modifier: Modifier = Modifier, onPick: (BehaviorField, String) -> Unit) {
    val c = AllternitTheme.colors
    RowGroup(modifier) {
        BehaviorField.entries.forEachIndexed { i, f ->
            val v = b.stops[f] ?: "default"
            val word = when (v) { "less" -> f.less; "more" -> f.more; else -> "Default" }
            Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(f.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                    Text(word, color = c.textSecondary, fontSize = 13.sp)
                }
                Slider(
                    value = STOPS.indexOf(v).coerceAtLeast(0).toFloat(), valueRange = 0f..2f, steps = 1,
                    onValueChange = { x ->
                        val stop = STOPS[x.toInt().coerceIn(0, 2)]
                        if (stop != v) onPick(f, stop)
                    },
                    colors = SliderDefaults.colors(thumbColor = c.textPrimary, activeTrackColor = c.textPrimary, inactiveTrackColor = c.borderStrong, activeTickColor = c.bgPrimary, inactiveTickColor = c.textTertiary),
                    modifier = Modifier.testTag("${tagPrefix}_${f.wire}").semantics { contentDescription = f.label; stateDescription = word },
                )
                Row {
                    Text(f.less, color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.weight(1f))
                    Text("Default", color = c.textTertiary, fontSize = 11.5.sp)
                    Spacer(Modifier.weight(1f))
                    Text(f.more, color = c.textTertiary, fontSize = 11.5.sp)
                }
            }
            if (i < BehaviorField.entries.lastIndex) Hairline()
        }
    }
}

// MARK: - Abilities

private enum class AbilityKind(val label: String, val one: String, val allOnWhenEmpty: Boolean) {
    Connectors("Connectors", "connector", true), Mcp("MCP servers", "MCP server", true), Skills("Skills", "skill", true),
    Plugins("Plugins", "plugin", false), Tools("Tools", "tool", true),
}

/** The connectors bound on the agent (`connector_bindings`), by provider id, as the web Capabilities page reads them. */
private fun bindingsOf(bot: BotRecord): List<JsonObject> =
    ((bot.raw["connector_bindings"] as? JsonArray) ?: (bot.config["connectorBindings"] as? JsonArray))?.mapNotNull { it as? JsonObject } ?: emptyList()

private fun providerOf(b: JsonObject): String = (b.str("provider") ?: b.str("connector_id") ?: b.str("connectorId")).orEmpty().lowercase()

@Composable
private fun AbilitiesPage(bot: BotRecord, store: BotModeStore, host: BotsHost?, state: BotLoad<BotAbilities>, onChange: (BotLoad<BotAbilities>) -> Unit, reload: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var sheet by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    if (LoadStateBlock(state, "${bot.displayName}'s abilities", EmptyArtKind.Apps, reload)) return
    val a = (state as BotLoad.Ready).data
    val bindings = bindingsOf(bot)
    val current: Map<AbilityKind, List<String>> = mapOf(
        AbilityKind.Connectors to bindings.map(::providerOf).filter { it.isNotEmpty() },
        AbilityKind.Mcp to a.connectors.map { it.id },
        AbilityKind.Skills to a.skills, AbilityKind.Plugins to a.plugins, AbilityKind.Tools to a.toolsAllowed,
    )
    val toolUniverse = (BotFormData.tools.map { NamedId(it.first, it.second) } + (a.toolPermissions + a.toolsAllowed).map { NamedId(it, it) }).distinctBy { it.id }

    fun set(k: AbilityKind, id: String, on: Boolean, name: String, all: List<String>) {
        error = null
        scope.launch {
            val cur = current[k].orEmpty()
            if (k == AbilityKind.Connectors) {
                val next = nextAllowList(all, cur, id.lowercase(), on)
                val byProvider = bindings.associateBy(::providerOf)
                val body = buildJsonObject {
                    put("connector_bindings", JsonArray(next.map { p ->
                        byProvider[p] ?: buildJsonObject { put("connector_id", p); put("provider", p); put("capabilities", JsonArray(emptyList())); put("autonomous", false) }
                    }))
                }
                when (val r = BotsApi.updateAgent(bot.id, body)) {
                    is BotsResult.Ok -> store.refreshAgents()
                    is BotsResult.Failed -> error = if (r.status == 401) "Sign in to change abilities." else "Couldn't ${if (on) "add" else "remove"} $name."
                }
                return@launch
            }
            val next = if (k == AbilityKind.Plugins) (if (on) (cur + id).distinct() else cur - id) else nextAllowList(all, cur, id, on)
            val patch = buildJsonObject {
                val arr = JsonArray(next.map { JsonPrimitive(it) })
                when (k) {
                    AbilityKind.Mcp -> put("connectors", arr)
                    AbilityKind.Skills -> put("skills", arr)
                    AbilityKind.Plugins -> put("plugins", arr)
                    else -> put("tools", buildJsonObject { put("allowed", arr) })
                }
            }
            when (val r = BotSettingsApi.saveAbilities(bot.id, patch)) {
                is BotLoad.Ready -> onChange(r)
                else -> error = BotSettingsApi.saveError(r, "abilities")?.takeIf { r !is BotLoad.Failed } ?: "Couldn't ${if (on) "add" else "remove"} $name."
            }
        }
    }

    fun nameOf(k: AbilityKind, id: String): NamedId = when (k) {
        AbilityKind.Mcp -> a.connectors.firstOrNull { it.id == id }?.let { NamedId(id, it.name, if (it.detail == "missing") "Deleted" else null) } ?: NamedId(id, id)
        AbilityKind.Connectors -> NamedId(id, bindings.firstOrNull { providerOf(it) == id }?.str("label") ?: id)
        AbilityKind.Tools -> toolUniverse.firstOrNull { it.id == id } ?: NamedId(id, id)
        else -> NamedId(id, id)
    }

    Column(Modifier.testTag("botSettingsAbilities")) {
        AbilityKind.entries.forEach { k ->
            SectionHeader(k.label)
            RowGroup {
                val list = current[k].orEmpty()
                if (list.isEmpty()) {
                    InlineEmpty(
                        if (k.allOnWhenEmpty) "No limit set: ${bot.displayName} may use every ${k.one} you have." else "No ${k.label.lowercase()} added yet.",
                        Modifier.padding(horizontal = 16.dp), art = EmptyArtKind.Apps,
                    )
                } else list.forEachIndexed { i, id ->
                    val item = nameOf(k, id)
                    SubRow(item.name, item.detail, null, testTag = "botAbility_${k.name}_$id", trailing = {
                        Text("Remove", color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(c.fillNeutral)
                            .clickable(role = Role.Button) { set(k, id, false, item.name, emptyList()) }.padding(horizontal = 10.dp, vertical = 6.dp)
                            .semantics { contentDescription = "Remove ${item.name}" })
                    })
                    if (i < list.lastIndex) Hairline()
                }
            }
        }
        Spacer(Modifier.size(16.dp))
        RowGroup { SubRow("Add from Catalog", null, DesignR.drawable.ph_plus, testTag = "botAbilitiesAdd") { sheet = true } }
        error?.let { ErrorLine(it) }
    }
    if (sheet) AddFromCatalogSheet(
        bot, a, current, toolUniverse, onOpenCatalog = host?.openConnections,
        onSet = { k, id, on, name, all -> set(k, id, on, name, all) },
        onDismiss = { sheet = false; reload() },
    )
}

/**
 * "Add from Catalog" (web AddFromCatalogSheet): search, one chip per kind, and every item with an add/check
 * button. Connectors, Skills and Plugins come from the Catalog list; MCP servers are the user's servers and Tools
 * the bot's tools. An app that is not connected yet is connected in the Catalog first ([onOpenCatalog]).
 */
@Composable
private fun AddFromCatalogSheet(
    bot: BotRecord, a: BotAbilities, current: Map<AbilityKind, List<String>>, tools: List<NamedId>, onOpenCatalog: (() -> Unit)?,
    onSet: (AbilityKind, String, Boolean, String, List<String>) -> Unit, onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    var kind by remember { mutableStateOf(AbilityKind.Connectors) }
    var q by remember { mutableStateOf("") }
    var catalog by remember { mutableStateOf<BotLoad<List<Pair<String?, NamedId>>>>(BotLoad.Loading) }
    var tick by remember { mutableIntStateOf(0) }
    val fromCatalog = kind == AbilityKind.Connectors || kind == AbilityKind.Skills || kind == AbilityKind.Plugins
    LaunchedEffect(q, tick, fromCatalog) { if (fromCatalog) catalog = BotSettingsApi.catalog(q) }
    val needle = q.trim().lowercase()
    fun match(i: NamedId) = needle.isEmpty() || "${i.name} ${i.detail.orEmpty()}".lowercase().contains(needle)

    LibrarySheet(title = "Add from Catalog", testTag = "botAddFromCatalog", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            LibrarySearchField(q, "Search the Catalog", "botAddFromCatalogSearch", Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) { q = it }
            PillRow(AbilityKind.entries, kind, { it.label }, { "botAddKind${it.name}" }, Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) { kind = it }
            val items: List<NamedId>? = when (kind) {
                AbilityKind.Mcp -> a.mcpServers
                AbilityKind.Tools -> tools
                else -> (catalog as? BotLoad.Ready)?.data?.filter { (group, _) ->
                    when (kind) { AbilityKind.Skills -> group == "skills"; AbilityKind.Plugins -> group == "plugins"; else -> group != "skills" && group != "plugins" }
                }?.map { (_, e) -> if (kind == AbilityKind.Connectors) e else e.copy(id = e.name) }
            }
            if (items == null) {
                LoadStateBlock(catalog, "the Catalog", EmptyArtKind.Search) { tick++ }
            } else {
                val all = items.map { it.id }
                val shown = items.filter(::match)
                RowGroup(Modifier.padding(top = 6.dp)) {
                    if (shown.isEmpty()) InlineEmpty(if (needle.isNotEmpty()) "Nothing matches. Clear the search." else "No ${kind.label.lowercase()} to add yet.", Modifier.padding(horizontal = 16.dp), art = EmptyArtKind.Search)
                    shown.forEachIndexed { i, item ->
                        val cur = current[kind].orEmpty()
                        val on = cur.contains(item.id) || (kind.allOnWhenEmpty && cur.isEmpty())
                        SubRow(item.name, item.detail, null, testTag = "botAddItem_${kind.name}_${item.id}", trailing = {
                            Box(
                                Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral)
                                    .clickable(role = Role.Checkbox) { onSet(kind, item.id, !on, item.name, all) }
                                    .semantics { contentDescription = (if (on) "Remove " else "Add ") + item.name + " " + (if (on) "from" else "to") + " ${bot.displayName}" },
                                contentAlignment = Alignment.Center,
                            ) { Icon(painterResource(if (on) DesignR.drawable.ph_check else DesignR.drawable.ph_plus), null, tint = c.textPrimary, modifier = Modifier.size(15.dp)) }
                        })
                        if (i < shown.lastIndex) Hairline()
                    }
                }
            }
            if (kind == AbilityKind.Connectors) {
                Text("An app you haven't connected yet needs connecting in the Catalog first.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
                if (onOpenCatalog != null) Box(Modifier.padding(horizontal = 16.dp)) { Pill("Open the Catalog", "botAddOpenCatalog", icon = DesignR.drawable.ph_plugs_connected) { onDismiss(); onOpenCatalog() } }
            }
        }
    }
}

// MARK: - Triggers

private fun triggerLine(t: BotTrigger): String {
    val parts = mutableListOf<String>()
    when (t.kind) {
        TriggerKind.Schedule -> parts += t.nextRunAt?.let { "Next ${botTimeRelative(it)}" } ?: t.cron ?: "Schedule"
        TriggerKind.Webhook -> parts += listOfNotNull(t.source, t.event).joinToString(" · ").ifEmpty { "Webhook" }
        TriggerKind.ConnectorEvent -> parts += t.event ?: "Event"
    }
    if (t.status == "error" && !t.errorReason.isNullOrEmpty()) parts += t.errorReason
    else if (t.lastFiredAt != null) parts += "fired ${botTimeRelative(t.lastFiredAt)}"
    return parts.joinToString(" · ")
}

@Composable
private fun TriggersPage(bot: BotRecord, nav: BotNavigator, signedIn: Boolean, onOpenCatalog: (() -> Unit)?) {
    var tick by remember { mutableIntStateOf(0) }
    var state by remember(bot.id) { mutableStateOf<BotLoad<List<BotTrigger>>>(BotLoad.Loading) }
    var webhooksOpen by remember { mutableStateOf(false) }
    LaunchedEffect(bot.id, tick, signedIn) { state = if (signedIn) BotSettingsApi.triggers(bot.id) else BotLoad.SignedOut }
    Column(Modifier.testTag("botSettingsTriggers")) {
        if (!LoadStateBlock(state, "this bot's triggers", EmptyArtKind.Flow) { tick++ }) {
            val all = (state as BotLoad.Ready).data
            TriggerKind.entries.forEach { kind ->
                SectionHeader(kind.label)
                RowGroup {
                    val list = all.filter { it.kind == kind }
                    if (list.isEmpty()) InlineEmpty(kind.empty, Modifier.padding(horizontal = 16.dp), art = kind.art)
                    list.forEach { t ->
                        val err = t.status == "error"
                        SubRow(
                            t.name.ifEmpty { kind.label }, triggerLine(t), if (err) DesignR.drawable.ph_warning else kind.icon,
                            value = when (t.status) { "active" -> "On"; "paused" -> "Paused"; "error" -> "Needs a look"; else -> t.status },
                            iconTint = if (err) AllternitStatic.StatusError else null, testTag = "botTrigger_${t.id}",
                        )
                        Hairline()
                    }
                    // Where each kind is made: routines, webhooks, and the Catalog (a connected app that offers events).
                    if (kind != TriggerKind.ConnectorEvent || onOpenCatalog != null) SubRow(kind.add, null, DesignR.drawable.ph_plus, testTag = "botTriggerAdd_${kind.wire}") {
                        when (kind) {
                            TriggerKind.Schedule -> nav.open(BotRoute.BotHome(bot.id, BotHomeTab.Routines))
                            TriggerKind.Webhook -> webhooksOpen = true
                            TriggerKind.ConnectorEvent -> onOpenCatalog?.invoke()
                        }
                    }
                }
            }
        }
        // The existing webhook and channel controls, under the list (moved from the old settings list).
        SectionHeader("Webhooks and channels")
        RowGroup {
            NavRow("Webhook triggers", DesignR.drawable.ph_webhooks_logo, null, "agentWebhooks", last = false) { webhooksOpen = true }
            NavRow("Channels", DesignR.drawable.ph_chat_circle, null, "botSettingsChannels") { nav.open(BotRoute.Channels(bot.id)) }
        }
    }
    if (webhooksOpen) BotWebhooksSheet(onDismiss = { webhooksOpen = false; tick++ })
}

// MARK: - Can use (Vault)

/** The logins, keys and apps this bot can use, with its own rule for each. Adding and replacing happens in Settings › Vault. */
@Composable
private fun CanUsePage(bot: BotRecord, host: BotsHost?, signedIn: Boolean) {
    val c = AllternitTheme.colors
    val context = androidx.compose.ui.platform.LocalContext.current
    var load by remember(bot.id) { mutableStateOf<VaultLoad<List<VaultItem>>>(VaultLoad.Loading) }
    var tick by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }
    // The item whose rule was just sent; read back on the next load.
    var sentRule by remember(bot.id) { mutableStateOf<String?>(null) }
    LaunchedEffect(bot.id, tick, signedIn) {
        val next = if (!signedIn || host == null) VaultLoad.SignedOut else VaultApi.items(host.backend)
        val shown = load
        if (shown is VaultLoad.Ready && next is VaultLoad.Failed) {
            error = error ?: next.message
            sentRule?.let { load = VaultLoad.Ready(shown.value.withUnknownRule(it, bot.id)) }
        } else load = next
        sentRule = null
    }
    val state: BotLoad<List<VaultItem>> = when (val l = load) {
        VaultLoad.Loading -> BotLoad.Loading
        VaultLoad.SignedOut -> BotLoad.SignedOut
        VaultLoad.OldComputer -> BotLoad.Unavailable
        VaultLoad.NoComputer -> BotLoad.Failed("Connect a computer first. Logins and keys are saved on it.")
        is VaultLoad.Failed -> BotLoad.Failed(l.message)
        is VaultLoad.Ready -> BotLoad.Ready(l.value.filter { i -> i.bots.any { it.id == bot.id } })
    }
    if (LoadStateBlock(state, "what this bot can use", EmptyArtKind.Key) { load = VaultLoad.Loading; tick++ }) return
    val items = (state as BotLoad.Ready).data
    error?.let { ErrorLine(it) }
    if (items.isEmpty()) Text("${bot.displayName} has no logins, keys or apps yet.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
    listOf("login" to "Logins", "key" to "Keys", "app" to "App access").forEach { (kind, title) ->
        val rows = items.filter { it.kind == kind }
        if (rows.isEmpty()) return@forEach
        SectionHeader(title)
        RowGroup {
            rows.forEach { item ->
                val mine = item.bots.first { it.id == bot.id }
                if (item.isApp) SubRow(item.title, "Set in Connections", DesignR.drawable.ph_plug, testTag = "botCanUse_${item.id}") { host?.openConnections?.invoke() }
                else SubRow(item.title, mine.note(context) ?: item.username ?: item.hint, if (item.isKey) DesignR.drawable.ph_key else DesignR.drawable.ph_globe, testTag = "botCanUse_${item.id}", subLines = 3, trailing = {
                    if (host != null) VaultRuleControl(item, mine, host.backend, onError = { error = it }, onSaved = { sentRule = item.id; tick++ })
                })
            }
        }
    }
    Text(VAULT_RULE_SCOPE, color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    if (items.any { it.isKey }) Text("Once a bot has been given a key, it can't be taken back until that session ends.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    if (host != null) RowGroup(Modifier.padding(top = 8.dp)) { NavRow("Open Vault", DesignR.drawable.ph_key, null, "botOpenVault") { host.openSettingsPage("vault") } }
}

// MARK: - Limits

@Composable
private fun LimitsPage(bot: BotRecord, state: BotLoad<BotAbilities>, signedIn: Boolean, onSaved: (BotLoad<BotAbilities>) -> Unit, onOpenQuietHours: (() -> Unit)?) {
    val c = AllternitTheme.colors
    var behaviorOpen by remember { mutableStateOf(false) }
    // Quiet hours are one account-wide setting (Eoj 12-06: no per-bot quiet hours); the row shows it and opens it.
    var quiet by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(signedIn) {
        quiet = if (!signedIn) "Sign in" else when (val r = MemoryApi.quietHours()) {
            is ApiResult.Ok -> quietHoursLine(r.value.obj) ?: "Off"
            else -> null
        }
    }
    RowGroup(Modifier.padding(top = 8.dp)) { PermissionLevelRow(bot, state, onSaved) }
    SectionHeader("Quiet hours")
    RowGroup { NavRow("Quiet hours", DesignR.drawable.ph_bell_slash, quiet, "botQuietHours") { onOpenQuietHours?.invoke() } }
    Text("For your whole account: notifications from every bot wait until quiet hours end. Change them in Settings › Notifications.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    // The bot's run limits (moved from the old read-only Behavior sheet).
    SectionHeader("Run limits")
    RowGroup { NavRow("Type, trust tier and iterations", DesignR.drawable.ph_sliders_horizontal, "View", "agentBehavior") { behaviorOpen = true } }
    if (behaviorOpen) LibrarySheet(title = "Run limits", testTag = "agentBehaviorSheet", onDismiss = { behaviorOpen = false }, trailing = LibrarySheetAction("Done", bold = true) { behaviorOpen = false }) {
        RowGroup(Modifier.padding(vertical = 8.dp)) {
            NavRow("Type", null, bot.type, "behaviorType", last = false) {}
            NavRow("Trust tier", null, bot.trustTier, "behaviorTrust", last = false) {}
            NavRow("Max iterations", null, bot.raw["max_iterations"]?.let { (it as? JsonPrimitive)?.content } ?: "—", "behaviorIterations", last = false) {}
            NavRow("Temperature", null, bot.raw["temperature"]?.let { (it as? JsonPrimitive)?.content } ?: "—", "behaviorTemperature") {}
        }
        Text("These values are set when the agent is created. Edit them from the agent registry on the web.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(20.dp))
    }
}

/** Permission level row + picker sheet (Shell IA M2): Ask every time / Allow low-risk / Allow all; Allow all confirms. */
@Composable
private fun PermissionLevelRow(bot: BotRecord, state: BotLoad<BotAbilities>, onSaved: (BotLoad<BotAbilities>) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    var confirmAll by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf<PermissionLevel?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val a = (state as? BotLoad.Ready)?.data
    if (a == null) {
        SubRow("Permission level", when (state) {
            BotLoad.Loading -> "Loading…"
            BotLoad.SignedOut -> "Sign in to change it"
            BotLoad.Unavailable -> "Not on this computer's runtime yet"
            else -> "Couldn't load it"
        }, DesignR.drawable.ph_shield_check)
        return
    }
    val cur = a.permissionLevel
    fun save(level: PermissionLevel) {
        busy = level; error = null
        scope.launch {
            when (val r = BotSettingsApi.saveAbilities(bot.id, buildJsonObject { put("permission_level", level.wire) })) {
                is BotLoad.Ready -> { onSaved(r); open = false; confirmAll = false }
                else -> { error = BotSettingsApi.saveError(r, "a permission level"); open = true }
            }
            busy = null
        }
    }
    SubRow("Permission level", "When ${bot.displayName} asks before acting", DesignR.drawable.ph_shield_check, value = cur.label, testTag = "botPermissionLevelRow") { open = true }
    if (open) LibrarySheet(title = "Permission level", testTag = "botPermissionLevelSheet", onDismiss = { open = false; error = null }, trailing = LibrarySheetAction("Done", bold = true) { open = false; error = null }) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            PermissionLevel.entries.forEach { x ->
                val on = cur == x
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPanel)
                        .border(BorderStroke(1.dp, if (on) c.textPrimary else c.borderSubtle), RoundedCornerShape(12.dp))
                        .clickable(enabled = busy == null, role = Role.RadioButton) {
                            when {
                                x == cur -> open = false
                                x == PermissionLevel.All -> { open = false; confirmAll = true }
                                else -> save(x)
                            }
                        }
                        .semantics { stateDescription = if (on) "Selected" else "Not selected" }
                        .padding(12.dp).testTag("botPermission_${x.wire}"),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(Modifier.padding(top = 2.dp).size(16.dp).clip(CircleShape).background(if (on) c.textPrimary else c.bgPanel).border(1.dp, if (on) c.textPrimary else c.textTertiary, CircleShape), contentAlignment = Alignment.Center) {
                        if (on) Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.bgPrimary, modifier = Modifier.size(10.dp))
                    }
                    Column(Modifier.weight(1f)) {
                        Text(x.label + if (busy == x) "  Saving…" else "", color = c.textPrimary, fontSize = 14.5.sp, fontWeight = FontWeight.Medium)
                        Text(x.line, color = c.textSecondary, fontSize = 12.5.sp)
                    }
                }
            }
            error?.let { ErrorLine(it, Modifier.padding(0.dp)) }
        }
    }
    if (confirmAll) ConfirmSheet(
        title = "Allow all for ${bot.displayName}?",
        message = "Allow all runs sends, payments and deletes without asking. You can change it any time.",
        action = "Allow all", testTag = "botPermissionAllConfirm",
        onDismiss = { confirmAll = false },
    ) { confirmAll = false; save(PermissionLevel.All) }
}

// MARK: - Knowledge, Runs on, Look

@Composable
private fun KnowledgePage(bot: BotRecord, nav: BotNavigator) {
    var filesOpen by remember { mutableStateOf(false) }
    RowGroup(Modifier.padding(top = 8.dp)) { NavRow("Workspace files", DesignR.drawable.ph_folder, null, "agentWorkspaceFiles") { filesOpen = true } }
    if (filesOpen) BotWorkspaceFilesSheet(bot, nav, onDismiss = { filesOpen = false })
}

@Composable
private fun RunsOnPage(bot: BotRecord, store: BotModeStore, nav: BotNavigator, host: BotsHost?) {
    val scope = rememberCoroutineScope()
    SectionHeader("Model")
    RowGroup { BotModelRow(bot, host?.backend, nav, onChanged = { scope.launch { store.refreshAgents() } }, testTag = "agentModel", onOpenConnections = host?.openConnections) }
    SectionHeader("Sandbox")
    RowGroup { NavRow("The bot's own computer", DesignR.drawable.ph_desktop, null, "botSettingsComputer") { nav.open(BotRoute.Computer(bot.id)) } }
}

@Composable
private fun LookPage(bot: BotRecord, store: BotModeStore, host: BotsHost?) {
    val scope = rememberCoroutineScope()
    var lookOpen by remember { mutableStateOf(false) }
    var editOpen by remember { mutableStateOf(false) }
    RowGroup(Modifier.padding(top = 8.dp)) {
        if (host != null) NavRow("Background and look", DesignR.drawable.ph_paint_brush, bot.stageVariant, "botSettingsLook", last = !bot.isBot) { lookOpen = true }
        if (bot.isBot) NavRow("Edit name, colour and job", DesignR.drawable.ph_pencil_simple, null, "agentEditLook") { editOpen = true }
    }
    if (lookOpen && host != null) host.lookSheet(bot, { scope.launch { store.refreshAgents() } }, { lookOpen = false })
    if (editOpen) EditBotSheet(bot.id, onDismiss = { editOpen = false }, backend = host?.backend) { editOpen = false; scope.launch { store.refreshAgents() } }
}
