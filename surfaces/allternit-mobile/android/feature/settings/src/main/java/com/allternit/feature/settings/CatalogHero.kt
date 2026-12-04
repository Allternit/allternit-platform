package com.allternit.feature.settings

import android.content.Context
import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.AppLogo
import com.allternit.core.design.LockupSweep
import com.allternit.core.design.MatrixLogo
import com.allternit.core.design.PixelCoral
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonElement

/*
 * Catalog hero, Desktop parity (allternit-ai src/views/catalog/CatalogHero.tsx, Eoj R57/R62 12-03): a white card with a
 * neutral-fill frame that shows one FEATURED item of the tab in its real moment (a small Compose scene of the item being
 * used), then the lockup, headline and line, then the featured item (logo, name, one line, Open, previous / next, "n / N").
 * The featured item turns about every 7 s. A touch holds it while the finger is down; Reduce motion (app or system) and
 * TalkBack stop the turning, and every scene shows its last frame. Every scene uses real data: the Catalog's own entries
 * (connectors, MCP apps with a screen, skills), Desktop's webhook sources and directory MCP servers word for word, the
 * Office and Chrome plugins, DIRECTORY_COMMANDS and the computer's coding-CLI catalog.
 */

private const val ROTATE_MS = 7000L
private const val SCENE_MS = 6500L
private const val DONE = 1_000_000_000L

/** One featured item. [onOpen] null hides Open (the item has no page on the phone). */
internal class Featured(
    val key: String,
    val tag: String,
    val name: String,
    val blurb: String,
    val logo: @Composable () -> Unit,
    val onOpen: (() -> Unit)?,
    val scene: @Composable (Long) -> Unit,
)

// MARK: - Real data the phone does not load (Desktop constants, word for word)

private class HeroWebhook(val id: String, val name: String, val blurb: String, val eventId: String, val eventLabel: String, val prompt: String)

/** Desktop WEBHOOK_SOURCES (lib/webhooks/webhook-sources.ts): GitHub, Stripe, Linear, Shopify with their first default event. */
private val HERO_WEBHOOKS = listOf(
    HeroWebhook("github", "GitHub", "Start a bot when a pull request opens, an issue is filed or a push lands.", "pull_request.opened", "Pull request opened",
        "Read the event. For a new pull request, review the change and list problems most severe first. For a new issue, label it and suggest who should take it."),
    HeroWebhook("stripe", "Stripe", "Start a bot when a payment succeeds, an invoice fails or a subscription changes.", "checkout.session.completed", "Checkout completed",
        "Read the event. For a completed checkout, write a short thank-you draft for me to send. For a failed payment, tell me who it is and what to do next. Never contact the customer yourself."),
    HeroWebhook("linear", "Linear", "Start a bot when an issue is created, moves state or gets a comment.", "Issue.create", "Issue created",
        "Read the new issue. Check it has steps to reproduce and a clear owner; if not, draft a comment asking for what is missing."),
    HeroWebhook("shopify", "Shopify", "Start a bot when an order is placed, paid or refunded.", "orders/create", "Order created",
        "Read the order. Flag anything unusual (large amount, new country, rush shipping) and draft a packing note."),
)

private class HeroMcp(val key: String, val name: String, val description: String, val command: String)

/** Desktop DIRECTORY_MCPS (views/customize/section-directory.ts): the two servers the Connectors hero shows. */
private val HERO_MCPS = listOf(
    HeroMcp("playwright", "Playwright", "Drive a real browser: open pages, click, type, fill forms and read the page through its accessibility tree.", "$ npx -y @playwright/mcp@0.0.84"),
    HeroMcp("context7", "Context7", "Current documentation and code examples for thousands of libraries, pulled into the chat so answers match the version you use.", "→ https://mcp.context7.com/mcp"),
)

/** Desktop PLUGINS (CatalogHero.tsx). */
private val HERO_PLUGINS = listOf(
    Triple("allternit-office-word", "Allternit for Word", "Draft, edit and redline documents right in Word."),
    Triple("allternit-office-excel", "Allternit for Excel", "Formulas, charts and tables, filled in for you."),
    Triple("allternit-office-powerpoint", "Allternit for PowerPoint", "Build slides and whole decks from a request."),
    Triple("allternit-chrome", "Allternit for Chrome", "Summarize pages and research across tabs."),
)

private val PREFER_CONNECTORS = listOf("google_calendar", "gmail", "notion", "linear", "slack", "github")
private val PREFER_APPS = listOf("google_calendar", "linear", "gmail", "notion", "slack", "github")
private val SKILL_ORDER = listOf("docx", "powerpoint", "mobile-app-design", "agent-orchestrator", "codebase-to-course", "steer-parallel-agent")

