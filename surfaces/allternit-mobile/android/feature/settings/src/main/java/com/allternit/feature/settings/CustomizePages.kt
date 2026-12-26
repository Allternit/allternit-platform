package com.allternit.feature.settings

import com.allternit.core.design.ConnectionHardware
import com.allternit.core.design.ConnectionHardwareState

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.DockSpec
import com.allternit.core.design.DockingBlockTitle
import com.allternit.core.design.GlassCircleButton
import com.allternit.core.design.PolishGlass
import com.allternit.core.design.PolishHaptic
import com.allternit.core.design.SlidingSegmented
import com.allternit.core.design.TabPage
import com.allternit.core.design.dockDescription
import com.allternit.core.design.rememberDockOffset
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.RuntimeCall
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import androidx.compose.runtime.CompositionLocalProvider
import com.allternit.core.design.DockLeadState
import com.allternit.core.design.LocalDockLeadState
import com.allternit.core.design.dockLeadAnchor

/*
 * The Catalog (iOS twin), Skills and Plugins (CapabilitiesSettingsView) and Connectors (ConnectorsListView).
 * Skills and plugins are folders on the person's computer, read and written through the runtime's file routes the
 * way iOS does, so they need a computer. Connectors are an account list.
 */

private val SKILL_ROOTS = listOf("~/.allternit/skills", "~/.agents/skills", "~/.codex/skills")
private val PLUGIN_ROOTS = listOf("~/.allternit/plugins", "~/.agents/plugins", "~/.codex/plugins")

/** One installed skill or plugin: a folder with a SKILL.md (skill) and an optional config.json holding `enabled`. */
internal data class Cap(val name: String, val dir: String, val enabled: Boolean, val hasConfig: Boolean)

internal suspend fun runtimeLoad(host: SettingsHost, method: String, path: String, body: String? = null): Load<JsonElement> =
    when (val r = host.backend.runtimeJson(method, path, body)) {
        is RuntimeCall.Ok -> Load.Ready(r.body)
        RuntimeCall.NoComputer -> Load.NoComputer
        is RuntimeCall.Http -> Load.Failed(r.message ?: "Your computer answered ${r.status}.")
        is RuntimeCall.Failed -> Load.Failed(r.message)
    }

internal fun JsonObject.isDir(): Boolean =
    bool("isDirectory") ?: bool("is_directory") ?: bool("is_dir") ?: bool("isDir") ?: (str("type") in setOf("directory", "dir", "folder"))

internal fun JsonObject.entryName() = str("name") ?: (str("path") ?: "").substringAfterLast('/')

internal suspend fun listDir(host: SettingsHost, path: String): Load<List<JsonObject>> =
    when (val r = runtimeLoad(host, "GET", "/api/v1/files/list?path=${LibraryNet.escape(path)}&details=true")) {
        is Load.Ready -> Load.Ready(r.value.listUnder("entries", "files", "items"))
        Load.NoComputer -> Load.NoComputer
        is Load.Failed -> Load.Failed(r.message)
        Load.Loading -> Load.Loading
    }

internal suspend fun readEnabled(host: SettingsHost, dir: String): Boolean {
    val r = runtimeLoad(host, "GET", "/api/v1/files/read?path=${LibraryNet.escape("$dir/config.json")}") as? Load.Ready ?: return true
    val text = r.value.obj.str("content") ?: return true
    val config = runCatching { Json.parseToJsonElement(text).obj }.getOrNull()
    return config.bool("enabled") ?: true
}

internal suspend fun writeFile(host: SettingsHost, path: String, content: String): Load<JsonElement> =
    runtimeLoad(host, "POST", "/api/v1/files/write", buildJsonObject { put("path", path); put("content", content) }.toString())

/** Skills: every folder holding a SKILL.md under the skill roots (breadth first, a skill's own subfolders aren't searched). Plugins: each folder under the plugin roots. */
internal suspend fun scanCaps(host: SettingsHost, plugins: Boolean): Load<List<Cap>> {
    val found = LinkedHashMap<String, String>() // folder name -> dir
    var anyOk = false
    var failure: Load<List<Cap>>? = null
    var budget = 80
    for (root in if (plugins) PLUGIN_ROOTS else SKILL_ROOTS) {
        val queue = ArrayDeque<Pair<String, Int>>().apply { add(root to 0) }
        while (queue.isNotEmpty() && budget > 0) {
            val (path, depth) = queue.removeFirst()
            budget -= 1
            val entries = when (val l = listDir(host, path)) {
                is Load.Ready -> { anyOk = true; l.value }
                Load.NoComputer -> return Load.NoComputer
                is Load.Failed -> { if (depth == 0) failure = l; continue }
                Load.Loading -> continue
            }
            if (plugins) {
                if (depth == 0) entries.filter { it.isDir() }.forEach { e -> found.putIfAbsent(e.entryName(), e.str("path") ?: "$path/${e.entryName()}") }
                continue
            }
            if (entries.any { !it.isDir() && it.entryName().equals("SKILL.md", ignoreCase = true) }) {
                found.putIfAbsent(path.substringAfterLast('/'), path)
                continue
            }
            if (depth < 4) entries.filter { it.isDir() && !it.entryName().startsWith(".") && it.entryName() != "node_modules" }.forEach { queue.add((it.str("path") ?: "$path/${it.entryName()}") to depth + 1) }
        }
    }
    if (!anyOk) return failure ?: Load.Failed("Couldn't read your computer's ${if (plugins) "plugins" else "skills"} folder.")
    return Load.Ready(found.entries.take(60).map { (name, dir) -> Cap(name, dir, readEnabled(host, dir), true) }.sortedBy { it.name.lowercase() })
}

