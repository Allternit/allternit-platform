package com.allternit.feature.artifacts

import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Switch
import androidx.compose.material3.TextButton
import kotlinx.serialization.json.JsonObject
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.PaddingValues
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/** One row of the combined Artifacts shelf (the same shelf the ACI Apps page reads, feature/computer AciAppsShelf). */
data class AppShelfRow(val kind: String, val slug: String, val name: String, val icon: String?, val link: String?, val installed: Boolean, val ref: String = slug, val navigationPinned: Boolean = false, val owned: Boolean = false, val domainRef: String? = null) {
    /** The API ref identifies the record. The slug identifies its launch URL. */
    val artifactId: String? get() = ref.takeIf { kind == "artifact" && it.isNotBlank() }

    companion object {
        fun from(o: kotlinx.serialization.json.JsonObject): AppShelfRow {
            val slug = o.str("slug").orEmpty()
            return AppShelfRow(o.str("kind") ?: "artifact", slug, o.str("name") ?: slug, o.str("icon"), o.str("link"), o.bool("installed") ?: false, o.str("ref") ?: slug, o.bool("navigation_pinned") ?: false, o.str("provenance") == "you",
                o.str("ref")?.takeIf { o.str("kind") == "artifact" && o.str("provenance") == "you" && it.matches(Regex("[A-Za-z0-9_-]+")) })
        }
    }
}

/** Loads the person's own apps for the Artifacts page. `null` = not loaded yet, failure keeps the last rows. */
suspend fun loadAppShelf(): Result<List<AppShelfRow>> = when (val r = LibraryNet.cloud("GET", "apps")) {
    is ApiResult.Ok -> {
        val yours = r.value.obj.list("yours").map(AppShelfRow::from)
        val installed = r.value.obj.list("servers").map(AppShelfRow::from)
            .filter { it.installed && it.kind == "vendor" && it.slug.matches(Regex("[A-Za-z0-9_-]+")) }
            .map { it.copy(link = "/app/vendor/" + it.slug) }
        Result.success((yours + installed).distinctBy { it.kind to it.ref }.sortedByDescending { it.navigationPinned })
    }
    else -> Result.failure(IllegalStateException(r.friendly("load your apps")))
}

/** "Updated 2 d ago · shared with a link" for an artifact app; vendor apps (or no list entry yet) keep "Your app". */
fun appSubtitle(row: AppShelfRow, artifact: ArtifactSummary?): String {
    if (artifact == null) return if (row.installed) "Installed" else "Your app"
    val share = when (artifact.visibility) { "link" -> "shared with a link"; "people" -> "shared"; "org" -> "shared with your org"; else -> "private" }
    return "Updated ${relativeTime(parseTime(artifact.updatedAt)).lowercase().ifEmpty { "recently" }} · $share"
}

/**
 * "Your apps" shelf (Artifacts redesign 6.5; web `YourAppsRow.tsx`): a dashed "Make an app" card first
 * (opens the Make an app page, MakeAnApp.kt, whose Build starts App mode), then one card per app on a horizontal shelf. States: loading placeholder, error line
 * with Retry, empty (just the Make card). The page hides it when signed out.
 */
