package com.allternit.feature.shell

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.core.api.gen.AgentSession
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** A named thing search can open (a cowork project or a bot). */
internal data class SearchEntry(val id: String, val title: String)

/**
 * What search matches besides sessions: `GET /api/v1/cowork/projects` → `{ projects: [{id, title}] }`
 * and `GET /api/v1/agents` → `{ agents: [{id, name}] }` (iOS ProjectStore, AgentModeStore). A
 * failure leaves that list empty: search still covers the chats.
 */
internal object SearchSources {
    private val config = ApiConfig()

    suspend fun list(path: String, arrayKey: String, titleKey: String): List<SearchEntry> {
        val url = config.apiBaseUrl.newBuilder().addPathSegments(path).build()
        val r = ApiCall.execute(ShellApi.okHttp, ApiJson.default, ApiCall.request("GET", url, null), JsonObject.serializer())
        if (r !is ApiResult.Ok) return emptyList()
        return (r.value[arrayKey] as? JsonArray).orEmpty().mapNotNull { el ->
            val o = el as? JsonObject ?: return@mapNotNull null
            val id = (o["id"] as? JsonPrimitive)?.contentOrNull ?: return@mapNotNull null
            val title = (o[titleKey] as? JsonPrimitive)?.contentOrNull ?: return@mapNotNull null
            SearchEntry(id, title)
        }
    }
}

/**
 * Top-field search over chats, code threads, ACI runs, projects and bots (iOS ShellSearchView,
 * the drawer's round search button). Matches titles locally against what the drawer loaded, plus
 * the project and bot lists fetched on open. [signedIn] false skips those fetches.
 */