private fun norm(id: String) = id.removePrefix("mcp:").replace('-', '_').lowercase()
private fun rank(id: String, prefer: List<String>): Int = prefer.indexOf(norm(id)).let { if (it < 0) 99 else it }
private fun firstSentence(s: String): String = s.trim().let { t -> Regex("^(.+?[.!?])(\\s|$)").find(t)?.groupValues?.get(1) ?: t }

// MARK: - Plugin art (item D)

/** Word, Excel and PowerPoint use the app's Office / artifact-kind icons (Docs, Sheets, Slides); null for anything else. */
internal fun pluginOfficeIcon(id: String): Int? {
    val k = id.lowercase().substringAfterLast('/')
    if (!(k.contains("allternit") || k.contains("office"))) return null
    return when {
        k.contains("powerpoint") -> DesignR.drawable.deck_slides
        k.contains("excel") -> DesignR.drawable.deck_sheets
        k.contains("word") -> DesignR.drawable.deck_docs
        else -> null
    }
}

/** Allternit for Chrome is the Allternit Computer Agent (the extension id `allternit-agent`). */
internal fun isComputerAgentPlugin(id: String): Boolean {
    val k = id.lowercase().substringAfterLast('/')
    return k == "allternit-chrome" || k == "allternit-agent" || k == "allternit-for-chrome"
}

internal fun hasPluginArt(id: String): Boolean = pluginOfficeIcon(id) != null || isComputerAgentPlugin(id)

/** Desktop PluginArt: the Office tile for Word / Excel / PowerPoint, the matrix mark (Computer Agent) for Chrome. Never emoji. */
@Composable
internal fun PluginArt(id: String, size: Dp) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(size * 0.25f)
    val office = pluginOfficeIcon(id)
    Box(Modifier.size(size).clip(shape).background(c.bgPanel).border(1.dp, c.borderSubtle, shape), contentAlignment = Alignment.Center) {
        if (office != null) Icon(painterResource(office), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(size * 0.6f))
        else MatrixLogo(size = size * 0.72f, ink = c.textPrimary)
    }
}

// MARK: - Featured items per tab

private fun featuredConnectors(entries: List<CatEntry>, onOpen: (CatEntry) -> Unit): List<Featured> {
    val signIn = entries.filter { !it.isSkill && !it.blurb.isNullOrBlank() }.sortedBy { rank(it.connectorId, PREFER_CONNECTORS) }.take(4).map { e ->
        val blurb = e.blurb.orEmpty()
        Featured("c-${e.id}", "Connector", e.name, firstSentence(blurb), { AppLogo(e.name, id = e.connectorId, url = e.iconUrl, size = 36.dp) }, { onOpen(e) }) { t ->
            ConnectorAnswerScene(e, t)
        }
    }
    return signIn + featuredMcps()
}

private fun featuredMcps(): List<Featured> = HERO_MCPS.map { m ->
    Featured("m-${m.key}", "Runs on your computer", m.name, firstSentence(m.description), { AppLogo(m.name, id = m.key, size = 36.dp) }, null) { t -> McpServerScene(m, t) }
}

private fun featuredMcpApps(entries: List<CatEntry>, onOpen: (CatEntry) -> Unit): List<Featured> =
    entries.filter { !it.isSkill && it.screenPack != null }.sortedBy { rank(it.connectorId, PREFER_APPS) }.take(6).map { e ->
        Featured("a-${e.id}", "MCP app", e.name, firstSentence(e.blurb.orEmpty().ifBlank { "Opens its own screen in the chat." }),
            { AppLogo(e.name, id = e.connectorId, url = e.iconUrl, size = 36.dp) }, { onOpen(e) }) { t -> McpAppScene(e, t) }
    }

private fun featuredSkills(entries: List<CatEntry>, onOpen: (CatEntry) -> Unit): List<Featured> {
    fun order(e: CatEntry): Int = SKILL_ORDER.indexOfFirst { e.id.lowercase().endsWith(it) }.let { if (it < 0) 99 else it }
    return entries.filter { it.isSkill && !it.id.contains("clone-website") && !it.blurb.isNullOrBlank() }
        .sortedWith(compareBy<CatEntry> { order(it) }.thenByDescending { it.popularity }).take(6).map { e ->
            Featured("s-${e.id}", "Skill", e.name, firstSentence(e.blurb.orEmpty()), { MonoTile("MD", ink = true) }, { onOpen(e) }) { t -> SkillScene(e, t) }
        }
}

