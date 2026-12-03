package com.allternit.feature.settings

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AProtocolMark
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.LockupSweep
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryLayout
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibraryTwoColumnGrid
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

/*
 * Catalog tabs, Desktop parity (allternit-ai src/views/catalog, 2026-12-03): All · Connectors · Skills · Plugins · MCP ·
 * Commands · CLI tools · Webhooks · More. Each tab gets a light hero (white card, neutral-fill clip frame, the A://TERNIT
 * lockup sweep, a headline and one line) and List / Grid / Deck. Installed skills, plugins, MCP servers and webhooks get a
 * switch and open their editor. Every route here is one Desktop or this module already calls.
 */

internal const val CATALOG_TAB_ALL = 0
internal const val CATALOG_TAB_CONNECTORS = 1
internal const val CATALOG_TAB_SKILLS = 2
internal const val CATALOG_TAB_PLUGINS = 3
internal const val CATALOG_TAB_MCP = 4
internal const val CATALOG_TAB_COMMANDS = 5
internal const val CATALOG_TAB_CLI = 6
internal const val CATALOG_TAB_WEBHOOKS = 7
internal const val CATALOG_TAB_MORE = 8

internal val CATALOG_TABS = listOf("All", "Connectors", "Skills", "Plugins", "MCP", "Commands", "CLI tools", "Webhooks", "More")

/** The Filter menu's Type icons and each tab's main glyph. */
internal fun catalogTabIcon(i: Int): Int = when (i) {
    CATALOG_TAB_CONNECTORS -> DesignR.drawable.ph_plugs_connected
    CATALOG_TAB_SKILLS -> DesignR.drawable.ph_sparkle
    CATALOG_TAB_PLUGINS -> DesignR.drawable.ph_puzzle_piece
    CATALOG_TAB_MCP -> DesignR.drawable.ph_squares_four
    CATALOG_TAB_COMMANDS -> DesignR.drawable.ph_terminal
    CATALOG_TAB_CLI -> DesignR.drawable.ph_terminal_window
    CATALOG_TAB_WEBHOOKS -> DesignR.drawable.ph_webhooks_logo
    CATALOG_TAB_MORE -> DesignR.drawable.ph_dots_three
    else -> DesignR.drawable.ph_squares_four
}

// MARK: - Tab row

/** The sideways-scrolling tab row (Desktop phone Catalog): the picked tab is in primary ink with an underline. */
@Composable
internal fun CatalogTabRow(tab: Int, onPick: (Int) -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 2.dp).testTag("catalogTabs"),
        horizontalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        CATALOG_TABS.forEachIndexed { i, label ->
            val on = tab == i
            Column(
                Modifier.width(IntrinsicSize.Max).heightIn(min = 44.dp).clickable(role = Role.Tab) { onPick(i) }.semantics { selected = on }.testTag("catalogTabRow_$i"),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 15.sp, fontWeight = if (on) FontWeight.Medium else FontWeight.Normal, maxLines = 1)
                Spacer(Modifier.height(6.dp))
                Box(Modifier.fillMaxWidth().height(2.dp).clip(RoundedCornerShape(1.dp)).background(if (on) c.textPrimary else androidx.compose.ui.graphics.Color.Transparent))
            }
        }
    }
}

// MARK: - Hero

private class HeroCopy(val suffix: String, val title: String, val line: String)