@Composable
internal fun ShellSearchScreen(
    store: ShellSessionsStore,
    signedIn: Boolean,
    onBack: () -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenProject: (SearchEntry) -> Unit,
    onOpenBot: (SearchEntry) -> Unit,
    /** Spotlight Views group: an ACI view id (AciViews.ids), opened as the drawer's ACI list opens it. */
    onOpenView: (String) -> Unit,
    /** Spotlight Computers group: a console computer's id. */
    onOpenComputer: (String) -> Unit,
    /** Spotlight Actions group: New chat. */
    onNewChat: () -> Unit,
) {
    val c = AllternitTheme.colors
    var query by remember { mutableStateOf("") }
    var projects by remember { mutableStateOf<List<SearchEntry>>(emptyList()) }
    var bots by remember { mutableStateOf<List<SearchEntry>>(emptyList()) }
    var computers by remember { mutableStateOf<List<com.allternit.feature.computer.SpotlightComputer>>(emptyList()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(signedIn) {
        runCatching { focus.requestFocus() }
        if (signedIn) {
            projects = SearchSources.list("cowork/projects", "projects", "title")
            bots = SearchSources.list("agents", "agents", "name")
            computers = runCatching { com.allternit.feature.computer.spotlightComputers() }.getOrDefault(emptyList())
        }
    }
    val dateBrowser = rememberSessionDateBrowserState()
    val needle = query.trim().lowercase()
    val matchingSessions = store.sessions.filter {
        needle.isEmpty() ||
            it.name.orEmpty().lowercase().contains(needle) || it.description.orEmpty().lowercase().contains(needle)
    }
    val sessions = if (needle.isEmpty()) emptyList() else matchingSessions.take(40)
    val projectHits = if (needle.isEmpty()) emptyList() else projects.filter { it.title.lowercase().contains(needle) }
    val botHits = if (needle.isEmpty()) emptyList() else bots.filter { it.title.lowercase().contains(needle) }

    // Spotlight groups (Shell IA D2-10c): Views, Computers and Actions, matched on the label.
    val viewHits = if (needle.isEmpty()) emptyList() else com.allternit.feature.computer.AciViews.ids
        .map { com.allternit.feature.computer.AciViews.meta(it) }.filter { it.label.lowercase().contains(needle) }
    val computerHits = if (needle.isEmpty()) emptyList() else computers.filter { it.name.lowercase().contains(needle) }
    val actionHits = if (needle.isEmpty()) emptyList() else listOf(
        SpotlightAction("new-chat", "New chat", DesignR.drawable.ph_plus),
        SpotlightAction("add-computer", "Add a computer", DesignR.drawable.ph_desktop),
    ).filter { it.label.lowercase().contains(needle) }
    val anyHits = sessions.isNotEmpty() || projectHits.isNotEmpty() || botHits.isNotEmpty() ||
        viewHits.isNotEmpty() || computerHits.isNotEmpty() || actionHits.isNotEmpty()

    Column(Modifier.fillMaxSize().statusBarsPadding().testTag("shellSearch")) {
        // Top-field pattern (as Bots search): the field sits at the very top under the status
        // bar with the keyboard up, and Cancel closes. No header of its own.
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) {
                SearchField(query, "Search chats and projects", "shellSearchField", focus = focus) { query = it }
            }
            Text(
                "Cancel",
                color = c.textPrimary,
                fontSize = 16.sp,
                modifier = Modifier
                    .padding(end = 8.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .testTag("shellSearchClose")
                    .clickable(role = Role.Button, onClickLabel = "Close search") { onBack() }
                    .heightIn(min = 44.dp)
                    .padding(horizontal = 8.dp, vertical = 10.dp),
            )
        }
        SessionDateViewControl(dateBrowser)
        when {
            dateBrowser.view != SessionDateView.List -> SessionDateBrowser(
                sessions = matchingSessions,
                state = dateBrowser,
                onOpen = onOpenSession,
                loading = store.isLoading,
                error = store.loadError,
                modifier = Modifier.weight(1f),
            )
            needle.isEmpty() -> Text(
                "Search chats and projects.",
                color = c.textSecondary,
                fontSize = 14.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(top = 32.dp),
            )
            !anyHits -> FriendlyState(
                style = FriendlyStyle.Empty,
                title = "No results",
                message = "Nothing matches “$query”.",
                art = EmptyArtKind.Search,
                modifier = Modifier.padding(20.dp).testTag("shellSearchEmpty"),
            ) { Icon(painterResource(DesignR.drawable.ph_magnifying_glass), contentDescription = null, tint = c.textSecondary) }
            else -> LazyColumn(Modifier.fillMaxSize()) {
                if (viewHits.isNotEmpty()) {
                    item(key = "h-views") { SearchSectionHeader("Views") }
                    items(viewHits, key = { "v-${it.id}" }) { v ->
                        SearchRow(v.icon, v.label, v.blurb, "searchView${v.id}") { onOpenView(v.id) }
                    }
                }
                if (computerHits.isNotEmpty()) {
                    item(key = "h-computers") { SearchSectionHeader("Computers") }
                    items(computerHits, key = { "c-${it.id}" }) { cp ->
                        SearchRow(DesignR.drawable.ph_desktop, cp.name, cp.status.replaceFirstChar { it.uppercase() }, "searchComputer${cp.id}") { onOpenComputer(cp.id) }
                    }
                }
                if (actionHits.isNotEmpty()) {
                    item(key = "h-actions") { SearchSectionHeader("Actions") }
                    items(actionHits, key = { "a-${it.id}" }) { a ->
                        SearchRow(a.icon, a.label, null, "searchAction${a.id}") {
                            if (a.id == "new-chat") onNewChat() else onOpenView("computers")
                        }
                    }
                }
                if (sessions.isNotEmpty()) {
                    item(key = "h-chats") { SearchSectionHeader("Chats & threads") }
                    items(sessions, key = { "s-${it.id}" }) { s ->
                        SearchRow(sessionIcon(s), s.title, sessionSurfaceLabel(s), "searchSession${s.id}") { onOpenSession(s) }
                    }
                }
                if (projectHits.isNotEmpty()) {
                    item(key = "h-projects") { SearchSectionHeader("Projects") }
                    items(projectHits, key = { "p-${it.id}" }) { p ->
                        SearchRow(com.allternit.core.design.R.drawable.ph_folder, p.title, null, "searchProject${p.id}") { onOpenProject(p) }
                    }
                }
                if (botHits.isNotEmpty()) {
                    item(key = "h-bots") { SearchSectionHeader("Bots") }
                    items(botHits, key = { "b-${it.id}" }) { b ->
                        SearchRow(DesignR.drawable.ph_cpu, b.title, null, "searchBot${b.id}") { onOpenBot(b) }
                    }
                }
            }
        }
    }
}

private data class SpotlightAction(val id: String, val label: String, val icon: Int)

@Composable
private fun SearchSectionHeader(title: String) {
    Text(
        title.uppercase(),
        color = AllternitTheme.colors.textTertiary,
        fontSize = 12.sp,
        fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(start = 24.dp, top = 16.dp, bottom = 6.dp),
    )
}

@Composable
private fun SearchRow(icon: Int, title: String, subtitle: String?, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Row(
        Modifier
            .padding(horizontal = 16.dp, vertical = 1.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(c.bgPanel)
            .testTag(testTag)
            .clickable(role = Role.Button) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onClick()
            }
            .heightIn(min = 48.dp)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            subtitle?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
        }
    }
}