private fun featuredPlugins(onOpenPlugins: () -> Unit): List<Featured> = HERO_PLUGINS.map { (id, name, blurb) ->
    Featured("p-$id", "Plugin", name, blurb, { PluginArt(id, 36.dp) }, onOpenPlugins) { t -> PluginScene(id, t) }
}

private fun featuredWebhooks(): List<Featured> = HERO_WEBHOOKS.map { w ->
    Featured("w-${w.id}", "Webhook", w.name, w.blurb, { AppLogo(w.name, id = w.id, size = 36.dp) }, null) { t -> WebhookScene(w, t) }
}

private fun featuredCommands(): List<Featured> = listOf("plan", "fix", "commit", "pr", "test").mapNotNull { k -> DIRECTORY_COMMANDS.firstOrNull { it.trigger == k } }.map { d ->
    Featured("x-${d.trigger}", "Command", "/${d.trigger}", d.description, { MonoTile("/", ink = false) }, null) { t -> CommandScene(d, t) }
}

private class HeroCli(val id: String, val name: String, val vendor: String, val signIn: String?)

private fun featuredCli(tools: List<HeroCli>): List<Featured> =
    tools.ifEmpty { listOf(HeroCli("codex", "Codex", "OpenAI", "subscription")) }.take(6).map { x ->
        Featured("l-${x.id}", "CLI tool", x.name, "${x.name} by ${x.vendor}, a coding agent you can pick as the brain for any chat.", { MonoTile(">_", ink = true) }, null) { t -> CliScene(x, t) }
    }

// MARK: - The hero

/**
 * The featured hero for every tab but More (which keeps [CatalogTabHero]). [entries] is the Catalog list the page already
 * loads; until it is ready the frame shows the tab's mark.
 */
@Composable
internal fun CatalogFeaturedHero(host: SettingsHost, tab: Int, entries: Load<List<CatEntry>>, onOpenEntry: (CatEntry) -> Unit, onOpenPlugins: () -> Unit) {
    val c = AllternitTheme.colors
    val copy = heroCopy(tab)
    val reduced = rememberReduceMotion()
    val context = LocalContext.current
    val talkBack = remember { (context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true }
    val wantsCli = tab == CATALOG_TAB_CLI || tab == CATALOG_TAB_ALL
    val (cliLoad, _) = rememberLoad("catalogHeroCli_$wantsCli") {
        if (wantsCli && host.account != null) runtimeLoad(host, "GET", "/api/v1/cli-tools/catalog") else Load.Ready<JsonElement?>(null)
    }
    val cli = ((cliLoad as? Load.Ready)?.value as? JsonElement).listUnder("tools", "items").filter { it.bool("custom") != true }.mapNotNull { t ->
        val id = t.str("id") ?: return@mapNotNull null
        HeroCli(id, t.str("name") ?: id, t.str("vendor") ?: "its maker", t.str("signIn"))
    }
    val list = (entries as? Load.Ready)?.value ?: emptyList()
    val items = remember(tab, list, cli) {
        when (tab) {
            CATALOG_TAB_CONNECTORS -> featuredConnectors(list, onOpenEntry)
            CATALOG_TAB_MCP -> featuredMcpApps(list, onOpenEntry)
            CATALOG_TAB_SKILLS -> featuredSkills(list, onOpenEntry)
            CATALOG_TAB_PLUGINS -> featuredPlugins(onOpenPlugins)
            CATALOG_TAB_COMMANDS -> featuredCommands()
            CATALOG_TAB_CLI -> featuredCli(cli)
            CATALOG_TAB_WEBHOOKS -> featuredWebhooks()
            else -> listOfNotNull(
                featuredConnectors(list, onOpenEntry).firstOrNull(), featuredMcpApps(list, onOpenEntry).firstOrNull(), featuredWebhooks().firstOrNull(),
                featuredSkills(list, onOpenEntry).firstOrNull(), featuredPlugins(onOpenPlugins).firstOrNull(), featuredCommands().firstOrNull(), featuredCli(cli).firstOrNull(),
            )
        }
    }
    var idx by remember(tab) { mutableIntStateOf(0) }
    var held by remember { mutableStateOf(false) }
    val n = items.size
    val at = if (n > 0) ((idx % n) + n) % n else 0
    val cur = items.getOrNull(at)
    LaunchedEffect(tab, at, held, reduced, talkBack, n) {
        if (reduced || held || talkBack || n < 2) return@LaunchedEffect
        delay(ROTATE_MS)
        idx = at + 1
    }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(18.dp))
            // A finger on the hero holds the featured item; lifting it starts a fresh 7 s.
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val e = awaitPointerEvent(PointerEventPass.Initial)
                        held = e.changes.any { it.pressed }
                    }
                }
            }
            .padding(12.dp).testTag("catalogHero_$tab"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (cur == null) CatalogTabMark(tab, reduced)
        else Box(
            Modifier.fillMaxWidth().height(220.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral)
                .semantics { contentDescription = "${cur.name} in use" }.testTag("catalogHeroScene"),
        ) { key(cur.key) { HeroScene(cur, reduced) } }
        Column(Modifier.padding(horizontal = 4.dp, vertical = 2.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            LockupSweep(copy.suffix, height = 12.dp, reduced = reduced)
            Text(copy.title, color = c.textPrimary, fontSize = 22.sp, lineHeight = 26.sp, fontWeight = FontWeight.Medium)
            Text(copy.line, color = c.textSecondary, fontSize = 15.sp, lineHeight = 21.sp)
            if (cur != null) {
                Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(1.dp).background(c.borderSubtle))
                key(cur.key) {
                    Row(Modifier.padding(top = 6.dp).semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        cur.logo()
                        Column(Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(cur.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                                if (tab == CATALOG_TAB_ALL) Text(cur.tag, color = c.textTertiary, fontSize = 11.5.sp, maxLines = 1, modifier = Modifier.padding(start = 8.dp))
                            }
                            Text(cur.blurb, color = c.textSecondary, fontSize = 13.sp, lineHeight = 19.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.heightIn(min = 38.dp))
                        }
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    cur.onOpen?.let { open ->
                        Box(
                            Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = "Open ${cur.name}") { open() }.testTag("catalogHeroOpen"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text("Open", color = c.bgPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                                modifier = Modifier.clip(CircleShape).background(c.textPrimary).padding(horizontal = 16.dp, vertical = 8.dp))
                        }
                    }
                    Spacer(Modifier.weight(1f))
                    if (n > 1) {
                        HeroArrow(DesignR.drawable.ph_caret_left, "Previous featured", "catalogHeroPrev") { idx = at - 1 }
                        HeroArrow(DesignR.drawable.ph_caret_right, "Next featured", "catalogHeroNext") { idx = at + 1 }
                        Text("${at + 1} / $n", color = c.textTertiary, fontSize = 12.sp,
                            modifier = Modifier.semantics { contentDescription = "Featured ${at + 1} of $n" })
                    }
                }
            }
        }
    }
}