/** Desktop CatalogHero COPY, word for word; More is phone-only (Sources and Publish sit in Desktop's More menu). */
private fun heroCopy(tab: Int): HeroCopy = when (tab) {
    CATALOG_TAB_CONNECTORS -> HeroCopy("CONNECTORS", "Connect the apps you already use", "Once connected, Gizzi can read and act in them for you.")
    CATALOG_TAB_SKILLS -> HeroCopy("SKILLS", "Teach Gizzi how you work", "A skill is a short instruction file. Add one and Gizzi follows it every time.")
    CATALOG_TAB_PLUGINS -> HeroCopy("PLUGINS", "Take Allternit into your other tools", "Plugins bring Gizzi into Word, Excel and more, right where you work.")
    CATALOG_TAB_MCP -> HeroCopy("MCP", "Apps and tools from MCP servers", "Some MCP servers bring an app with its own screen; others give Gizzi a new set of tools, like docs search, repos or a browser.")
    CATALOG_TAB_COMMANDS -> HeroCopy("COMMANDS", "Save a prompt as a slash command", "Type / in any chat to run one. Each command is a short file that Gizzi fills in for you.")
    CATALOG_TAB_CLI -> HeroCopy("CLI TOOLS", "Run coding agents as brains", "Install a coding CLI, sign in with your own plan, then pick it as the brain for any chat.")
    CATALOG_TAB_WEBHOOKS -> HeroCopy("WEBHOOKS", "Start a bot when something happens", "A webhook gives an app a private address. When it fires, your bot starts, and asks you before it acts.")
    CATALOG_TAB_MORE -> HeroCopy("MORE", "Sources and publishing", "See where your skills and plugins come from, and share what you built.")
    else -> HeroCopy("CATALOG", "Everything Gizzi can use", "Connect your apps, add skills and install plugins, all in one place.")
}

/** The three glyphs that circle the A:// hub in each tab's clip. */
private fun heroGlyphs(tab: Int): List<Int> = when (tab) {
    CATALOG_TAB_CONNECTORS -> listOf(DesignR.drawable.ph_envelope, DesignR.drawable.ph_code, DesignR.drawable.ph_chat_circle)
    CATALOG_TAB_SKILLS -> listOf(DesignR.drawable.ph_book_open, DesignR.drawable.ph_sparkle, DesignR.drawable.ph_file_text)
    CATALOG_TAB_PLUGINS -> listOf(DesignR.drawable.ph_file_text, DesignR.drawable.ph_table, DesignR.drawable.ph_globe)
    CATALOG_TAB_MCP -> listOf(DesignR.drawable.ph_plugs_connected, DesignR.drawable.ph_squares_four, DesignR.drawable.ph_stack)
    CATALOG_TAB_COMMANDS -> listOf(DesignR.drawable.ph_terminal, DesignR.drawable.ph_pencil_simple, DesignR.drawable.ph_lightning)
    CATALOG_TAB_CLI -> listOf(DesignR.drawable.ph_terminal_window, DesignR.drawable.ph_code, DesignR.drawable.ph_terminal)
    CATALOG_TAB_WEBHOOKS -> listOf(DesignR.drawable.ph_webhooks_logo, DesignR.drawable.ph_lightning, DesignR.drawable.ph_chat_circle)
    CATALOG_TAB_MORE -> listOf(DesignR.drawable.ph_stack, DesignR.drawable.ph_arrow_square_out, DesignR.drawable.ph_dots_three)
    else -> listOf(DesignR.drawable.ph_plugs_connected, DesignR.drawable.ph_sparkle, DesignR.drawable.ph_puzzle_piece)
}

/**
 * Desktop CatalogHero ("light split", stacked on the phone): a white card with a neutral-fill clip frame on top, then the
 * A://TERNIT lockup sweep, a headline and one line. The clip is the tab's mark: the A:// hub with three of the tab's
 * glyphs circling it. Reduced motion (app switch or system): the glyphs hold still and the lockup does not sweep.
 */
@Composable
internal fun CatalogTabHero(tab: Int) {
    val c = AllternitTheme.colors
    val copy = heroCopy(tab)
    val reduced = rememberReduceMotion()
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(18.dp))
            .padding(12.dp).semantics(mergeDescendants = true) {}.testTag("catalogHero_$tab"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CatalogTabMark(tab, reduced)
        Column(Modifier.padding(horizontal = 4.dp, vertical = 2.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            LockupSweep(copy.suffix, height = 12.dp, reduced = reduced)
            Text(copy.title, color = c.textPrimary, fontSize = 22.sp, lineHeight = 26.sp, fontWeight = FontWeight.Medium)
            Text(copy.line, color = c.textSecondary, fontSize = 15.sp, lineHeight = 21.sp)
        }
    }
}