private fun slugify(v: String) = v.trim().lowercase().replace(Regex("[^a-z0-9]+"), "-").trim('-')

/** The Yours list of skills or plugins, with a switch per item, a remove, and (skills) a create form. */
@Composable
internal fun CapabilitiesBody(host: SettingsHost, plugins: Boolean, query: String, allowCreate: Boolean) {
    val scope = rememberCoroutineScope()
    val kind = if (plugins) "plugin" else "skill"
    val (load, reload) = rememberLoad("caps_$kind") { scanCaps(host, plugins) }
    var error by remember { mutableStateOf<String?>(null) }
    var removing by remember { mutableStateOf<Cap?>(null) }
    var creating by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var instructions by remember { mutableStateOf("") }
    LoadView(load, reload, "load your ${kind}s") { caps ->
        val shown = caps.filter { query.isBlank() || it.name.contains(query, ignoreCase = true) }
        if (shown.isEmpty()) StateBox(if (query.isBlank()) "No ${kind}s yet" else "No ${kind}s match", if (plugins) "Plugins you install on your computer show up here." else "Add one from Discover, or write your own.", null, null) else CCard {
            shown.forEachIndexed { i, cap ->
                if (i > 0) SDivider()
                SToggleRow(cap.name, "${kind}_${cap.name}", cap.enabled, detail = cap.dir, onChange = { on ->
                    scope.launch {
                        error = null
                        val current = runtimeLoad(host, "GET", "/api/v1/files/read?path=${LibraryNet.escape(cap.dir + "/config.json")}") as? Load.Ready
                        val old = runCatching { Json.parseToJsonElement(current?.value.obj.str("content") ?: "{}").obj }.getOrNull() ?: JsonObject(emptyMap())
                        val merged = JsonObject(old + ("enabled" to JsonPrimitive(on)))
                        val r = writeFile(host, cap.dir + "/config.json", merged.toString())
                        if (r is Load.Ready) reload() else error = "Couldn't turn ${cap.name} ${if (on) "on" else "off"}. ${(r as? Load.Failed)?.message.orEmpty()}"
                    }
                })
            }
        }
        if (shown.isNotEmpty()) CCard(Modifier.padding(top = 12.dp)) {
            shown.forEachIndexed { i, cap ->
                if (i > 0) SDivider()
                SRow("Remove ${cap.name}", "${kind}_remove_${cap.name}", destructive = true, chevron = false, onClick = { removing = cap })
            }
        }
    }
    if (allowCreate) {
        if (creating) {
            SLabel("New skill")
            SField("Name", name, "skill_name", { name = it })
            SField("What it does", description, "skill_description", { description = it })
            SField("Instructions", instructions, "skill_instructions", { instructions = it }, singleLine = false)
            Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                SButton("Create skill", "skill_create", enabled = slugify(name).isNotEmpty() && instructions.isNotBlank()) {
                    scope.launch {
                        error = null
                        val slug = slugify(name)
                        val dir = "${SKILL_ROOTS[0]}/$slug"
                        val exists = runtimeLoad(host, "GET", "/api/v1/files/read?path=${LibraryNet.escape("$dir/SKILL.md")}") is Load.Ready
                        if (exists) { error = "A skill called \"${name.trim()}\" is already on this computer. Pick another name."; return@launch }
                        val md = "---\nname: ${name.trim()}\ndescription: ${description.trim().replace("\n", " ")}\n---\n\n${instructions.trim()}\n"
                        val a = writeFile(host, "$dir/SKILL.md", md)
                        val b = if (a is Load.Ready) writeFile(host, "$dir/config.json", buildJsonObject { put("name", name.trim()); put("description", description.trim()); put("enabled", true) }.toString()) else a
                        if (b is Load.Ready) { creating = false; name = ""; description = ""; instructions = ""; reload() } else error = (b as? Load.Failed)?.message ?: "Connect a computer first."
                    }
                }
                SButton("Cancel", "skill_cancel") { creating = false }
            }
        } else CCard(Modifier.padding(top = 18.dp)) { SRow("Create skill", "skill_new", chevron = false, onClick = { creating = true }) }
    }
    SError(error)
    removing?.let { cap ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { removing = null },
            title = { androidx.compose.material3.Text("Remove ${cap.name}?") },
            text = { androidx.compose.material3.Text("Its folder is deleted from your computer.") },
            confirmButton = {
                com.allternit.core.design.HoldDeleteButton(onClick = {
                    removing = null
                    scope.launch {
                        val r = runtimeLoad(host, "DELETE", "/api/v1/files/delete?path=${LibraryNet.escape(cap.dir)}")
                        if (r is Load.Ready) reload() else error = (r as? Load.Failed)?.message ?: "Connect a computer first."
                    }
                }) { androidx.compose.material3.Text("Remove", color = Danger) }
            },
            dismissButton = { androidx.compose.material3.TextButton(onClick = { removing = null }) { androidx.compose.material3.Text("Cancel") } },
        )
    }
}