@Composable
private fun HeroArrow(icon: Int, label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.size(48.dp).clickable(role = Role.Button) { onClick() }.semantics { contentDescription = label }.testTag(tag),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(32.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            Icon(painterResource(icon), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
        }
    }
}

/** Milliseconds since the scene appeared (stops at 6.5 s); with Reduce motion the scene starts at its end. */
@Composable
private fun HeroScene(f: Featured, reduced: Boolean) {
    var t by remember(f.key, reduced) { mutableLongStateOf(if (reduced) DONE else 0L) }
    LaunchedEffect(f.key, reduced) {
        if (reduced) return@LaunchedEffect
        val t0 = withFrameMillis { it }
        while (t < SCENE_MS) t = withFrameMillis { it } - t0
    }
    val a by animateFloatAsState(if (reduced || t > 0) 1f else 0f, tween(250), label = "sceneIn")
    Box(Modifier.fillMaxSize().alpha(a).padding(14.dp)) { f.scene(t) }
}

// MARK: - Scene parts

private fun typedLen(s: String, t: Long, start: Long, cps: Int): Int = (((t - start) * cps) / 1000).toInt().coerceIn(0, s.length)
private fun typed(s: String, t: Long, start: Long, cps: Int = 38): String = s.take(typedLen(s, t, start, cps))
private fun typeEnd(s: String, start: Long, cps: Int = 38): Long = start + s.length * 1000L / cps
private fun clipText(s: String, n: Int): String = if (s.length > n) s.take(n - 1).trimEnd() + "…" else s
private fun wrapLines(s: String, w: Int, max: Int): List<String> {
    val out = mutableListOf<String>()
    var line = ""
    for (word in s.split(' ').filter { it.isNotEmpty() }) {
        if (line.isEmpty()) line = word
        else if (line.length + 1 + word.length <= w) line += " $word"
        else { out += line; line = word; if (out.size == max) break }
    }
    if (out.size < max && line.isNotEmpty()) out += line
    if (out.size == max && out.joinToString(" ").length < s.length) out[max - 1] = clipText(out[max - 1] + " …", w)
    return out
}