@Composable
fun ArtifactAppsRow(
    artifacts: List<ArtifactSummary>,
    onMakeApp: () -> Unit,
    onOpen: (AppShelfRow) -> Unit,
    onRows: (List<AppShelfRow>) -> Unit,
    reloadKey: Any? = null,
) {
    val c = AllternitTheme.colors
    var workspace by remember(reloadKey) { mutableStateOf<AppShelfRow?>(null) }
    var reach by remember(reloadKey) { mutableStateOf<AppShelfRow?>(null) }
    workspace?.let { selected -> WorkspaceSettings(selected, onWhoCanReach = { workspace = null; reach = selected }) { workspace = null } }
    // Saved as plain strings (id, slug, name, link) so the screen comes back after a rotation, before the apps reload.
    var settings by rememberSaveable { mutableStateOf<ArrayList<String>?>(null) }
    reach?.let { app -> WhoCanReachSheet(app.ref, app.name) { reach = null } }
    var rows by remember { mutableStateOf<List<AppShelfRow>?>(null) }
    var failed by remember { mutableStateOf(false) }
    var attempt by remember { mutableStateOf(0) }
    val scope = rememberCoroutineScope()
    var saving by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }
    settings?.takeIf { it.size == 4 }?.let { (id, slug, name, link) ->
        AppSettingsScreen(id, slug, name, link.ifEmpty { null }) { settings = null; attempt++ }
    }
    LaunchedEffect(attempt, reloadKey) {
        loadAppShelf().onSuccess { rows = it; failed = false; onRows(it) }.onFailure { failed = true }
    }
    Column(Modifier.fillMaxWidth().testTag("artifactsYourApps"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SiteCapabilitiesButton()
        androidx.compose.runtime.key(reloadKey) { CatalogShelf(onOpen) { attempt++ } }
        notice?.let { Text(it, color = c.textSecondary) }
        Text("Your apps", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 4.dp).semantics { contentDescription = "Your apps" })
        LazyRow(horizontalArrangement = Arrangement.spacedBy(10.dp), contentPadding = PaddingValues(end = 14.dp)) {
            item(key = "make") {
                val shape = RoundedCornerShape(14.dp)
                Row(
                    Modifier.width(220.dp).height(60.dp).clip(shape).border(BorderStroke(1.dp, c.borderSubtle), shape)
                        .testTag("artifactsMakeApp").clickable(onClickLabel = "Make an app", onClick = onMakeApp).padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                        Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
                    }
                    Column {
                        Text("Make an app", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1)
                        Text("Describe it, Gizzi builds it", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
            if (rows == null && !failed) item(key = "loading") {
                Box(Modifier.width(220.dp).height(60.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).semantics { contentDescription = "Loading your apps" })
            }
            items(rows.orEmpty(), key = { it.kind + ":" + it.slug }) { app ->
                val shape = RoundedCornerShape(14.dp)
                val artifact = app.artifactId?.let { id -> artifacts.firstOrNull { it.id == id } }
                Column {
                    Row(
                        Modifier.width(240.dp).height(60.dp).clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape)
                            .testTag("artifactApp${app.slug}").clickable(onClickLabel = "Open ${app.name}") { onOpen(app) }.padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        val glyph = app.icon?.takeIf { it.isNotEmpty() && it.codePointCount(0, it.length) <= 2 } ?: app.name.take(1).uppercase()
                        Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                            val artwork = remember(app.kind, app.icon) {
                                app.icon?.takeIf { app.kind == "artifact" && it.length < 100100 && it.startsWith("data:image/png;base64,") }?.let {
                                    runCatching {
                                        val bytes = android.util.Base64.decode(it.substringAfter(','), android.util.Base64.DEFAULT)
                                        val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
                                        android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                                        if (bounds.outMimeType == "image/png" && bounds.outWidth in 1..128 && bounds.outHeight == bounds.outWidth) {
                                            android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
                                        } else null
                                    }.getOrNull()
                                }
                            }
                            if (artwork != null) androidx.compose.foundation.Image(artwork, contentDescription = null, modifier = Modifier.size(32.dp))
                            else Text(glyph, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        }
                        Column(Modifier.weight(1f)) {
                            Text(app.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(appSubtitle(app, artifact), color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                    app.domainRef?.let { id ->
                        Text("App settings", color = c.textPrimary, fontSize = 14.sp,
                            modifier = Modifier.heightIn(min = 48.dp).testTag("artifactAppSettings${app.slug}")
                                .clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Open settings for ${app.name}") {
                                    settings = arrayListOf(id, app.slug, app.name, app.link.orEmpty())
                                }.padding(14.dp))
                    }
                    if (app.artifactId != null) {
                        Text("⚙", color = c.textPrimary, fontSize = 18.sp, modifier = Modifier
                            .clickable(onClickLabel = "Workspace and widgets for ${app.name}") { workspace = app }
                            .padding(10.dp))
                    }
                    if (app.installed || app.owned) {
                        val label = if (app.navigationPinned) "Unpin" else "Pin"
                        Text(label, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier
                            .clickable(enabled = !saving, onClickLabel = "$label ${app.name} in navigation") {
                                saving = true
                                notice = null
                                scope.launch {
                                    try {
                                        val path = "apps/${LibraryNet.escape(app.kind)}/${LibraryNet.escape(app.ref)}/navigation"
                                        val result = LibraryNet.cloud("POST", path, buildJsonObject { put("pinned", !app.navigationPinned) })
                                        if (result is ApiResult.Ok) attempt++ else notice = result.friendly("save this shortcut")
                                    } finally { saving = false }
                                }
                            }.padding(horizontal = 10.dp, vertical = 15.dp))
                    }
                }
            }
        }
        if (failed) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Could not load your apps.", color = c.textSecondary, fontSize = 12.sp)
                Text("Retry", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(RoundedCornerShape(6.dp)).testTag("artifactsAppsRetry").clickable { attempt++ }.padding(4.dp))
            }
        }
    }
}

/** Kinds that can become an app (they run as a page; web `canBecomeApp`). Docs, sheets and slides cannot. */
fun canBecomeApp(kind: String): Boolean = kind in setOf("page", "dashboard", "ops", "app", "build", "code", "html")

/** What an installed app may do (mirrors feature/computer `AppsTier`, which is internal to that module). */
enum class InstallTier(val wire: String, val label: String, val detail: String) {
    Browser("browser", "Browser", "Runs in a sandbox. Can show pages and nothing else."),
    App("app", "App", "Can save its own data and use the tools you list for it."),
    Full("full", "Full", "Can use your connected apps and run tasks for you.");

    companion object {
        /** Unknown tiers read as the strictest one. */
        fun from(raw: String?): InstallTier = entries.firstOrNull { it.wire.equals(raw, ignoreCase = true) } ?: Browser
    }
}

/** An install waiting on the person's yes: first install, or [raised] when the tier grew and the server asked again. */
data class InstallRequest(val artifact: ArtifactSummary, val tier: InstallTier, val added: List<String> = emptyList(), val raised: Boolean = false)

/** Same consent as web `InstallConsent` and the ACI Apps shelf: pick Browser / App / Full, then Install. */
@Composable
fun InstallConsent(request: InstallRequest, onTier: (InstallTier) -> Unit, onCancel: () -> Unit, onInstall: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 28.dp).testTag("artifactInstallConsentBody"), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        if (request.raised) Text("${request.artifact.title} wants more access", color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                InstallTier.entries.forEach { t ->
                    val on = t == request.tier
                    Text(t.label, color = if (on) c.onAccent else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                        modifier = Modifier.heightIn(min = 44.dp).clip(CircleShape).background(if (on) c.accentPrimary else c.fillNeutral)
                            .testTag("artifactInstallTier${t.label}").clickable(onClickLabel = "Allow ${t.label}") { onTier(t) }
                            .padding(horizontal = 14.dp, vertical = 12.dp))
                }
            }
            Text(request.tier.detail, color = c.textSecondary, fontSize = 14.sp)
        }
        if (request.added.isNotEmpty()) Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("New access", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            request.added.forEach { Text("• $it", color = c.textPrimary, fontSize = 14.sp) }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).background(c.fillNeutral).clickable(onClick = onCancel), contentAlignment = Alignment.Center) {
                Text("Cancel", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            }
            Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).background(c.accentPrimary).testTag("artifactInstallConfirm").clickable(onClick = onInstall), contentAlignment = Alignment.Center) {
                Text(if (request.raised) "Allow" else "Install", color = c.onAccent, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}

@Composable
fun NavigationAppShortcuts(accountId: String?, open: Boolean) {
    if (accountId == null) return
    var shortcuts by remember(accountId) { mutableStateOf(emptyList<AppShelfRow>()) }
    var selected by remember(accountId) { mutableStateOf<AppShelfRow?>(null) }
    LaunchedEffect(accountId, open) {
        if (open) shortcuts = loadAppShelf().getOrDefault(emptyList()).filter {
            it.navigationPinned && it.slug.matches(Regex("[A-Za-z0-9_-]+"))
        }
    }
    if (shortcuts.isNotEmpty()) Column {
        Text("Pinned apps", color = AllternitTheme.colors.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 16.dp))
        shortcuts.forEach { app ->
            Text(app.name, color = AllternitTheme.colors.textPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth().clickable { selected = app }.padding(16.dp))
        }
    }
    selected?.let { app ->
        val prefix = if (app.kind == "vendor") "/app/vendor/" else "/app/"
        ShelfAppDialog(prefix + app.slug, app.name) { selected = null }
    }
}