/** Settings > Skills and Settings > Plugins. */
@Composable
internal fun CapabilitiesPage(host: SettingsHost, plugins: Boolean, back: () -> Unit) {
    var query by remember { mutableStateOf("") }
    SPage(if (plugins) "Plugins" else "Skills", tag = if (plugins) "settingsPlugins" else "settingsSkills", onBack = back) {
        SNote(if (plugins) "Plugins add tools and commands to your bots. They live on your computer." else "Skills teach your bots how to do a job. They live on your computer.")
        SField("Search", query, "capabilities_search", { query = it })
        if (!plugins) ServerSkillsSection(query)
        CapabilitiesBody(host, plugins, query, allowCreate = !plugins)
    }
}

/** "From your servers": skills your MCP servers and installed apps offer, one switch each (`PUT /api/v1/mcp/skills/prefs`). Hidden with the flag off or when there are none. A failed save puts the switch back and says so. */
@Composable
private fun ServerSkillsSection(query: String) {
    val context = androidx.compose.ui.platform.LocalContext.current
    if (!com.allternit.core.api.FeatureFlags.isOn(context, com.allternit.core.api.FeatureFlags.MCP_SKILLS)) return
    val scope = rememberCoroutineScope()
    var skills by remember { mutableStateOf<List<com.allternit.core.api.ServerSkill>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { skills = com.allternit.feature.chat.ServerSkillsRepository.list(force = true) }
    val rows = skills.filter { query.isBlank() || it.name.contains(query, ignoreCase = true) || it.id.contains(query, ignoreCase = true) || it.description.contains(query, ignoreCase = true) }
    if (rows.isEmpty()) return
    SLabel("From your servers")
    SCard(Modifier.padding(bottom = 12.dp)) {
        rows.forEachIndexed { i, sk ->
            if (i > 0) SDivider()
            SToggleRow(
                title = sk.name, tag = "serverSkill_${sk.id}", checked = sk.enabled,
                detail = if (sk.source == "app") "From the ${sk.from} app" else "From ${sk.from}",
                onChange = { on ->
                    error = null
                    skills = skills.map { if (it.id == sk.id) it.copy(enabled = on) else it }
                    scope.launch {
                        if (!com.allternit.feature.chat.ServerSkillsRepository.setEnabled(sk.id, on)) {
                            skills = skills.map { if (it.id == sk.id) it.copy(enabled = !on) else it }
                            error = "Couldn't save that change for ${sk.name}. Try again."
                        }
                    }
                },
            )
        }
    }
    SError(error)
}

/** The connector list. [onlyConnected] shows only what is connected. */
@Composable
internal fun ConnectorsBody(
    query: String,
    onlyConnected: Boolean,
    /** Starts connecting this connector once the list loads (iOS `initialConnectorId`). */
    initialConnectorId: String? = null,
    /** The preselected connector's name, so the list can narrow to its row. */
    onInitialConnector: (String) -> Unit = {},
) {
    val scope = rememberCoroutineScope()
    val openLink = rememberLinkOpener()
    val (load, reload) = rememberLoad("connectorsList") { Net.get("connectors").toLoad("load connectors") }
    var busy by remember { mutableStateOf<String?>(null) }
    var keyFor by remember { mutableStateOf<String?>(null) }
    var apiKey by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    // "Who can use this" for a connected connector (Team map, flag `team.map`; iOS ConnectorsListView).
    val teamMapOn = com.allternit.core.api.FeatureFlags.isOn(androidx.compose.ui.platform.LocalContext.current, com.allternit.core.api.FeatureFlags.TEAM_MAP)
    var whoFor by remember { mutableStateOf<Pair<String, String?>?>(null) }
    // The connector whose sign-in is open in the browser: read again until it is connected (3 minutes at most).
    var waiting by remember { mutableStateOf<String?>(null) }
    val latest by androidx.compose.runtime.rememberUpdatedState(load)
    fun rowOf(id: String) = (latest as? Load.Ready)?.value.listUnder("connectors", "items").firstOrNull { it.str("id") == id }
    LaunchedEffect(waiting) {
        val id = waiting ?: return@LaunchedEffect
        repeat(60) {
            kotlinx.coroutines.delay(3_000)
            if (rowOf(id)?.get("connection").obj.str("status") == "connected") { waiting = null; return@LaunchedEffect }
            reload()
        }
        waiting = null
    }
    fun connect(id: String, key: String?) {
        busy = id; error = null; message = null
        scope.launch {
            val body = if (key != null) buildJsonObject { put("api_key", key) } else buildJsonObject {}
            val r = Net.send("POST", "connectors/${LibraryNet.escape(id)}/connect", body)
            if (r is ApiResult.Ok) {
                val o = r.value.obj
                o.str("authorize_url")?.let { openLink(it); waiting = id }
                message = o.str("message")
                keyFor = null; apiKey = ""
                reload()
            } else error = r.friendly("connect")
            busy = null
        }
    }
    // Once, for the preselected connector. One that is connected or can't connect is only shown.
    var startedInitial by remember { mutableStateOf(false) }
    LaunchedEffect(load) {
        if (initialConnectorId == null || startedInitial || load !is Load.Ready) return@LaunchedEffect
        startedInitial = true
        val row = rowOf(initialConnectorId) ?: return@LaunchedEffect
        onInitialConnector(row.str("name") ?: initialConnectorId)
        if (row["connection"].obj.str("status") == "connected" || row.bool("connectable") == false) return@LaunchedEffect
        if (row.str("auth_type") == "api_key") keyFor = initialConnectorId else connect(initialConnectorId, null)
    }
    LoadView(load, reload, "load connectors") { body ->
        val rows = body.listUnder("connectors", "items").filter {
            val connected = it["connection"].obj.str("status") == "connected"
            (!onlyConnected || connected) && (query.isBlank() || (it.str("name") ?: "").contains(query, ignoreCase = true) || (it.str("category") ?: "").contains(query, ignoreCase = true))
        }
        if (rows.isEmpty()) StateBox(if (query.isBlank()) (if (onlyConnected) "Nothing connected yet" else "No connectors yet") else "No connectors match", if (onlyConnected) "Connect an app from Discover and it shows up here." else "Try another word.", null, null, if (query.isBlank()) com.allternit.core.design.EmptyArtKind.Sheets else null) else CCard {
            rows.forEachIndexed { i, c ->
                val id = c.str("id") ?: return@forEachIndexed
                val connected = c["connection"].obj.str("status") == "connected"
                val account = c["connection"].obj.str("account")
                if (i > 0) SDivider()
                SRow(c.str("name") ?: id, "connector_$id", detail = listOfNotNull(c.str("description"), account).joinToString(" · ").ifBlank { null }, chevron = false, logoName = c.str("name") ?: id, logoId = c.str("logo") ?: id,
                    enabled = busy == null && (connected || c.bool("connectable") != false),
                    onClick = { if (connected) confirm = id else if (c.str("auth_type") == "api_key") keyFor = id else connect(id, null) },
                    trailing = {
                        Column(horizontalAlignment = Alignment.End) {
                            ConnectionHardware(if (busy == id) ConnectionHardwareState.Connecting else if (connected) ConnectionHardwareState.Connected else ConnectionHardwareState.Available, compact = true)
                            androidx.compose.material3.Text(if (busy == id) "..." else if (connected) "Connected" else if (waiting == id) "Waiting for sign-in" else "Connect", color = com.allternit.core.design.AllternitTheme.colors.textSecondary, fontSize = 14.sp)
                            if (connected && teamMapOn) Box(
                                Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) { whoFor = id to c.str("name") }.testTag("connectorWho_$id"),
                                contentAlignment = Alignment.CenterEnd,
                            ) {
                                androidx.compose.material3.Text("Who can use this", color = com.allternit.core.design.AllternitTheme.colors.accentPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                            }
                        }
                    })
            }
        }
    }
    message?.let { SNote(it) }
    SError(error)
    whoFor?.let { (id, name) -> com.allternit.feature.bots.TeamWhoCanUseHost("connector", id, name, onDismiss = { whoFor = null }) }
    keyFor?.let { id ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { keyFor = null; apiKey = "" },
            title = { androidx.compose.material3.Text("Enter the API key") },
            text = { SField("API key", apiKey, "connector_apiKey", { apiKey = it }) },
            confirmButton = { androidx.compose.material3.TextButton(enabled = apiKey.isNotBlank(), onClick = { connect(id, apiKey.trim()) }) { androidx.compose.material3.Text("Connect") } },
            dismissButton = { androidx.compose.material3.TextButton(onClick = { keyFor = null; apiKey = "" }) { androidx.compose.material3.Text("Cancel") } },
        )
    }
    confirm?.let { id ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { confirm = null },
            title = { androidx.compose.material3.Text("Disconnect?") },
            text = { androidx.compose.material3.Text("Your bots stop being able to use it.") },
            confirmButton = {
                com.allternit.core.design.HoldDeleteButton(irreversible = true, onClick = {
                    confirm = null
                    scope.launch {
                        val r = Net.send("DELETE", "connectors/${LibraryNet.escape(id)}/disconnect")
                        if (r is ApiResult.Ok) reload() else error = r.friendly("disconnect")
                    }
                }) { androidx.compose.material3.Text("Disconnect", color = Danger) }
            },
            dismissButton = { androidx.compose.material3.TextButton(onClick = { confirm = null }) { androidx.compose.material3.Text("Cancel") } },
        )
    }
}