/** Typed text that keeps its final width: the rest is drawn transparent. */
@Composable
private fun TypedText(s: String, t: Long, start: Long, cps: Int = 38, color: Color, size: Float = 13f, mono: Boolean = false, weight: FontWeight = FontWeight.Normal, maxLines: Int = 3) {
    val n = typedLen(s, t, start, cps)
    Text(
        buildAnnotatedString { append(s.take(n)); withStyle(SpanStyle(color = Color.Transparent)) { append(s.drop(n)) } },
        color = color, fontSize = size.sp, lineHeight = (size + 4f).sp, fontWeight = weight, maxLines = maxLines, overflow = TextOverflow.Clip,
        fontFamily = if (mono) FontFamily.Monospace else null,
    )
}

@Composable
private fun Show(on: Boolean, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val a by animateFloatAsState(if (on) 1f else 0f, tween(250), label = "show")
    Box(modifier.alpha(a)) { content() }
}

@Composable
private fun Mono(s: String, color: Color, modifier: Modifier = Modifier, weight: FontWeight = FontWeight.Normal) =
    Text(s, color = color, fontSize = 11.sp, lineHeight = 14.sp, fontFamily = FontFamily.Monospace, fontWeight = weight, maxLines = 1, overflow = TextOverflow.Clip, modifier = modifier)

@Composable
private fun MonoTile(text: String, ink: Boolean) {
    val c = AllternitTheme.colors
    Box(Modifier.size(36.dp).clip(RoundedCornerShape(9.dp)).background(if (ink) c.textPrimary else c.fillNeutral), contentAlignment = Alignment.Center) {
        Text(text, color = if (ink) c.bgPrimary else c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, fontFamily = FontFamily.Monospace)
    }
}

@Composable
private fun Win(title: String, modifier: Modifier = Modifier, dark: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(10.dp)
    val ink = if (dark) c.bgPrimary else c.textSecondary
    Column(modifier.fillMaxWidth().clip(shape).background(if (dark) c.textPrimary else c.bgPrimary).border(1.dp, c.borderSubtle, shape)) {
        Row(Modifier.fillMaxWidth().height(22.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            repeat(3) { Box(Modifier.size(6.dp).clip(CircleShape).background(ink.copy(alpha = 0.35f))) }
            Spacer(Modifier.width(4.dp))
            Text(title, color = ink, fontSize = 10.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        content()
    }
}

@Composable
private fun DonePill(text: String, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Row(
        modifier.clip(CircleShape).background(c.bgPrimary).border(1.dp, c.borderStrong, CircleShape).padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_check), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(11.dp))
        Text(text, color = c.textPrimary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun Bar(w: Float, strong: Boolean = false) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth(w).height(7.dp).clip(CircleShape).background(if (strong) c.textPrimary else c.textSecondary.copy(alpha = 0.45f)))
}

@Composable
private fun CoralDot(size: Dp = 7.dp) = Box(Modifier.size(size).clip(RoundedCornerShape(2.dp)).background(PixelCoral))

/** The user's message, top right, typed out. */
@Composable
private fun UserBubble(text: String, t: Long, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    Box(modifier.widthIn(max = 280.dp).clip(RoundedCornerShape(16.dp, 16.dp, 4.dp, 16.dp)).background(c.bgPrimary).padding(horizontal = 12.dp, vertical = 8.dp)) {
        TypedText(text, t, 250, color = c.textPrimary, maxLines = 2)
    }
}

// MARK: - Scenes

/** Connectors: a question, then Gizzi answers using the app. */
@Composable
private fun ConnectorAnswerScene(e: CatEntry, t: Long) {
    val c = AllternitTheme.colors
    val prompt = "What can you do with ${e.name}?"
    val at = typeEnd(prompt, 250) + 300
    val lines = wrapLines(e.blurb.orEmpty().trim().trimEnd('.'), 40, 3)
    Box(Modifier.fillMaxSize()) {
        UserBubble(prompt, t, Modifier.align(Alignment.TopEnd))
        Show(t > at, Modifier.align(Alignment.BottomCenter).fillMaxWidth()) {
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    AppLogo(e.name, id = e.connectorId, url = e.iconUrl, size = 18.dp)
                    Text("Gizzi is using ${e.name}", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Spacer(Modifier.height(6.dp))
                lines.forEachIndexed { i, l -> Show(t > at + 400 + i * 350) { Text(l, color = c.textPrimary, fontSize = 12.5.sp, lineHeight = 17.sp, maxLines = 1) } }
            }
        }
    }
}

/** MCP apps: asked for in a chat, the app opens as its own card in the conversation. */
@Composable
private fun McpAppScene(e: CatEntry, t: Long) {
    val c = AllternitTheme.colors
    val prompt = "Open ${e.name} here"
    val at = typeEnd(prompt, 250) + 250
    val lines = wrapLines(e.blurb.orEmpty().trim().trimEnd('.'), 40, 2)
    Box(Modifier.fillMaxSize()) {
        UserBubble(prompt, t, Modifier.align(Alignment.TopEnd))
        Show(t > at, Modifier.align(Alignment.BottomCenter).fillMaxWidth()) {
            val shape = RoundedCornerShape(12.dp)
            Column(Modifier.fillMaxWidth().clip(shape).background(c.bgPrimary).border(1.dp, c.borderSubtle, shape)) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    AppLogo(e.name, id = e.connectorId, url = e.iconUrl, size = 20.dp)
                    Text(e.name, color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                    Text("MCP app", color = c.textTertiary, fontSize = 10.5.sp)
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
                Column(Modifier.fillMaxWidth().background(c.fillNeutral.copy(alpha = 0.5f)).padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    lines.forEachIndexed { i, l -> Show(t > at + 350 + i * 300) { Text(l, color = c.textPrimary, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1) } }
                    Show(t > at + 1200) { Text("Opens in this chat", color = c.textTertiary, fontSize = 11.sp) }
                }
            }
        }
    }
}

/** A tools-only server that runs on your computer: its start command, then what Gizzi can do with it. */
@Composable
private fun McpServerScene(m: HeroMcp, t: Long) {
    val c = AllternitTheme.colors
    val parts = m.description.trimEnd('.').split(Regex(":\\s+"), limit = 2)
    val can = if (parts.size == 2) listOf(parts[0]) + wrapLines(parts[1], 40, 2) else wrapLines(m.description, 40, 3)
    val startAt = typeEnd(m.command, 300, 46) + 250
    Win("Terminal", Modifier.padding(top = 6.dp), dark = true) {
        Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 14.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
            TypedText(clipText(m.command, 52), t, 300, cps = 46, color = c.bgPrimary, size = 11f, mono = true, maxLines = 1)
            Show(t > startAt) { Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) { CoralDot(); Mono("${m.name} started", c.bgPrimary) } }
            Show(t > startAt + 500) { Mono("Gizzi can now:", c.bgPrimary.copy(alpha = 0.6f)) }
            can.forEachIndexed { i, l -> Show(t > startAt + 900 + i * 450) { Mono("  · $l", c.bgPrimary) } }
        }
    }
}