/** The tab's animated mark: the A:// hub tile in the middle of a neutral-fill frame, three glyph tiles slowly circling it. */
@Composable
private fun CatalogTabMark(tab: Int, reduced: Boolean) {
    val c = AllternitTheme.colors
    val glyphs = heroGlyphs(tab)
    val turn = rememberInfiniteTransition(label = "catalogMark")
    val spin by turn.animateFloat(0f, 360f, infiniteRepeatable(tween(18000, easing = LinearEasing), RepeatMode.Restart), label = "spin")
    val bob by turn.animateFloat(0f, 1f, infiniteRepeatable(tween(1600, easing = LinearEasing), RepeatMode.Reverse), label = "bob")
    val angle = if (reduced) 0f else spin
    Box(
        Modifier.fillMaxWidth().height(124.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)
            .semantics { contentDescription = "${CATALOG_TABS[tab]} animation" },
        contentAlignment = Alignment.Center,
    ) {
        val density = androidx.compose.ui.platform.LocalDensity.current
        val rx = with(density) { 92.dp.toPx() }
        val ry = with(density) { 34.dp.toPx() }
        glyphs.forEachIndexed { i, icon ->
            val a = Math.toRadians((angle + i * 120f + 30f).toDouble())
            val lift = if (reduced) 0f else with(density) { 2.dp.toPx() } * (if (i % 2 == 0) bob else 1f - bob)
            Box(Modifier.offset { IntOffset((rx * cos(a)).roundToInt(), (ry * sin(a) - lift).roundToInt()) }) {
                STile(icon, c.textPrimary, size = 34.dp)
            }
        }
        val hub = RoundedCornerShape(14.dp)
        Box(Modifier.size(56.dp).clip(hub).background(c.bgPrimary).border(1.dp, c.borderSubtle, hub), contentAlignment = Alignment.Center) {
            AProtocolMark(height = 12.dp)
        }
    }
}

// MARK: - List / Grid / Deck

/** One row on a non-directory tab. [checked] non-null draws a switch; [action] draws a small neutral button. */
internal class CatalogItem(
    val key: String,
    val title: String,
    val detail: String?,
    val icon: Int,
    val checked: Boolean? = null,
    val busy: Boolean = false,
    val onToggle: ((Boolean) -> Unit)? = null,
    val onOpen: (() -> Unit)? = null,
    val action: String? = null,
    val onAction: (() -> Unit)? = null,
)