/** iOS ConnectorsListView: the + sheet's Connectors row, Settings > Connectors and the Catalog's connector rows all land here. */
@Composable
fun ConnectorsRoot(onBack: () -> Unit, initialConnectorId: String? = null) {
    var query by remember { mutableStateOf("") }
    BackHandler(onBack = onBack)
    SPage("Connectors", tag = "connectorsScreen", onBack = onBack) {
        SNote("Connect apps like Gmail, Calendar or GitHub so your bots can use them. You choose what each one can do.")
        SField("Search connectors", query, "connectors_search", { query = it })
        ConnectorsBody(query, onlyConnected = false, initialConnectorId = initialConnectorId, onInitialConnector = { query = it })
        if (query.isBlank()) UseAllternitInOtherApps()
    }
}

/**
 * The Catalog (iOS twin; settings section id stays `customize`): search, the Desktop tabs (All, Connectors, Skills, Plugins, MCP,
 * Commands, CLI tools, Webhooks, More; CatalogTabs.kt), a hero per tab, an Interactive filter, and List / Grid / Deck. All, Connectors and
 * Skills show the sections Your connections, Most used, Trending, New and Categories; a row opens [CatalogDetail]. Polished: the docking
 * block title, search on the neutral fill, and a tab row whose underline follows the pick.
 */