/** Webhooks: the app's event arrives, the bot starts, and it asks before it acts. */
@Composable
private fun WebhookScene(w: HeroWebhook, t: Long) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
        Show(t > 200) {
            Row(Modifier.fillMaxWidth().clip(shape).background(c.bgPrimary).border(1.dp, c.borderSubtle, shape).padding(horizontal = 10.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                AppLogo(w.name, id = w.id, size = 30.dp)
                Column(Modifier.weight(1f)) {
                    Text(w.eventLabel, color = c.textPrimary, fontSize = 12.5.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text("${w.name} · ${w.eventId}", color = c.textTertiary, fontSize = 10.5.sp, fontFamily = FontFamily.Monospace, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        Show(t > 1500, Modifier.padding(start = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.clip(CircleShape).background(c.textPrimary).padding(horizontal = 8.dp, vertical = 5.dp)) { CoralDot(6.dp) }
                Text("Bot started", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }
        Show(t > 2800) {
            Column(Modifier.fillMaxWidth().clip(shape).background(c.bgPrimary).border(1.dp, c.borderSubtle, shape).padding(horizontal = 10.dp, vertical = 8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    Icon(painterResource(DesignR.drawable.ph_check), contentDescription = null, tint = c.textPrimary, modifier = Modifier.size(12.dp))
                    Text("Asks before it acts", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                }
                Text(clipText(w.prompt, 120), color = c.textSecondary, fontSize = 11.sp, lineHeight = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
                Row(Modifier.padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Approve", color = c.bgPrimary, fontSize = 10.5.sp, fontWeight = FontWeight.Medium, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.textPrimary).padding(horizontal = 10.dp, vertical = 4.dp))
                    Text("Skip", color = c.textPrimary, fontSize = 10.5.sp, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 4.dp))
                }
            }
        }
    }
}

/** Skills: the SKILL.md front matter typed line by line, then "Skill ready". */
@Composable
private fun SkillScene(e: CatEntry, t: Long) {
    val c = AllternitTheme.colors
    val slug = e.id.substringAfterLast(':').substringAfterLast('/')
    val lines = listOf("---", "name: $slug") + wrapLines("description: ${e.blurb.orEmpty().trim().removeSuffix("…")}", 44, 3) + "---"
    val cps = 52
    var at = 300L
    val starts = lines.map { l -> val s = at; at = typeEnd(l, at, cps) + 120; s }
    Box(Modifier.fillMaxSize()) {
        Win("SKILL.md", Modifier.padding(top = 6.dp)) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                lines.forEachIndexed { i, l ->
                    TypedText(l, t, starts[i], cps = cps, color = if (i > 1 && i < lines.size - 1) c.textSecondary else c.textPrimary, size = 11f, mono = true,
                        weight = if (i == 1) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1)
                }
            }
        }
        Show(t > at, Modifier.align(Alignment.BottomEnd)) { DonePill("Skill ready") }
    }
}

/** Plugins: Allternit at work inside Word, Excel, PowerPoint or the browser. */
@Composable
private fun PluginScene(id: String, t: Long) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxSize()) {
        when {
            id.contains("excel") -> {
                val f = "=SUM(C2:C4)"
                val done = typeEnd(f, 700, 14) + 300
                Win("Budget.xlsx") {
                    Row(Modifier.fillMaxWidth().height(24.dp).background(c.fillNeutral).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Mono("C5", c.textPrimary, weight = FontWeight.SemiBold); Mono("fx", c.textTertiary); Mono(typed(f, t, 700, 14), c.textPrimary)
                    }
                    val rows = listOf(listOf("", "A", "B", "C"), listOf("2", "Q1", "120", "30"), listOf("3", "Q2", "140", "35"), listOf("4", "Q3", "165", "41"), listOf("5", "Total", "", if (t > done) "106" else ""))
                    rows.forEachIndexed { r, cells ->
                        Row(Modifier.fillMaxWidth().height(22.dp)) {
                            cells.forEachIndexed { k, v ->
                                val head = r == 0 || k == 0
                                val total = r == 4 && k == 3
                                Box(
                                    Modifier.weight(if (k == 0) 0.5f else 1f).fillMaxSize().background(if (head) c.fillNeutral else c.bgPrimary)
                                        .border(if (total) 1.dp else 0.5.dp, if (total) PixelCoral else c.borderSubtle).padding(horizontal = 6.dp),
                                    contentAlignment = if (head) Alignment.Center else Alignment.CenterStart,
                                ) { Text(v, color = if (head || (r == 4 && k == 1)) c.textTertiary else c.textPrimary, fontSize = if (head) 10.sp else 11.sp, fontWeight = if (total) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1) }
                            }
                        }
                    }
                }
                Show(t > done + 200, Modifier.align(Alignment.BottomEnd)) { DonePill("Edited by Allternit") }
            }
            id.contains("powerpoint") -> {
                val title = "Q3 results"
                Win("Quarterly review.pptx", Modifier.fillMaxSize()) {
                    Row(Modifier.padding(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Column(Modifier.width(44.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            repeat(3) { i -> Box(Modifier.fillMaxWidth().height(26.dp).clip(RoundedCornerShape(4.dp)).background(if (i == 1) c.fillNeutral else c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(4.dp))) }
                        }
                        Column(Modifier.weight(1f).heightIn(min = 120.dp).clip(RoundedCornerShape(6.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(6.dp)).padding(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(typed(title, t, 500, 12), color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
                                if (t < 1500) CoralDot()
                            }
                            listOf(0.8f, 0.64f, 0.72f).forEachIndexed { i, w ->
                                Show(t > 1700 + i * 450) { Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) { Box(Modifier.size(5.dp).clip(CircleShape).background(PixelCoral)); Bar(w) } }
                            }
                        }
                    }
                }
                Show(t > 3300, Modifier.align(Alignment.BottomEnd)) { DonePill("Edited by Allternit") }
            }
            isComputerAgentPlugin(id) -> {
                Win("Browser", Modifier.fillMaxSize()) {
                    Row(Modifier.fillMaxWidth().height(26.dp).background(c.fillNeutral).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.fillMaxWidth().height(14.dp).clip(CircleShape).background(c.bgPrimary))
                    }
                    Row(Modifier.padding(10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(9.dp)) {
                            Bar(0.6f, strong = true); listOf(1f, 0.92f, 0.96f, 0.84f, 0.9f).forEach { Bar(it) }
                        }
                        Show(t > 1500, Modifier.width(128.dp)) {
                            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.bgPrimary).border(1.dp, c.borderStrong, RoundedCornerShape(8.dp)).padding(8.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) { CoralDot(); Text("Summary", color = c.textPrimary, fontSize = 10.5.sp, fontWeight = FontWeight.Medium) }
                                listOf(1f, 0.88f, 0.7f).forEachIndexed { i, w -> Show(t > 2000 + i * 450) { Bar(w, strong = i == 0) } }
                            }
                        }
                    }
                }
                Show(t > 3500, Modifier.align(Alignment.BottomEnd)) { DonePill("Page summarized") }
            }
            else -> {
                val line = "Revenue grew 12% on the quarter."
                val end = typeEnd(line, 900, 22)
                Win("Quarterly report.docx", Modifier.fillMaxSize()) {
                    Row(Modifier.fillMaxWidth().height(20.dp).background(c.fillNeutral).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf(14, 10, 12, 8).forEach { w -> Box(Modifier.width(w.dp).height(5.dp).clip(CircleShape).background(c.textSecondary.copy(alpha = 0.5f))) }
                    }
                    Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Box(Modifier.fillMaxWidth(0.46f).height(10.dp).clip(CircleShape).background(c.textPrimary))
                        Bar(0.88f)
                        Box(Modifier.height(16.dp), contentAlignment = Alignment.CenterStart) {
                            if (t > 800) Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(typed(line, t, 900, 22), color = c.textPrimary, fontSize = 12.sp, maxLines = 1)
                                if (t < end) CoralDot()
                            } else Bar(0.7f)
                        }
                        Bar(0.76f); Bar(0.6f)
                    }
                }
                Show(t > end + 200, Modifier.align(Alignment.BottomEnd)) { DonePill("Edited by Allternit") }
            }
        }
    }
}