/** Deck: whole cards that wrap into rows (one per row on a phone, more on a wide screen) and scroll down with the page. */
@Composable
internal fun <T> CatalogDeck(items: List<T>, cell: @Composable (T) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val cols = (maxWidth / 300.dp).toInt().coerceAtLeast(1)
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            items.chunked(cols).forEach { row ->
                Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    row.forEach { Box(Modifier.weight(1f).fillMaxHeight()) { cell(it) } }
                    repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
internal fun CatalogItems(items: List<CatalogItem>, layout: LibraryLayout) {
    if (items.isEmpty()) return
    when (layout) {
        LibraryLayout.List -> CCard {
            items.forEachIndexed { i, it ->
                if (i > 0) SDivider()
                val trailing = catalogItemTrailing(it)
                SRow(it.title, "catalogItem_${it.key}", icon = it.icon, detail = it.detail, chevron = it.onOpen != null, onClick = it.onOpen, trailing = trailing)
            }
        }
        LibraryLayout.Grid -> LibraryTwoColumnGrid(items) { CCard(Modifier.fillMaxHeight()) { CatalogItemCard(it, deck = false) } }
        LibraryLayout.Deck -> CatalogDeck(items) { CCard(Modifier.fillMaxHeight()) { CatalogItemCard(it, deck = true) } }
    }
}

private fun catalogItemTrailing(item: CatalogItem): (@Composable () -> Unit)? {
    if (item.checked != null && item.onToggle != null) return @Composable { CatalogSwitch(item) }
    if (item.action != null) return @Composable { CatalogActionButton(item) }
    return null
}

@Composable
private fun CatalogSwitch(item: CatalogItem) {
    val on = item.checked ?: false
    Box(
        Modifier.heightIn(min = 44.dp).clickable(enabled = !item.busy, role = Role.Switch) { item.onToggle?.invoke(!on) }
            .semantics { contentDescription = "${item.title} ${if (on) "on" else "off"}" }.testTag("catalogToggle_${item.key}"),
        contentAlignment = Alignment.Center,
    ) { SSwitch(on, enabled = !item.busy, pressed = false) }
}

@Composable
private fun CatalogActionButton(item: CatalogItem) {
    val c = AllternitTheme.colors
    Box(
        Modifier.heightIn(min = 32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral)
            .clickable(enabled = item.onAction != null && !item.busy, role = Role.Button) { item.onAction?.invoke() }
            .padding(horizontal = 12.dp, vertical = 6.dp).testTag("catalogAction_${item.key}"),
        contentAlignment = Alignment.Center,
    ) { Text(if (item.busy) "..." else item.action ?: "", color = c.textPrimary, fontSize = 13.sp) }
}

/** Grid and Deck card: tile and switch (or action) on top, name, detail; Deck shows more of the detail and a bigger tile. */
@Composable
private fun CatalogItemCard(item: CatalogItem, deck: Boolean) {
    val c = AllternitTheme.colors
    Column(
        Modifier.fillMaxWidth().then(if (item.onOpen != null) Modifier.clickable(role = Role.Button) { item.onOpen?.invoke() } else Modifier)
            .padding(14.dp).testTag("catalogCard_${item.key}"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            STile(item.icon, c.textPrimary, size = if (deck) 40.dp else 30.dp)
            Spacer(Modifier.weight(1f))
            catalogItemTrailing(item)?.invoke()
        }
        Text(item.title, color = c.textPrimary, fontSize = if (deck) 17.sp else 15.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        item.detail?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp, maxLines = if (deck) 5 else 2, overflow = TextOverflow.Ellipsis) }
        if (deck && item.onOpen != null && (item.checked != null || item.action != null)) Text("Open", color = c.textTertiary, fontSize = 12.sp)
    }
}

// MARK: - Skills and Plugins (installed on the computer)

/**
 * Your skills or plugins: one switch each (`enabled` in the folder's config.json, the same write as Settings > Skills)
 * and a tap opens the editor (SKILL.md for a skill, config.json for a plugin). Create and Remove stay on the Skills page.
 */
@Composable
internal fun CatalogCapsSection(host: SettingsHost, plugins: Boolean, query: String, layout: LibraryLayout, onEdit: (String) -> Unit, onManage: () -> Unit) {
    val scope = rememberCoroutineScope()
    val kind = if (plugins) "plugin" else "skill"
    val (load, reload) = rememberLoad("catalogCaps_$kind") { scanCaps(host, plugins) }
    var overrides by remember { mutableStateOf<Map<String, Boolean>>(emptyMap()) }
    var busy by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    SLabel(if (plugins) "Your plugins" else "Your skills")
    LoadView(load, reload, "load your ${kind}s") { caps ->
        val shown = caps.filter { query.isBlank() || it.name.contains(query.trim(), ignoreCase = true) }
        if (shown.isEmpty()) SNote(if (query.isBlank()) "No ${kind}s on your computer yet." else "No ${kind}s match \"${query.trim()}\".")
        else CatalogItems(shown.map { cap ->
            val on = overrides[cap.dir] ?: cap.enabled
            CatalogItem(
                key = "${kind}_${cap.name}", title = cap.name, detail = cap.dir, icon = catalogTabIcon(if (plugins) CATALOG_TAB_PLUGINS else CATALOG_TAB_SKILLS),
                checked = on, busy = busy == cap.dir,
                onToggle = { v ->
                    overrides = overrides + (cap.dir to v)
                    busy = cap.dir
                    error = null
                    scope.launch {
                        val current = runtimeLoad(host, "GET", "/api/v1/files/read?path=${LibraryNet.escape(cap.dir + "/config.json")}") as? Load.Ready
                        val old = runCatching { Json.parseToJsonElement(current?.value.obj.str("content") ?: "{}").obj }.getOrNull() ?: JsonObject(emptyMap())
                        val r = writeFile(host, cap.dir + "/config.json", JsonObject(old + ("enabled" to JsonPrimitive(v))).toString())
                        if (r !is Load.Ready) {
                            overrides = overrides + (cap.dir to !v)
                            error = "Couldn't turn ${cap.name} ${if (v) "on" else "off"}. ${(r as? Load.Failed)?.message.orEmpty()}"
                        }
                        busy = null
                    }
                },
                onOpen = { onEdit(if (plugins) "${cap.dir}/config.json" else "${cap.dir}/SKILL.md") },
            )
        }, layout)
    }
    SError(error)
    CCard(Modifier.padding(top = 4.dp)) {
        SRow(if (plugins) "Manage plugins" else "Create or remove skills", "catalog_manage_$kind", icon = DesignR.drawable.ph_pencil_simple, onClick = onManage)
    }
}

// MARK: - MCP (Apps + Servers)

private class McpAppRow(val id: String, val name: String, val connected: Boolean, val mode: String?)

/** MCP Apps installed on the account (`mcp-app-installs` joined with `mcp/connectors`, as the MCP Apps view does). */
private suspend fun loadMcpApps(): Load<List<McpAppRow>> {
    val installs = Net.get("mcp-app-installs").toLoad("load your apps")
    if (installs is Load.Failed) return installs
    if (installs !is Load.Ready) return Load.Ready(emptyList()) // no computer is not an error here
    val connectors = (Net.get("mcp/connectors") as? ApiResult.Ok)?.value.listUnder("connectors")
    val byId = connectors.associateBy { it.str("id") }
    return Load.Ready(installs.value.listUnder("items").mapNotNull { rec ->
        val appId = rec.str("appId") ?: return@mapNotNull null
        val conn = byId[rec.str("connectorId")]
        val live = conn != null && conn.bool("enabled") != false && conn.bool("needs_reauth") != true
        McpAppRow(appId, conn.str("name") ?: appId.replace(Regex("^(connector:|mcp:|url:)"), ""), live, rec.str("permissionMode"))
    })
}

/**
 * Desktop CatalogMcp: one MCP tab with two sections. Apps are MCP servers with their own screen (installed on the
 * account), then "Use Allternit in other apps". Servers are the tools-only servers on the computer (`GET /api/v1/mcp`),
 * one switch each (connect / disconnect, the MCP page's routes), and Add MCP server.
 */
@Composable
internal fun CatalogMcpTab(host: SettingsHost, query: String, layout: LibraryLayout, onAddServer: () -> Unit) {
    val scope = rememberCoroutineScope()
    val q = query.trim()
    SLabel("Apps")
    val (apps, reloadApps) = rememberLoad("catalogMcpApps") { loadMcpApps() }
    LoadView(apps, reloadApps, "load your apps") { list ->
        val shown = list.filter { q.isEmpty() || it.name.contains(q, ignoreCase = true) }
        if (shown.isEmpty()) SNote(if (q.isEmpty()) "No MCP apps yet. An app you add from a chat or from MCP Apps shows up here." else "No apps match \"$q\".")
        else CatalogItems(shown.map { a ->
            val mode = when (a.mode) { "always" -> "Runs without asking"; "never" -> "Off"; null -> null; else -> "Asks first" }
            CatalogItem("mcpApp_${a.id}", a.name, listOfNotNull(if (a.connected) "Connected" else "Needs sign-in", mode).joinToString(" · "), DesignR.drawable.ph_squares_four)
        }, layout)
    }
    if (q.isEmpty()) UseAllternitInOtherApps()
    SLabel("Servers")
    val (servers, reloadServers) = rememberLoad("catalogMcpServers") { runtimeLoad(host, "GET", "/api/v1/mcp") }
    var busy by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LoadView(servers, reloadServers, "load MCP servers") { body ->
        val all = body.listUnder("servers", "mcp", "items")
        val shown = all.filter { q.isEmpty() || (it.str("name") ?: it.str("id") ?: "").contains(q, ignoreCase = true) }
        if (all.isEmpty()) SNote("No MCP servers yet. Add one, or add it to your computer's MCP config.")
        else if (shown.isEmpty()) SNote("No servers match \"$q\".")
        else CatalogItems(shown.mapNotNull { s ->
            val name = s.str("name") ?: s.str("id") ?: return@mapNotNull null
            val status = s.str("status") ?: if (s.bool("connected") == true) "connected" else "disconnected"
            val tools = (s["tools"] as? JsonPrimitive)?.content?.toDoubleOrNull() ?: (s["toolCount"] as? JsonPrimitive)?.content?.toDoubleOrNull()
            CatalogItem(
                key = "mcp_$name", title = name,
                detail = listOfNotNull(status.replaceFirstChar { it.uppercase() }, tools?.let { "${it.toLong()} tools" }).joinToString(" · "),
                icon = DesignR.drawable.ph_plugs_connected, checked = status == "connected", busy = busy == name,
                onToggle = { on ->
                    busy = name
                    error = null
                    scope.launch {
                        val r = runtimeLoad(host, "POST", "/api/v1/mcp/${LibraryNet.escape(name)}/${if (on) "connect" else "disconnect"}", "{}")
                        if (r is Load.Ready) reloadServers() else error = (r as? Load.Failed)?.message ?: "Connect a computer first."
                        busy = null
                    }
                },
            )
        }, layout)
    }
    SError(error)
    CCard(Modifier.padding(top = 4.dp)) { SRow("Add MCP server", "catalog_mcp_add", icon = DesignR.drawable.ph_plus, onClick = onAddServer) }
}

// MARK: - Commands

/** gizzi's command folders first (Add writes there), then the other folders Desktop reads. */
private val COMMAND_DIRS = listOf("~/.config/gizzi-code/command", "~/.config/gizzi-code/commands", "~/.claude/commands", "~/.allternit/commands")
private const val COMMAND_ADD_DIR = "~/.config/gizzi-code/command"

private class CommandFile(val trigger: String, val path: String)

private suspend fun scanCommands(host: SettingsHost): Load<List<CommandFile>> {
    val found = LinkedHashMap<String, String>()
    for (dir in COMMAND_DIRS) {
        when (val l = listDir(host, dir)) {
            is Load.Ready -> l.value.filter { !it.isDir() && it.entryName().endsWith(".md", ignoreCase = true) }.forEach { e ->
                found.putIfAbsent(e.entryName().removeSuffix(".md").removeSuffix(".MD"), e.str("path") ?: "$dir/${e.entryName()}")
            }
            Load.NoComputer -> return Load.NoComputer
            else -> Unit // a folder that does not exist yet
        }
    }
    return Load.Ready(found.map { (t, p) -> CommandFile(t, p) }.sortedBy { it.trigger.lowercase() })
}

/** Desktop CatalogCommands: your slash commands (tap to edit the file), then the directory with Add. */
@Composable
internal fun CatalogCommandsTab(host: SettingsHost, query: String, layout: LibraryLayout, onEdit: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    val q = query.trim()
    val (load, reload) = rememberLoad("catalogCommands") { scanCommands(host) }
    var adding by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    SLabel("Your commands")
    LoadView(load, reload, "load your commands") { mine ->
        val shown = mine.filter { q.isEmpty() || it.trigger.contains(q, ignoreCase = true) }
        if (shown.isEmpty()) SNote(if (q.isEmpty()) "No commands on your computer yet. Add one below." else "No commands match \"$q\".")
        else CatalogItems(shown.map { f -> CatalogItem("command_${f.trigger}", "/${f.trigger}", f.path, DesignR.drawable.ph_terminal, onOpen = { onEdit(f.path) }) }, layout)
        val have = mine.map { it.trigger.lowercase() }.toSet()
        SLabel("Directory")
        val dir = DIRECTORY_COMMANDS.filter { q.isEmpty() || "${it.trigger} ${it.name} ${it.description} ${it.category}".contains(q, ignoreCase = true) }
        if (dir.isEmpty()) SNote("Nothing matches. Clear the search to see every command.")
        else CatalogItems(dir.map { d ->
            val added = d.trigger.lowercase() in have
            CatalogItem(
                key = "dirCommand_${d.trigger}", title = d.name, detail = "/${d.trigger} · ${d.description}", icon = DesignR.drawable.ph_terminal,
                busy = adding == d.trigger, action = if (added) "Added" else "Add",
                onAction = if (added) null else ({
                    adding = d.trigger
                    error = null
                    scope.launch {
                        val r = writeFile(host, "$COMMAND_ADD_DIR/${d.trigger}.md", d.fileText)
                        if (r is Load.Ready) reload() else error = (r as? Load.Failed)?.message ?: "Connect a computer first."
                        adding = null
                    }
                }),
            )
        }, layout)
    }
    SError(error)
}

// MARK: - CLI tools

/**
 * Desktop CatalogCliTools: the coding CLIs from `GET /api/v1/cli-tools/catalog` on the computer. Installed ones under
 * Your CLI tools (with gizzi, which ships with Allternit), the rest under Coding agents with Install
 * (`POST /api/v1/cli-tools/:id/install`). Sign-in happens on Connections.
 */
@Composable
internal fun CatalogCliToolsTab(host: SettingsHost, query: String, layout: LibraryLayout) {
    val scope = rememberCoroutineScope()
    val q = query.trim()
    val (load, reload) = rememberLoad("catalogCliTools") { runtimeLoad(host, "GET", "/api/v1/cli-tools/catalog") }
    var installing by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LoadView(load, reload, "load CLI tools") { body ->
        val tools = body.listUnder("tools", "items").filter { q.isEmpty() || "${it.str("name")} ${it.str("vendor")}".contains(q, ignoreCase = true) }
        val (installed, rest) = tools.partition { it.bool("installed") == true }
        SLabel("Your CLI tools")
        val gizzi = CatalogItem("cli_gizzi", "gizzi", "Allternit's terminal. Built in; on another computer: npm install -g @allternit/gizzi-code", DesignR.drawable.ph_terminal_window)
        val mine = installed.mapNotNull { t ->
            val id = t.str("id") ?: return@mapNotNull null
            val signIn = t.str("signIn")
            val state = when {
                t.bool("authenticated") == true -> "Signed in"
                signIn == "none" -> "Ready"
                else -> "Sign in on Connections"
            }
            CatalogItem("cli_$id", t.str("name") ?: id, listOfNotNull(t.str("vendor")?.let { "By $it" }, state).joinToString(" · "), DesignR.drawable.ph_terminal_window)
        }
        CatalogItems((if (q.isEmpty() || "gizzi".contains(q, ignoreCase = true)) listOf(gizzi) else emptyList()) + mine, layout)
        SLabel("Coding agents")
        if (rest.isEmpty()) SNote(if (q.isEmpty()) "Every coding CLI Allternit supports is installed." else "No coding agents match \"$q\".")
        else CatalogItems(rest.mapNotNull { t ->
            val id = t.str("id") ?: return@mapNotNull null
            val name = t.str("name") ?: id
            val canInstall = t["install"] is JsonObject
            CatalogItem(
                key = "cli_$id", title = name, detail = t.str("vendor")?.let { "By $it" }, icon = DesignR.drawable.ph_terminal_window,
                busy = installing == id, action = if (canInstall) "Install" else null,
                onAction = {
                    installing = id
                    error = null
                    message = null
                    scope.launch {
                        val r = runtimeLoad(host, "POST", "/api/v1/cli-tools/${LibraryNet.escape(id)}/install", "{}")
                        if (r is Load.Ready) { message = "$name is installing on your computer. Sign in on Connections when it's done."; reload() }
                        else error = (r as? Load.Failed)?.message ?: "Connect a computer first."
                        installing = null
                    }
                },
            )
        }, layout)
    }
    message?.let { SNote(it) }
    SError(error)
}

// MARK: - Webhooks

/**
 * Desktop CatalogWebhooks: your webhooks (`GET webhook-triggers`), one switch each (`PATCH webhook-triggers/:id`
 * `{active}`, as Desktop's Customize list does); a tap opens the webhook's page (deliveries, delete).
 */
@Composable
internal fun CatalogWebhooksTab(query: String, layout: LibraryLayout, onOpen: (JsonObject) -> Unit, onNew: () -> Unit) {
    val scope = rememberCoroutineScope()
    val q = query.trim()
    val (load, reload) = rememberLoad("catalogWebhooks") { Net.get("webhook-triggers").toLoad("load webhooks") }
    var overrides by remember { mutableStateOf<Map<String, Boolean>>(emptyMap()) }
    var busy by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    SLabel("Your webhooks")
    LoadView(load, reload, "load webhooks") { body ->
        val all = body.listUnder("triggers", "webhooks", "items")
        val shown = all.filter { q.isEmpty() || (it.str("name") ?: it.str("id") ?: "").contains(q, ignoreCase = true) }
        if (all.isEmpty()) SNote("No webhooks yet.", art = com.allternit.core.design.EmptyArtKind.Bell)
        else if (shown.isEmpty()) SNote("No webhooks match \"$q\".")
        else CatalogItems(shown.mapNotNull { t ->
            val id = t.str("id") ?: return@mapNotNull null
            val on = overrides[id] ?: t.bool("active") ?: true
            CatalogItem(
                key = "webhook_$id", title = t.str("name") ?: id, detail = "/webhooks/inbound/$id", icon = DesignR.drawable.ph_webhooks_logo,
                checked = on, busy = busy == id,
                onToggle = { v ->
                    overrides = overrides + (id to v)
                    busy = id
                    error = null
                    scope.launch {
                        val r = Net.send("PATCH", "webhook-triggers/${LibraryNet.escape(id)}", buildJsonObject { put("active", v) })
                        if (r !is ApiResult.Ok) { overrides = overrides + (id to !v); error = r.friendly("change the webhook") }
                        busy = null
                    }
                },
                onOpen = { onOpen(t) },
            )
        }, layout)
    }
    SError(error)
    CCard(Modifier.padding(top = 4.dp)) { SRow("New webhook", "catalog_webhook_new", icon = DesignR.drawable.ph_plus, onClick = onNew) }
}

// MARK: - More

/** Sources and Publish (Desktop keeps them behind More so its tab row never wraps). */
@Composable
internal fun CatalogMoreTab(layout: LibraryLayout, onOpen: (String) -> Unit) {
    CatalogItems(listOf(
        CatalogItem("more_sources", "Sources", "Where your skills and plugins come from.", DesignR.drawable.ph_stack, onOpen = { onOpen("sources") }),
        CatalogItem("more_publish", "Publish", "Package, check and submit what you built.", DesignR.drawable.ph_arrow_square_out, onOpen = { onOpen("publish") }),
    ), layout)
}

// MARK: - File editor

/** Edits one text file on the computer (a skill's SKILL.md, a plugin's config.json, a command file) through the runtime's file routes. */
@Composable
internal fun CatalogFileEditor(host: SettingsHost, path: String, onBack: () -> Unit) {
    val scope = rememberCoroutineScope()
    var text by remember(path) { mutableStateOf<String?>(null) }
    var missing by remember(path) { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(path) {
        when (val r = runtimeLoad(host, "GET", "/api/v1/files/read?path=${LibraryNet.escape(path)}")) {
            is Load.Ready -> text = r.value.obj.str("content") ?: ""
            Load.NoComputer -> error = "Connect a computer to edit this file."
            else -> { missing = true; text = "" }
        }
    }
    SPage(path.substringAfterLast('/'), tag = "catalogFileEditor", onBack = onBack) {
        SNote(if (missing) "$path doesn't exist yet. Save makes it." else path)
        val current = text
        if (current != null) {
            SField("Contents", current, "catalogFileEditor_text", { text = it; message = null }, singleLine = false)
            Row(Modifier.padding(top = 8.dp)) {
                SButton(if (saving) "Saving..." else "Save", "catalogFileEditor_save", enabled = !saving) {
                    saving = true
                    error = null
                    scope.launch {
                        val r = writeFile(host, path, text ?: "")
                        if (r is Load.Ready) { message = "Saved."; missing = false } else error = (r as? Load.Failed)?.message ?: "Connect a computer first."
                        saving = false
                    }
                }
            }
        }
        message?.let { SNote(it) }
        SError(error)
    }
}