@Composable
fun CustomizeRoot(host: SettingsHost, onBack: () -> Unit, initialTab: Int = 0) {
    var tab by remember { mutableIntStateOf(initialTab) }
    var query by remember { mutableStateOf("") }
    var interactive by remember { mutableStateOf(false) }
    var category by remember { mutableStateOf<String?>(null) }
    var cats by remember { mutableStateOf<List<String>>(emptyList()) }
    var open by remember { mutableStateOf<CatEntry?>(null) }
    val scroll = rememberScrollState()
    var more by remember { mutableStateOf<String?>(null) }
    var searching by remember { mutableStateOf(false) }
    var filterOpen by remember { mutableStateOf(false) }
    // A skill, plugin or command file open in the editor; a webhook opened from the Webhooks tab (or the New webhook form).
    var editFile by remember { mutableStateOf<String?>(null) }
    var webhook by remember { mutableStateOf<JsonObject?>(null) }
    var newWebhook by remember { mutableStateOf(false) }
    // Search · Filter · View: List -> Grid -> Deck on every tab, saved per view.
    val layoutContext = androidx.compose.ui.platform.LocalContext.current
    var layout by remember { mutableStateOf(com.allternit.feature.artifacts.LibraryLayout.load(layoutContext, CATALOG_LAYOUT_KEY, com.allternit.feature.artifacts.LibraryLayout.List)) }
    val (load, reload) = rememberLoad(Triple(query.trim(), category, interactive)) {
        if (query.isNotBlank()) kotlinx.coroutines.delay(250) // a pause in typing, not a request per key
        CatalogClient.list(query, category, interactive)
    }
    val (yours, _) = rememberLoad("catalogYours") { Net.get("connectors").toLoad("load connectors") }
    LaunchedEffect(load) {
        if (category == null && !interactive && query.isBlank()) (load as? Load.Ready)?.let { r -> cats = r.value.flatMap { it.categories }.distinct().sorted() }
    }
    BackHandler { if (open != null) open = null else if (editFile != null) editFile = null else if (webhook != null) webhook = null else if (newWebhook) newWebhook = false else if (more != null) more = null else if (searching) { query = ""; searching = false } else onBack() }
    open?.let { CatalogDetail(host, it) { open = null }; return }
    editFile?.let { CatalogFileEditor(host, it) { editFile = null }; return }
    webhook?.let { WebhooksPage(host, { webhook = null }, initial = it); return }
    if (newWebhook) { WebhooksPage(host, { newWebhook = false }, startCreating = true); return }
    when (more) {
        "mcp" -> { McpPage(host, back = { more = null }); return }
        "mcpAdd" -> { AddMcpServer(host, onCancel = { more = null }, onSaved = { more = null }); return }
        "webhooks" -> { WebhooksPage(host, { more = null }); return }
        "sources" -> { SourcesPage { more = null }; return }
        "skills" -> { CapabilitiesPage(host, plugins = false) { more = null }; return }
        "plugins" -> { CapabilitiesPage(host, plugins = true) { more = null }; return }
        "publish" -> { PublishPage({ more = null }, { more = "plugins" }, host.onClose); return }
    }
    val c = AllternitTheme.colors
    val dockOffset = rememberDockOffset(scroll)
    // Item A: the tab row pins under the docked title once it scrolls past the bar (52 dp). [tabRowY] is the row's top in
    // the scrolled content; a tab picked while pinned opens at its start with the row still pinned.
    var connScope by remember { mutableIntStateOf(0) }
    val pinScope = rememberCoroutineScope()
    val pinPx = with(androidx.compose.ui.platform.LocalDensity.current) { 52.dp.toPx() }
    var viewport by remember { mutableStateOf<androidx.compose.ui.layout.LayoutCoordinates?>(null) }
    var tabRowY by remember { mutableStateOf(-1f) }
    val pinned by remember { androidx.compose.runtime.derivedStateOf { tabRowY >= 0f && scroll.value >= tabRowY - pinPx } }
    fun pickTab(i: Int) {
        val wasPinned = pinned
        tab = i
        if (wasPinned) pinScope.launch { scroll.scrollTo((tabRowY - pinPx).toInt().coerceAtLeast(0)) }
    }
    Box(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().navigationBarsPadding().testTag("customizeScreen")) {
        Column(Modifier.fillMaxSize().onGloballyPositioned { viewport = it }.verticalScroll(scroll)) {
            Spacer(Modifier.height(52.dp))
            TabPage(
                description = "Connectors and skills that shape what the agent can do.",
                modifier = Modifier.dockDescription(dockOffset),
                title = { Box(Modifier.padding(top = 4.dp).height(DockSpec.BH.dp).semantics { heading(); contentDescription = "Catalog" }) },
            ) {}
            Column(Modifier.padding(horizontal = 14.dp).padding(bottom = 32.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (host.account == null) {
                    StateBox("Sign in to browse the Catalog", "Connectors and skills belong to your account.", "Sign in", host.onClose)
                } else {
                    CatalogTabRow(
                        tab,
                        Modifier.onGloballyPositioned { rc ->
                            val v = viewport
                            if (v != null && v.isAttached && rc.isAttached) tabRowY = v.localPositionOf(rc, androidx.compose.ui.geometry.Offset.Zero).y + scroll.value
                        }.then(if (pinned) Modifier.clearAndSetSemantics {} else Modifier),
                    ) { pickTab(it) }
                    // Item E: a rotating featured hero per tab; More keeps the plain hero (it has nothing to feature).
                    if (query.isBlank()) {
                        if (tab == CATALOG_TAB_MORE) CatalogTabHero(tab)
                        else CatalogFeaturedHero(host, tab, load, onOpenEntry = { open = it }, onOpenPlugins = { more = "plugins" })
                    }
                    if (tab == CATALOG_TAB_ALL && query.isBlank() && category == null && !interactive) {
                        var browsing by remember { mutableStateOf(false) }
                        var expanded by remember { mutableStateOf("") }
                        CCard {
                            SRow("Browse categories", "catalogBrowse", value = if (browsing) "Hide" else "Show",
                                chevron = false, onClick = { browsing = !browsing })
                            if (browsing) catalogBrowse.forEach { (group, entries) ->
                                SRow(group, "catalogGroup_$group", value = entries.size.toString(),
                                    onClick = { expanded = if (expanded == group) "" else group })
                                if (expanded == group) entries.forEach { (label, term) ->
                                    SRow(label, "catalogBrowse_${group}_$label", onClick = {
                                        query = term
                                        searching = true
                                        pinScope.launch { scroll.scrollTo(0) }
                                    })
                                }
                            }
                        }
                    }
                    when (tab) {
                        CATALOG_TAB_SKILLS -> {
                            CatalogCapsSection(host, plugins = false, query, layout, onEdit = { editFile = it }, onManage = { more = "skills" })
                            SLabel("Directory")
                            CatalogBody(load, reload, tab, query, category, interactive, yours, layout) { open = it }
                        }
                        CATALOG_TAB_PLUGINS -> CatalogCapsSection(host, plugins = true, query, layout, onEdit = { editFile = it }, onManage = { more = "plugins" })
                        CATALOG_TAB_MCP -> CatalogMcpTab(query, layout, load, reload, onOpenEntry = { open = it }, startChat = host.startChat, openManager = host.openAppManager)
                        // MCP Apps C: Connectors holds sign-in apps and the tools-only servers that run on your computer.
                        CATALOG_TAB_CONNECTORS -> {
                            ConnectorScopeChips(connScope) { connScope = it }
                            if (connScope != 2) CatalogBody(load, reload, tab, query, category, interactive, yours, layout) { open = it }
                            if (connScope != 1) CatalogMcpServersSection(host, query, layout, onAddServer = { more = "mcpAdd" })
                        }
                        CATALOG_TAB_COMMANDS -> CatalogCommandsTab(host, query, layout, onEdit = { editFile = it })
                        CATALOG_TAB_CLI -> CatalogCliToolsTab(host, query, layout)
                        CATALOG_TAB_WEBHOOKS -> CatalogWebhooksTab(query, layout, onOpen = { webhook = it }, onNew = { newWebhook = true })
                        CATALOG_TAB_MORE -> CatalogMoreTab(layout) { more = it }
                        else -> CatalogBody(load, reload, tab, query, category, interactive, yours, layout) { open = it }
                    }
                }
            }
        }
        if (pinned && host.account != null) Box(
            Modifier.padding(top = 52.dp).fillMaxWidth().background(c.bgPrimary).padding(horizontal = 14.dp).testTag("catalogTabsPinnedBar"),
        ) {
            CatalogTabRow(tab, tagPrefix = "catalogTabPinned") { pickTab(it) }
            Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(1.dp).background(c.borderSubtle))
        }
        // A1: Catalog docks 12 dp after the round back button, which reports its edge with dockLeadAnchor.
        CompositionLocalProvider(LocalDockLeadState provides remember { DockLeadState() }) {
            DockingBlockTitle("Catalog", dockOffset, barCenter = 26.dp, modifier = Modifier.fillMaxSize(), top = 56.dp)
            // Item 9: Search drops the field in at the very top in place of the bar; Cancel clears and closes it.
            if (searching) com.allternit.feature.artifacts.LibraryTopSearch(true, query, "Search the Catalog", "catalogSearchField", onCancel = { query = ""; searching = false }) { query = it }
            else Box(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                GlassCircleButton(onClick = onBack, contentDescription = "Back", modifier = Modifier.dockLeadAnchor().testTag("settingsBack")) {
                    Icon(painterResource(DesignR.drawable.ph_caret_left), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
                }
                // G1 + item 19: plain Search and Filter icons. Filter holds Type (All, Connectors, Skills: the old tabs),
                // Show (Interactive only) and Category. A picked type shows its icon on coral; Interactive or a category sets the dot.
                if (host.account != null) com.allternit.feature.artifacts.HeaderCapsule(Modifier.align(Alignment.CenterEnd)) {
                    com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_magnifying_glass, "Search the Catalog", "catalogSearch") { searching = true }
                    com.allternit.feature.artifacts.LibraryFilterMenu(
                        open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter the Catalog", testTag = "catalogFilter",
                        activeIcon = if (tab == 0) null else catalogTabIcon(tab),
                        dot = interactive || category != null,
                    ) {
                        com.allternit.feature.artifacts.LibraryFilterTitle("Type")
                        CATALOG_TABS.forEachIndexed { i, label ->
                            com.allternit.feature.artifacts.LibraryFilterRow(label, if (i == 0) DesignR.drawable.ph_squares_four else catalogTabIcon(i), tab == i, "catalogTab_$i") { tab = i }
                        }
                        com.allternit.feature.artifacts.LibraryFilterTitle("Show")
                        com.allternit.feature.artifacts.LibraryFilterRow("Interactive only", DesignR.drawable.ph_sparkle, interactive, "catalogInteractive") { interactive = !interactive }
                        if (cats.isNotEmpty()) {
                            com.allternit.feature.artifacts.LibraryFilterTitle("Category")
                            com.allternit.feature.artifacts.LibraryFilterRow("All", DesignR.drawable.ph_squares_four, category == null, "catalogCategory_all") { category = null }
                            cats.forEach { cat ->
                                com.allternit.feature.artifacts.LibraryFilterRow(cat.replaceFirstChar { ch -> ch.uppercase() }, DesignR.drawable.ph_stack, category == cat, "catalogCategory_$cat") { category = cat }
                            }
                        }
                    }
                    com.allternit.feature.artifacts.LibraryLayoutButton(layout) { layout = it; com.allternit.feature.artifacts.LibraryLayout.save(layoutContext, CATALOG_LAYOUT_KEY, it) }
                }
            }
        }
        if (host.account != null) CustomizeIntroHost()
    }
}