@Composable
private fun WorkspaceSettings(app: AppShelfRow, onWhoCanReach: () -> Unit, close: () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    var retryOffline by remember(app.ref) { mutableStateOf(false) }
    var pendingNotice by remember(app.ref) { mutableStateOf<String?>(null) }
    var widgetNotice by remember(app.ref) { mutableStateOf<String?>(null) }
    var snapshot by remember(app.ref) { mutableStateOf<JsonObject?>(null) }
    var attempt by remember { mutableStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }
    var owner by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(app.ref, attempt) {
        error = null
        snapshot = null
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { WorkspaceRetry.flush(context, app.ref) } }
        when (val result = ArtifactsV2Client.workspace(app.ref)) {
            is ApiResult.Ok -> {
                snapshot = result.value.obj
                if (snapshot == null) error = "Settings unavailable."
            }
            else -> error = result.friendly("load app settings")
        }
    }
    val editing = owner && snapshot.bool("owner") == true
    val section = if (editing) "defaults" else "preferences"
    val document = snapshot?.get(section).obj
    val defaults = snapshot?.get("defaults").obj?.get("settings").obj
    val panes = listOf("chat", "browser", "computer")
    val available = listOf("app") + panes.filter { defaults.bool(it) == true }
    val choices = if (editing) mapOf(
        "dock" to listOf("right", "bottom"),
        "accent" to listOf("system", "clay", "forest", "graphite", "indigo"),
        "layout" to listOf("list", "grid", "deck"),
        "spacing" to listOf("comfortable", "compact"),
        "corners" to listOf("rounded", "square"),
    ) else mapOf("start" to available)
    val toggles = if (editing) panes else listOf("resume")
    var draft by remember(snapshot, section) {
        val old = document?.get("settings").obj
        mutableStateOf(buildJsonObject {
            for (key in toggles) put(key, old.bool(key) == true)
            for ((key, values) in choices) put(key, old.str(key)?.takeIf { it in values } ?: values.first())
        })
    }
    AlertDialog(
        onDismissRequest = { if (!saving) close() },
        title = { Text(app.name) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                if (error != null) {
                    Text(error.orEmpty())
                    TextButton(onClick = { attempt++ }) { Text("Reload settings") }
                } else if (snapshot == null) {
                    Text("Loading settings…")
                } else {
                    if (snapshot.bool("owner") == true) {
                        TextButton(enabled = !saving, onClick = onWhoCanReach, modifier = Modifier.heightIn(min = 48.dp).testTag("artifactAppWhoCanReach")) {
                            Icon(painterResource(DesignR.drawable.ph_shield_check), null, modifier = Modifier.size(18.dp))
                            Text("Who can reach this", Modifier.padding(start = 8.dp))
                        }
                    }
                    Text("Panes open here. Design, docking and chat resume apply on web and desktop.")
                    var options by remember(app.ref) { mutableStateOf(emptyList<Pair<String,String>>()) }
                    if (app.slug.matches(Regex("[a-z][a-z0-9]{0,15}"))) {
                        val browser = androidx.compose.ui.platform.LocalUriHandler.current
                        TextButton(onClick = {
                            runCatching { browser.openUri("https://ai.allternit.com/app/${app.slug}?settings=1&setup=1") }
                                .onFailure { widgetNotice = "Could not open app setup. Retry in your browser." }
                        }) { Text(if (snapshot.bool("owner") == true) "App setup, widgets and publishing" else "Create or edit a widget") }
                    }
                    Text("Choose a widget for 30 days. It replaces the current selection on this phone.")
                    TextButton(enabled = !saving, onClick = {
                        saving = true
                        scope.launch {
                            try {
                                val listing = LibraryNet.cloud("GET", "widgets")
                                if (listing !is ApiResult.Ok) kotlin.error("Unavailable")
                                options = listing.value.obj.list("items").mapNotNull { item ->
                                    if (item.str("app_artifact_id") != app.ref) return@mapNotNull null
                                    val widgetId = item.str("id") ?: return@mapNotNull null
                                    widgetId to (item.str("name") ?: widgetId)
                                }
                                widgetNotice = if (options.isEmpty()) "Create a widget in the web workspace first." else null
                            } catch (e: kotlinx.coroutines.CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                options = emptyList()
                                widgetNotice = "Could not load widgets. Try again."
                            } finally { saving = false }
                        }
                    }) { Text("Load my widgets") }
                    options.forEach { (widgetId, widgetName) ->
                        TextButton(enabled = !saving, onClick = {
                            saving = true
                            scope.launch {
                                try {
                                    val account = (com.allternit.core.auth.AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account
                                        ?: kotlin.error("Sign in first")
                                    val prefs = context.getSharedPreferences("widget-selection", android.content.Context.MODE_PRIVATE)
                                    val device = prefs.getString("device", null) ?: java.util.UUID.randomUUID().toString()
                                    prefs.edit().putString("device", device).apply()
                                    val result = LibraryNet.cloud("POST", "widgets/tokens", buildJsonObject {
                                        put("device", device)
                                        put("app_artifact_id", app.ref)
                                        put("widget_id", widgetId)
                                    })
                                    if (result !is ApiResult.Ok) kotlin.error("Widget unavailable")
                                    val grant = result.value.obj ?: kotlin.error("No widget")
                                    val token = grant.str("token") ?: kotlin.error("No credential")
                                    val widget = grant.str("id") ?: kotlin.error("No widget")
                                    check(widget == widgetId && token.startsWith("wgt_"))
                                    val encoded = buildJsonObject {
                                        put("device", device)
                                        put("user", account.userId)
                                        put("organization", account.organizationId.orEmpty())
                                        put("token", token)
                                        put("id", widget)
                                    }.toString()
                                    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                                        check((com.allternit.core.auth.AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account == account)
                                        com.allternit.core.files.AppWidgetSecret.write(context, encoded)
                                    }
                                    val component = android.content.ComponentName(context, "com.allternit.feature.system.AccountWidgetReceiver")
                                    val manager = android.appwidget.AppWidgetManager.getInstance(context)
                                    val ids = manager.getAppWidgetIds(component)
                                    if (ids.isNotEmpty()) context.sendBroadcast(android.content.Intent(android.appwidget.AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                                        .setComponent(component).putExtra(android.appwidget.AppWidgetManager.EXTRA_APPWIDGET_IDS, ids))
                                    widgetNotice = "Connected. Add App widget from your home screen."
                                } catch (e: kotlinx.coroutines.CancellationException) {
                                    throw e
                                } catch (_: Exception) {
                                    widgetNotice = "Could not connect. Create a widget on the web, then retry."
                                } finally { saving = false }
                            }
                        }) { Text("Connect " + widgetName) }
                    }
                    widgetNotice?.let { Text(it) }
                    if (snapshot.bool("owner") == true) {
                        TextButton(enabled = !saving, onClick = { owner = !owner }) {
                            Text(if (editing) "Switch to my preferences" else "Customize app")
                        }
                    }
                    val binding = snapshot.str("binding")
                    if (!editing && binding != null) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Retry this preference save if offline", Modifier.weight(1f))
                            Switch(checked = retryOffline, enabled = !saving, onCheckedChange = { retryOffline = it })
                        }
                        pendingNotice?.let { Text(it) }
                        if (WorkspaceRetry.pending(context, binding)) {
                            TextButton(enabled = !saving, onClick = {
                                WorkspaceRetry.discard(context, binding)
                                pendingNotice = "Removed from this device."
                            }) { Text("Discard pending preferences") }
                        }
                    }
                    for (key in toggles) {
                        if (key == "resume" && "chat" !in available) continue
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text(if (key == "resume") "Resume my chat" else key.replaceFirstChar { it.uppercase() }, Modifier.weight(1f))
                            Switch(checked = draft.bool(key) == true, enabled = !saving, onCheckedChange = { enabled ->
                                draft = buildJsonObject { draft.forEach { (k, v) -> put(k, v) }; put(key, enabled) }
                            })
                        }
                    }
                    for ((key, values) in choices) {
                        val value = draft.str(key) ?: values.first()
                        TextButton(enabled = !saving && values.size > 1, onClick = {
                            val next = values[(values.indexOf(value) + 1) % values.size]
                            draft = buildJsonObject { draft.forEach { (k, v) -> put(k, v) }; put(key, next) }
                        }) { Text("${key.replaceFirstChar { it.uppercase() }} · $value") }
                    }
                }
            }
        },
        dismissButton = { TextButton(enabled = !saving, onClick = close) { Text("Close") } },
        confirmButton = {
            TextButton(enabled = snapshot != null && error == null && !saving, onClick = {
                saving = true
                val request = buildJsonObject {
                    if (section == "preferences") snapshot.str("binding")?.let { put("binding", it) }
                    put("scope", section)
                    put("revision", document.num("revision")?.toLong() ?: 0L)
                    put("settings", draft)
                }
                scope.launch {
                    try {
                        when (val response = ArtifactsV2Client.workspace(app.ref, request)) {
                            is ApiResult.Ok -> {
                                request.str("binding")?.let { WorkspaceRetry.discard(context, it) }
                                close()
                            }
                            is ApiResult.Network -> {
                                if (retryOffline && section == "preferences" && kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                                    WorkspaceRetry.keep(context, app.ref, request)
                                }) pendingNotice = "Saved on this device. Will retry for 24 hours when connected."
                                else error = response.friendly("save settings")
                            }
                            else -> error = response.friendly("save settings")
                        }
                    } finally { saving = false }
                }
            }) { Text(if (saving) "Saving…" else "Save") }
        },
    )
}