/** Commands: the slash list, then the picked command filled into the composer. */
@Composable
private fun CommandScene(d: DirectoryCommand, t: Long) {
    val c = AllternitTheme.colors
    val list = DIRECTORY_COMMANDS.take(5)
    val picked = t > 1500
    val fill = clipText(d.template.lineSequence().first().replace(Regex("\\s*\\\$ARGUMENTS[^.]*"), "").replace(Regex("\\(if empty:[^)]*\\)"), "").trim(), 110)
    val slash = "/${d.trigger} "
    Box(Modifier.fillMaxSize()) {
        Win("Commands") {
            list.forEach { x ->
                val on = if (picked) x.trigger == d.trigger else x.trigger == list.first().trigger
                Row(Modifier.fillMaxWidth().background(if (on) c.fillNeutral else Color.Transparent).padding(horizontal = 10.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
                    Mono("/${x.trigger}", c.textPrimary, Modifier.width(66.dp), weight = FontWeight.SemiBold)
                    Text(x.description, color = c.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        val shape = RoundedCornerShape(12.dp)
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().clip(shape).background(c.bgPrimary).border(1.dp, c.borderStrong, shape).padding(horizontal = 12.dp, vertical = 8.dp)) {
            TypedText(slash, t, 300, cps = 8, color = c.textPrimary, size = 11f, mono = true, weight = FontWeight.SemiBold, maxLines = 1)
            Text(typed(fill, t, 1700, 70), color = c.textSecondary, fontSize = 11.sp, lineHeight = 15.sp, maxLines = 2, modifier = Modifier.padding(top = 4.dp).heightIn(min = 30.dp))
        }
    }
}

/** CLI tools: install, sign in with your own plan, ready as a brain. */
@Composable
private fun CliScene(x: HeroCli, t: Long) {
    val c = AllternitTheme.colors
    val sign = when (x.signIn) { "subscription" -> "Signing in with your own plan"; "api_key" -> "Adding your API key"; else -> "No sign-in needed" }
    val p = ((t - 500f) / 1700f).coerceIn(0f, 1f)
    Box(Modifier.fillMaxSize()) {
        Win("Terminal", Modifier.padding(top = 6.dp), dark = true) {
            Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 14.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                Mono("Installing ${x.name}", c.bgPrimary)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.width(160.dp).height(6.dp).clip(CircleShape).background(c.bgPrimary.copy(alpha = 0.25f))) {
                        Box(Modifier.fillMaxWidth(p).height(6.dp).clip(CircleShape).background(PixelCoral))
                    }
                    Mono("${(p * 100).toInt()}%", c.bgPrimary.copy(alpha = 0.6f))
                }
                Show(t > 2300) { Mono("✓ Installed", c.bgPrimary.copy(alpha = 0.7f)) }
                Show(t > 2800) { Mono(sign, c.bgPrimary) }
                Show(t > 3800) { Mono("✓ Signed in", c.bgPrimary.copy(alpha = 0.7f)) }
            }
        }
        Show(t > 4200, Modifier.align(Alignment.BottomEnd)) { DonePill("Ready as a brain") }
    }
}