/** Sections when nothing is searched or filtered; one Results list when something is. */
@Composable
private fun CatalogBody(
    load: Load<List<CatEntry>>, retry: () -> Unit, tab: Int, query: String, category: String?, interactive: Boolean,
    yours: Load<JsonElement>, layout: com.allternit.feature.artifacts.LibraryLayout, onOpen: (CatEntry) -> Unit,
) {
    LoadView(load, retry, "load the Catalog") { all ->
        val entries = all.filter { tab == CATALOG_TAB_ALL || (tab == CATALOG_TAB_CONNECTORS && !it.isSkill) || (tab == CATALOG_TAB_SKILLS && it.isSkill) }
        val filtered = query.isNotBlank() || category != null || interactive
        val connectedIds = (yours as? Load.Ready)?.value.listUnder("connectors", "items")
            ?.filter { it["connection"].obj.str("status") == "connected" }?.mapNotNull { it.str("id") }?.toSet()
        if (!filtered) {
            val mine = (yours as? Load.Ready)?.value.listUnder("connectors", "items").filter { it["connection"].obj.str("status") == "connected" }
            if (tab != CATALOG_TAB_SKILLS && mine.isNotEmpty()) {
                SLabel("Your connections")
                CCard {
                    mine.forEachIndexed { i, m ->
                        val id = m.str("id") ?: return@forEachIndexed
                        if (i > 0) SDivider()
                        val match = all.firstOrNull { it.connectorId == id }
                        SRow(m.str("name") ?: id, "catalogYours_$id", detail = m["connection"].obj.str("account"), chevron = match != null, logoName = m.str("name") ?: id, logoId = m.str("logo") ?: id,
                            onClick = match?.let { e -> { onOpen(e) } }, trailing = { ConnectionHardware(ConnectionHardwareState.Connected, compact = true) })
                    }
                }
            }
            CatalogSection("Most used", entries.sortedByDescending { it.popularity }.take(5), onOpen, layout, connectedIds)
            CatalogSection("Trending", entries.filter { it.trending }.take(5), onOpen, layout, connectedIds)
            CatalogSection("New", entries.filter { it.isNew }.take(5), onOpen, layout, connectedIds)
        }
        if (filtered) {
            if (entries.isEmpty()) StateBox("Nothing matches", "Try another word or turn a filter off.", null, null, art = com.allternit.core.design.EmptyArtKind.Search)
            else CatalogSection(null, entries, onOpen, layout, connectedIds)
        }
    }
}

@Composable
private fun CatalogSection(title: String?, entries: List<CatEntry>, onOpen: (CatEntry) -> Unit, layout: com.allternit.feature.artifacts.LibraryLayout, connectedIds: Set<String>?) {
    if (entries.isEmpty()) return
    if (title != null) SLabel(title)
    if (layout == com.allternit.feature.artifacts.LibraryLayout.Grid) com.allternit.feature.artifacts.LibraryTwoColumnGrid(entries) { e -> CCard(Modifier.fillMaxHeight()) { CatalogRow(e, connectedIds) { onOpen(e) } } }
    else if (layout == com.allternit.feature.artifacts.LibraryLayout.Deck) CatalogDeck(entries) { e -> CCard(Modifier.fillMaxHeight()) { CatalogDeckCard(e, connectedIds) { onOpen(e) } } }
    else CCard {
        entries.forEachIndexed { i, e ->
            if (i > 0) SDivider()
            CatalogRow(e, connectedIds) { onOpen(e) }
        }
    }
}

private const val CATALOG_LAYOUT_KEY = "allternit-overview-layout:phone:catalog"

/** Deck card: a 44 dp logo, the name with verified, the whole blurb, "Connector · By author" and the Interactive chip. */
@Composable
private fun CatalogDeckCard(e: CatEntry, connectedIds: Set<String>?, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onClick).testTag("catalogDeck_${e.id}").padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            CatalogIcon(e, size = 44.dp)
            Spacer(Modifier.weight(1f))
        if (e.interactive) Box(Modifier.clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 3.dp)) {
                androidx.compose.material3.Text("Interactive", color = c.textSecondary, fontSize = 11.sp)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            androidx.compose.material3.Text(e.name, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            if (e.verified) androidx.compose.material3.Text("Verified", color = c.textTertiary, fontSize = 11.sp)
        }
        e.blurb?.let { androidx.compose.material3.Text(it, color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp, maxLines = 5, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis) }
        androidx.compose.material3.Text(e.kindLine, color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        if (!e.isSkill) ConnectionHardware(if (connectedIds == null) ConnectionHardwareState.Unknown else if (e.connectorId in connectedIds) ConnectionHardwareState.Connected else ConnectionHardwareState.Available)
    }
}

/** Logo tile 32 dp, name with verified, one-line blurb, "Connector · By author", and the Interactive chip. */
@Composable
private fun CatalogRow(e: CatEntry, connectedIds: Set<String>?, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onClick).testTag("catalog_${e.id}").padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        CatalogIcon(e, size = 32.dp)
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                androidx.compose.material3.Text(e.name, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (e.verified) androidx.compose.material3.Text("Verified", color = c.textTertiary, fontSize = 11.sp)
            }
            e.blurb?.let { androidx.compose.material3.Text(it, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis) }
            androidx.compose.material3.Text(e.kindLine, color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
        if (!e.isSkill) ConnectionHardware(if (connectedIds == null) ConnectionHardwareState.Unknown else if (e.connectorId in connectedIds) ConnectionHardwareState.Connected else ConnectionHardwareState.Available, compact = true)
        if (e.interactive) Box(Modifier.clip(RoundedCornerShape(50)).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 3.dp)) {
            androidx.compose.material3.Text("Interactive", color = c.textSecondary, fontSize = 11.sp)
        }
    }
}

/**
 * Items 51-53 (11-30): a pushed Catalog page (MCP, Webhooks, Sources) gets the Catalog's chrome: the docking title
 * (SPage), the white top-right capsule with Search, and the search field that drops in at the very top in place of
 * the bar (LibraryTopSearch). Cancel or Back clears and closes it.
 */
internal class PageSearch {
    var query by mutableStateOf("")
    var open by mutableStateOf(false)
    fun close() { query = ""; open = false }
    /** True when nothing is searched, or any of [fields] holds the query. */
    fun matches(vararg fields: String?): Boolean {
        val q = query.trim()
        return q.isEmpty() || fields.any { it?.contains(q, ignoreCase = true) == true }
    }
}

@Composable
internal fun rememberPageSearch(): PageSearch = remember { PageSearch() }

/** The top-right capsule: Search, then [extra] buttons (Add). */
@Composable
internal fun PageSearchCapsule(search: PageSearch, label: String, tag: String, extra: @Composable () -> Unit = {}) {
    com.allternit.feature.artifacts.HeaderCapsule {
        com.allternit.feature.artifacts.LibraryIconButton(DesignR.drawable.ph_magnifying_glass, label, tag) { search.open = true }
        extra()
    }
}

/** SPage's `topSearch` slot while [search] is open; null otherwise. Back closes the search first. */
@Composable
internal fun pageTopSearch(search: PageSearch, placeholder: String, tag: String): (@Composable () -> Unit)? {
    BackHandler(enabled = search.open) { search.close() }
    if (!search.open) return null
    return { com.allternit.feature.artifacts.LibraryTopSearch(true, search.query, placeholder, tag, onCancel = { search.close() }) { search.query = it } }
}
