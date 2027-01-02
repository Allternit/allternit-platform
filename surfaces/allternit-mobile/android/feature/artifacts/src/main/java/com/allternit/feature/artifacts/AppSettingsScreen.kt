package com.allternit.feature.artifacts

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.HoldButton
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

// MARK: - What the server says

/**
 * `pending_permissions`: what the waiting version may do that the approved one may not, and the other way round.
 * [capabilities] is the server's object, untouched: approving sends it back exactly as it came.
 */
internal data class PendingPermissions(val added: List<String>, val removed: List<String>, val capabilities: JsonObject) {
    /** Only a version that just gives permissions up publishes without a review. A change the server can't name is reviewed too. */
    val needsReview: Boolean get() = added.isNotEmpty() || removed.isEmpty()

    companion object {
        fun from(o: JsonObject?): PendingPermissions? {
            fun names(key: String) = o?.get(key).arr.orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
            return PendingPermissions(names("added"), names("removed"), o.child("capabilities") ?: return null)
        }
    }
}

/** `{app}` of `GET`/`PATCH artifacts/:id/app`. [mode] is null on a server that has no update modes yet. */
internal data class AppRelease(
    val slug: String?, val name: String?, val icon: String?, val live: Int?, val pending: Int?,
    val mode: String?, val canUndo: Boolean, val previous: Int?, val permissions: PendingPermissions? = null,
) {
    companion object {
        fun from(body: JsonElement?): AppRelease? {
            val o = body.obj.child("app") ?: return null
            val live = o.num("pinned_version")?.toInt()
            val previous = o.child("last_update").num("previous_version")?.toInt()
            return AppRelease(
                o.str("slug"), o.str("name"), o.str("icon"), live, o.num("pending_version")?.toInt()?.takeIf { it != live },
                o.str("update_mode"), o.bool("can_undo") == true && previous != null && previous != live, previous,
                PendingPermissions.from(o.child("pending_permissions")),
            )
        }
    }
}

/** `GET artifacts/:id/sharing`. [shares] go back unchanged when only the visibility changes, because a PUT replaces them. */
internal data class AppSharing(val visibility: String, val shares: List<JsonObject>, val linkAllowed: Boolean, val reason: String?) {
    companion object {
        fun from(body: JsonElement?): AppSharing? {
            val o = body.obj ?: return null
            val policy = o.child("policy")
            val shares = o.list("shares").mapNotNull { s ->
                val type = s.str("principal_type")
                val who = s.str("principal_id")
                val level = s.str("level")
                if (type == null || who == null || level == null) null
                else buildJsonObject { put("principal_type", type); put("principal_id", who); put("level", level) }
            }
            return AppSharing(o.str("visibility") ?: return null, shares, policy.bool("link_allowed") ?: true, policy.str("reason"))
        }
    }
}

internal data class AppDomain(val id: String, val hostname: String, val txtName: String, val txtValue: String, val status: String)

/** [target] is null while custom domains are off; [ready] is false until the app's website is on. */
internal data class AppDomains(val items: List<AppDomain>, val target: String?, val ready: Boolean) {
    companion object {
        fun from(body: JsonElement?): AppDomains? {
            val o = body.obj?.takeIf { it["domains"].arr != null } ?: return null
            return AppDomains(
                o.list("domains").mapNotNull { d ->
                    AppDomain(d.str("id") ?: return@mapNotNull null, d.str("hostname") ?: return@mapNotNull null, d.str("txt_name").orEmpty(), d.str("txt_value").orEmpty(), d.str("status").orEmpty())
                },
                o.str("target"), o.bool("ready") == true,
            )
        }
    }
}

internal data class DomainCheck(val txt: String, val cname: String)

// MARK: - Words (the same on every surface)

internal val ACCESS_CHOICES = listOf("private" to "Only me", "org" to "My organization", "link" to "Anyone with the link")
internal val UPDATE_CHOICES = listOf("ask" to "Ask me first", "mine" to "Publish my edits", "bots" to "Publish my edits and my bots’ edits")

internal fun updateNote(mode: String?): String = when (mode) {
    "ask" -> "Every update waits for your OK."
    "mine" -> "Your saves go live. Bot edits wait for your OK."
    "bots" -> "Bots publish without asking. You can undo each update. New permissions, access and domains still need your OK."
    else -> "These settings aren’t available yet. Try again after the next Allternit update."
}

internal fun permissionsNote(p: PendingPermissions): String =
    if (p.added.isEmpty()) "This version changes the app’s permissions." else "Needs new permissions: ${p.added.joinToString(", ")}."

internal fun accessValue(visibility: String?): String = when (visibility) {
    null -> ""
    "people" -> "Specific people"
    else -> ACCESS_CHOICES.firstOrNull { it.first == visibility }?.second ?: "Only me"
}

internal fun updateValue(mode: String?): String = when (mode) {
    "ask" -> "Ask me first"; "mine" -> "My edits"; "bots" -> "Me and my bots"; else -> "Not available yet"
}

internal fun versionsValue(r: AppRelease): String = listOfNotNull(r.live?.let { "$it live" }, r.pending?.let { "$it draft" }).joinToString(" · ")

internal fun domainValue(d: AppDomains?, visibility: String?): String = when {
    d == null -> "Couldn’t load"
    d.target == null && d.items.isEmpty() -> "Not available yet"
    visibility != "link" -> "Needs link access"
    d.items.isEmpty() -> "Not set"
    else -> d.items.firstOrNull { it.status == "active" }?.hostname
        ?: if (d.items.any { it.status == "conflict" || it.status == "paused" }) "Needs attention" else "Waiting for DNS"
}

internal fun domainStatus(status: String): String = when (status) {
    "active" -> "Connected"; "paused" -> "Paused"; "conflict" -> "Can’t connect"; else -> "Waiting for DNS"
}

private fun domainDetail(status: String): String? = when (status) {
    "conflict" -> "This address is already connected elsewhere. Contact support."
    "paused" -> "Check who can open the app, its website and the DNS records."
    "certificate" -> "We found your TXT record. Waiting for the CNAME record and HTTPS."
    "error" -> "The check is delayed. We’ll try again on our own."
    else -> null
}

private fun recordFound(state: String): String = when (state) {
    "found" -> "Found"; "missing" -> "Not found yet"; "wrong" -> "Different value"; else -> "Couldn’t check"
}

/** `https://WWW.Example.com/` typed or pasted becomes `www.example.com`; null when it can't be a public hostname. */
internal fun cleanHostname(raw: String): String? {
    val host = raw.trim().lowercase().removePrefix("https://").removePrefix("http://").removeSuffix("/")
    return host.takeIf { it.length in 4..230 && it.matches(Regex("[a-z0-9-]+(\\.[a-z0-9-]+)+")) }
}

/** The address people open. The shelf sends `/app/<slug>` or a full https link. */
internal fun appAddress(link: String?, slug: String): String = when {
    link != null && link.startsWith("/") -> ArtifactWeb.ORIGIN + link
    link != null && link.startsWith("https://") -> link
    else -> "${ArtifactWeb.ORIGIN}/app/${LibraryNet.escape(slug)}"
}

internal fun appSettingsError(r: ApiResult<*>): String = when (r) {
    is ApiResult.Network -> "You’re offline, so we couldn’t confirm that. Check your connection and try again."
    is ApiResult.HttpError -> when {
        r.code == "session_required" -> "Sign in to Allternit with your own account to change this."
        r.code == "domains_off" -> "Custom domains are not available yet."
        r.code == "domain_invalid" -> "Enter a full address, like www.example.com."
        r.code == "site_unavailable" -> "Turn on this app’s website first, in the web settings."
        r.code == "domain_limit" -> "This address is already added, or the app has five domains."
        r.code == "check_too_soon" || r.status == 429 -> "Wait a few seconds before checking again."
        r.status == 401 -> "Sign in again to change this app."
        r.status == 403 -> "Only the owner can change this app."
        // The route itself is missing, as opposed to the server's own not-found answer.
        r.status == 404 && r.code == null -> "This isn’t available yet. Try again after the next Allternit update."
        r.status == 404 -> "This is gone, or it belongs to another account."
        r.code == "permissions_changed" -> "This version asks for new permissions. Review them first."
        r.status == 409 -> "Nothing was changed. The app changed somewhere else, or the new version needs new permissions. We reloaded it."
        r.status == 422 && !r.message.isNullOrBlank() -> r.message.orEmpty()
        else -> "That didn’t work. Try again."
    }
    else -> "That didn’t work. Try again."
}

// MARK: - State

internal class AppSettingsModel(private val id: String) {
    enum class Phase { Loading, Ready, SignedOut, Failed }

    var phase by mutableStateOf(Phase.Loading); private set
    var failure by mutableStateOf(""); private set
    var release by mutableStateOf<AppRelease?>(null); private set
    /** Null when the person is not the owner: the server answers 403, and no control shows. */
    var sharing by mutableStateOf<AppSharing?>(null); private set
    var domains by mutableStateOf<AppDomains?>(null); private set
    var domainsFailure by mutableStateOf<String?>(null); private set
    var hasForm by mutableStateOf<Boolean?>(null); private set
    var busy by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null)
    /** "Only me" drops the people invited by name, so it asks first. */
    var confirmPrivate by mutableStateOf(false)
    /** The person is looking at the waiting version's new permissions. */
    var reviewing by mutableStateOf(false)
    val checks = mutableStateMapOf<String, DomainCheck>()

    suspend fun load() {
        if (release == null) phase = Phase.Loading
        refresh()
    }

    private suspend fun refresh(): Unit = coroutineScope {
        val appCall = async { ArtifactsV2Client.app(id) }
        val sharingCall = async { ArtifactsV2Client.sharing(id) }
        val domainsCall = async { ArtifactsV2Client.domains(id) }
        val siteCall = async { ArtifactsV2Client.site(id) }
        val app = appCall.await()
        val share = sharingCall.await()
        val site = siteCall.await()
        takeDomains(domainsCall.await())
        if (app !is ApiResult.Ok) { failLoad(app); return@coroutineScope }
        val owner = when {
            share is ApiResult.Ok -> AppSharing.from(share.value)
            share is ApiResult.HttpError && share.status == 403 -> null
            else -> { failLoad(share); return@coroutineScope }
        }
        val next = AppRelease.from(app.value)
        if (next == null) {
            release = null
            failure = "This isn’t an app yet."
            phase = Phase.Failed
            return@coroutineScope
        }
        sharing = owner
        release = next
        hasForm = (site as? ApiResult.Ok)?.let { it.value.obj.str("form_handle") != null }
        phase = Phase.Ready
    }

    private fun failLoad(r: ApiResult<*>) {
        when {
            r is ApiResult.HttpError && r.status == 401 -> phase = Phase.SignedOut
            release == null -> { failure = appSettingsError(r); phase = Phase.Failed }
            else -> error = appSettingsError(r)
        }
    }

    private fun takeDomains(r: ApiResult<JsonElement>) {
        val next = (r as? ApiResult.Ok)?.let { AppDomains.from(it.value) }
        domains = next
        domainsFailure = if (next == null) appSettingsError(r) else null
    }

    /** One change at a time. Leaving the screen must not stop a change that was already sent. */
    private suspend fun act(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        try { withContext(NonCancellable) { block() } } finally { busy = false }
    }

    /** After a conflict or a lost answer, show what the server holds and never guess. */
    private suspend fun failed(r: ApiResult<*>) {
        val lost = r is ApiResult.Network || r is ApiResult.Decode
        if (lost || (r is ApiResult.HttpError && (r.status == 401 || r.status == 409))) refresh()
        if (r is ApiResult.HttpError && r.status == 409) reviewing = r.code == "permissions_changed" && release?.permissions?.needsReview == true
        error = appSettingsError(r)
    }

    private suspend fun patch(body: JsonObject): Boolean {
        val r = ArtifactsV2Client.patchApp(id, body)
        if (r !is ApiResult.Ok) { failed(r); return false }
        val next = AppRelease.from(r.value)
        if (next?.mode != null) release = next else refresh()
        return true
    }

    /** Moves the live version and keeps the update mode. [approve] is the capabilities the person saw. [onDone] gets the version that is live now. */
    suspend fun moveTo(version: Int, approve: JsonObject? = null, onDone: (Int) -> Unit) = act {
        val live = release?.live ?: return@act
        val body = buildJsonObject {
            put("version", version)
            put("expected_version", live)
            if (approve != null) put("approve_capabilities", approve)
        }
        if (patch(body)) { reviewing = false; onDone(release?.live ?: version) }
    }

    suspend fun setMode(mode: String) = act {
        val live = release?.live ?: return@act
        if (release?.mode != mode) patch(buildJsonObject { put("expected_version", live); put("update_mode", mode) })
    }

    suspend fun setAccess(visibility: String, confirmed: Boolean = false) = act {
        // The PUT replaces every share, so start from the list as it is now, not from when the screen opened.
        val r = ArtifactsV2Client.sharing(id)
        val now = (r as? ApiResult.Ok)?.let { AppSharing.from(it.value) }
        if (now == null) { failed(r); return@act }
        sharing = now
        if (now.visibility == visibility) { confirmPrivate = false; return@act }
        if (visibility == "private" && now.shares.isNotEmpty() && !confirmed) { confirmPrivate = true; return@act }
        confirmPrivate = false
        val saved = ArtifactsV2Client.setSharing(id, visibility, if (visibility == "private") emptyList() else now.shares)
        if (saved !is ApiResult.Ok) { failed(saved); return@act }
        sharing = AppSharing.from(saved.value) ?: now.copy(visibility = visibility)
        takeDomains(ArtifactsV2Client.domains(id))
    }

    suspend fun connect(hostname: String, onDone: () -> Unit) = act {
        val r = ArtifactsV2Client.connectDomain(id, hostname)
        if (r is ApiResult.Ok) { onDone(); takeDomains(ArtifactsV2Client.domains(id)) } else failed(r)
    }

    suspend fun check(domain: AppDomain) = act {
        val r = ArtifactsV2Client.checkDomain(id, domain.id)
        if (r !is ApiResult.Ok) {
            failed(r)
            if (r is ApiResult.HttpError && r.status == 404 && r.code != null) takeDomains(ArtifactsV2Client.domains(id))
            return@act
        }
        val o = r.value.obj
        checks[domain.id] = DomainCheck(o.str("txt") ?: "unknown", o.str("cname") ?: "unknown")
        val status = o.str("status") ?: return@act
        domains = domains?.let { d -> d.copy(items = d.items.map { if (it.id == domain.id) it.copy(status = status) else it }) }
    }

    suspend fun remove(domain: AppDomain) = act {
        val r = ArtifactsV2Client.removeDomain(id, domain.id)
        val gone = r is ApiResult.HttpError && r.status == 404 && r.code != null
        if (r is ApiResult.Ok || gone) { checks.remove(domain.id); takeDomains(ArtifactsV2Client.domains(id)) } else failed(r)
    }

    suspend fun reloadDomains() = act { takeDomains(ArtifactsV2Client.domains(id)) }
}

// MARK: - Screen

private const val HOME = ""
private const val ACCESS = "Who can open it"
private const val UPDATES = "Updates"
private const val DOMAIN = "Custom domain"
private const val PREVIEW = "Preview"

/**
 * App settings (layout B, app-settings-2027-01-02): a short list with the current values, and one page each for who can
 * open the app, its updates and its custom domain. Versions, name and icon, and the website form open the web settings.
 * Opened from "App settings" on an app in the Artifacts "Your apps" row. Only the owner sees controls.
 */
@Composable
internal fun AppSettingsScreen(artifactId: String, slug: String, name: String, link: String?, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val auth by AllternitAuth.state.collectAsState()
    val user = (auth as? AuthState.SignedIn)?.account?.userId
    val scope = rememberCoroutineScope()
    val model = remember(artifactId, user) { AppSettingsModel(artifactId) }
    // Kept outside the dialog's own composition so a rotation returns to the same page with the same text.
    var page by rememberSaveable(artifactId) { mutableStateOf(HOME) }
    var hostname by rememberSaveable(artifactId) { mutableStateOf("") }
    var backOn by rememberSaveable(artifactId) { mutableIntStateOf(0) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(model, attempt) { if (user != null) model.load() }
    // A page whose subject is gone (no waiting version any more, or not the owner) goes back to the list.
    val stale = model.phase == AppSettingsModel.Phase.Ready && page != HOME && (model.sharing == null || (page == PREVIEW && model.release?.pending == null))
    LaunchedEffect(stale) { if (stale) page = HOME }

    fun show(next: String) { model.error = null; model.confirmPrivate = false; model.reviewing = false; page = next }
    fun back() { if (model.reviewing) model.reviewing = false else if (page == HOME) onClose() else show(HOME) }
    fun publish(version: Int, approve: JsonObject?) { scope.launch { model.moveTo(version, approve) { backOn = 0; page = HOME } } }

    Dialog(onDismissRequest = ::back, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false, dismissOnClickOutside = false)) {
        // The web settings open in the browser: read the app again when the person comes back.
        val focused = LocalWindowInfo.current.isWindowFocused
        var away by remember { mutableStateOf(false) }
        LaunchedEffect(focused) { if (focused && away) { away = false; attempt++ } }
        val title = page.ifEmpty { "App settings" }
        Column(Modifier.fillMaxSize().background(c.bgPrimary).safeDrawingPadding().semantics { paneTitle = title }.testTag("appSettings")) {
            Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PhoneBackButton("appSettingsBack", ::back)
                Text(title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { heading() })
                if (model.busy) CircularProgressIndicator(Modifier.size(20.dp).semantics { contentDescription = "Saving" }, strokeWidth = 2.dp, color = c.textSecondary)
            }
            val release = model.release
            val sharing = model.sharing
            when {
                auth is AuthState.SignedOut || model.phase == AppSettingsModel.Phase.SignedOut ->
                    SettingsState("Sign in to see app settings", "Close this, sign in with the account that owns the app, then open it again.", "Close", onClose)
                auth is AuthState.Unavailable ->
                    SettingsState("Couldn’t check your sign-in", "Check your connection, then open app settings again.", "Close", onClose)
                model.phase == AppSettingsModel.Phase.Failed ->
                    SettingsState("Couldn’t open app settings", model.failure, "Try again") { attempt++ }
                model.phase == AppSettingsModel.Phase.Loading || release == null -> LibrarySpinner("Loading app settings")
                page == PREVIEW && sharing != null && release.pending != null ->
                    PreviewPage(artifactId, release.pending, release.permissions, model, ::publish)
                else -> Column(
                    Modifier.fillMaxSize().verticalScroll(key(page) { rememberScrollState() }).padding(horizontal = 20.dp).padding(top = 8.dp, bottom = 28.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    val webUrl = ArtifactWeb.appSettingsUrl(artifactId, release.slug ?: slug)
                    val browser = LocalUriHandler.current
                    fun openWeb() {
                        away = runCatching { browser.openUri(webUrl) }.isSuccess
                        model.error = if (away) null else "Couldn’t open the browser. Try again."
                    }
                    when {
                        page == ACCESS && sharing != null -> AccessPage(model, sharing)
                        page == UPDATES && sharing != null -> UpdatesPage(model, release)
                        page == DOMAIN && sharing != null -> DomainPage(model, sharing, hostname, { hostname = it }, ::openWeb) { show(ACCESS) }
                        else -> HomePage(
                            model, release, sharing, release.name ?: name, appAddress(link, release.slug ?: slug), backOn,
                            onOpen = ::show, onWeb = ::openWeb, onPublish = ::publish,
                            onUndo = { version -> scope.launch { model.moveTo(version) { backOn = it } } },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HomePage(
    model: AppSettingsModel, release: AppRelease, sharing: AppSharing?, name: String, address: String, backOn: Int,
    onOpen: (String) -> Unit, onWeb: () -> Unit, onPublish: (Int, JsonObject?) -> Unit, onUndo: (Int) -> Unit,
) {
    val c = AllternitTheme.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            val glyph = release.icon?.takeIf { it.isNotEmpty() && it.codePointCount(0, it.length) <= 2 }
            if (glyph != null) Text(glyph, color = c.textPrimary, fontSize = 18.sp)
            else Icon(painterResource(DesignR.drawable.ph_app_window), null, tint = c.textPrimary, modifier = Modifier.size(20.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(name, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val live = release.live
            Text(
                if (live == null) "Not live yet" else if (live == backOn) "Back on version $live" else "Version $live is live",
                color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("appSettingsLive").semantics { liveRegion = LiveRegionMode.Polite },
            )
        }
        val previous = release.previous
        if (sharing != null && release.canUndo && previous != null) {
            SheetPill("Undo", false, Modifier.width(88.dp), "appSettingsUndo", enabled = !model.busy) { onUndo(previous) }
        }
    }
    SettingsError(model.error)
    val pending = release.pending
    if (sharing != null && pending != null) {
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            PendingVersion(model, pending, release.permissions, !model.busy, { onOpen(PREVIEW) }, onPublish)
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(address.removePrefix("https://"), color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
        CopyPill("Copy", "App link", address)
    }
    if (sharing == null) {
        SettingsNote("Only the owner can change this app’s settings.")
        return
    }
    Column(Modifier.fillMaxWidth()) {
        SettingsRow(ACCESS, accessValue(sharing.visibility), "appSettingsAccess") { onOpen(ACCESS) }
        SettingsRow(UPDATES, updateValue(release.mode), "appSettingsUpdates") { onOpen(UPDATES) }
        SettingsRow(DOMAIN, domainValue(model.domains, sharing.visibility), "appSettingsDomain") { onOpen(DOMAIN) }
        SettingsRow("Versions", versionsValue(release), "appSettingsVersions", web = true, onClick = onWeb)
        SettingsRow("Name and icon", "", "appSettingsIdentity", web = true, onClick = onWeb)
        SettingsRow("Website form", when (model.hasForm) { true -> "On"; false -> "Off"; null -> "" }, "appSettingsForm", web = true, onClick = onWeb)
    }
}

/** The waiting version: Publish, or Review first when it asks for more than the person has approved. */
@Composable
private fun PendingVersion(model: AppSettingsModel, version: Int, permissions: PendingPermissions?, enabled: Boolean, onPreview: (() -> Unit)?, onPublish: (Int, JsonObject?) -> Unit) {
    val c = AllternitTheme.colors
    val review = permissions?.takeIf { it.needsReview }
    if (review != null && model.reviewing) {
        Text("Publish version $version with these new permissions?", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        if (review.added.isEmpty()) SettingsNote(permissionsNote(review))
        review.added.forEach { Text("• $it", color = c.textPrimary, fontSize = 14.sp) }
        if (review.removed.isNotEmpty()) SettingsNote("No longer needs: ${review.removed.joinToString(", ")}.")
        SheetPill("Approve and publish", true, Modifier.fillMaxWidth(), "appSettingsApprove", enabled = enabled) { onPublish(version, review.capabilities) }
        SheetPill("Cancel", false, Modifier.fillMaxWidth(), "appSettingsApproveCancel", enabled = !model.busy) { model.reviewing = false }
        return
    }
    Text("Version $version is ready", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    if (review != null) SettingsNote(permissionsNote(review))
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (onPreview != null) SheetPill("Preview", false, Modifier.weight(1f), "appSettingsPreview", enabled = !model.busy, onClick = onPreview)
        if (review != null) SheetPill("Review", true, Modifier.weight(1f), "appSettingsReview", enabled = enabled) { model.error = null; model.reviewing = true }
        else SheetPill("Publish", true, Modifier.weight(1f), "appSettingsPublish", enabled = enabled) { onPublish(version, permissions?.capabilities) }
    }
}

@Composable
private fun AccessPage(model: AppSettingsModel, sharing: AppSharing) {
    val scope = rememberCoroutineScope()
    SettingsError(model.error)
    Column(Modifier.fillMaxWidth().selectableGroup()) {
        ACCESS_CHOICES.forEach { (value, label) ->
            val allowed = value != "link" || sharing.linkAllowed || sharing.visibility == "link"
            ChoiceRow(label, sharing.visibility == value, !model.busy && allowed, "appSettingsAccess-$value") {
                model.confirmPrivate = false
                scope.launch { model.setAccess(value) }
            }
        }
    }
    if (sharing.visibility == "people") SettingsNote("This app is shared with specific people now.")
    if (!sharing.linkAllowed) SettingsNote(sharing.reason ?: "Link sharing isn’t allowed for this app.")
    if (sharing.visibility == "link" && model.domains?.items?.isNotEmpty() == true) SettingsNote("Your custom domain works only with Anyone with the link.")
    if (model.confirmPrivate) {
        val people = if (sharing.shares.size == 1) "1 invite" else "${sharing.shares.size} invites"
        SettingsNote("Only me removes $people. Those people lose access.")
        HoldButton("Hold to remove access · can't undo", "appSettingsPrivateConfirm", danger = true, enabled = !model.busy, deferDelete = false) {
            scope.launch { model.setAccess("private", confirmed = true) }
        }
        SheetPill("Cancel", false, Modifier.fillMaxWidth(), "appSettingsPrivateCancel", enabled = !model.busy) { model.confirmPrivate = false }
    }
}

@Composable
private fun UpdatesPage(model: AppSettingsModel, release: AppRelease) {
    val scope = rememberCoroutineScope()
    SettingsError(model.error)
    if (release.mode != null) Column(Modifier.fillMaxWidth().selectableGroup()) {
        UPDATE_CHOICES.forEach { (value, label) ->
            ChoiceRow(label, release.mode == value, !model.busy, "appSettingsUpdates-$value") { scope.launch { model.setMode(value) } }
        }
    }
    SettingsNote(updateNote(release.mode))
}

@Composable
private fun DomainPage(model: AppSettingsModel, sharing: AppSharing, hostname: String, onHostname: (String) -> Unit, onWeb: () -> Unit, onAccess: () -> Unit) {
    val scope = rememberCoroutineScope()
    SettingsError(model.error)
    val domains = model.domains
    if (domains == null) {
        SettingsNote(model.domainsFailure ?: "Couldn’t load your domains.")
        SheetPill("Try again", false, Modifier.fillMaxWidth(), "appSettingsDomainRetry", enabled = !model.busy) { scope.launch { model.reloadDomains() } }
        return
    }
    domains.items.forEach { d -> key(d.id) { DomainCard(model, d, domains.target) } }
    when {
        domains.target == null -> SettingsNote("Custom domains are not available yet.")
        sharing.visibility != "link" -> {
            SettingsNote("To use your own domain, set access to Anyone with the link.")
            SheetPill(ACCESS, false, Modifier.fillMaxWidth(), "appSettingsDomainAccess", onClick = onAccess)
        }
        !domains.ready -> {
            SettingsNote("Turn on this app’s website first, in the web settings.")
            SheetPill("Open web settings", false, Modifier.fillMaxWidth(), "appSettingsDomainWeb", onClick = onWeb)
        }
        domains.items.size < 5 -> {
            val c = AllternitTheme.colors
            val label = if (domains.items.isEmpty()) "Domain" else "Add another domain"
            fun submit() {
                val host = cleanHostname(hostname)
                if (host == null) model.error = "Enter a full address, like www.example.com."
                else scope.launch { model.connect(host) { onHostname("") } }
            }
            Text(label, color = c.textSecondary, fontSize = 13.sp)
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(horizontal = 14.dp), contentAlignment = Alignment.CenterStart) {
                if (hostname.isEmpty()) Text("www.example.com", color = c.textTertiary, fontSize = 16.sp)
                BasicTextField(
                    hostname, { onHostname(it.take(240)) }, singleLine = true, enabled = !model.busy,
                    textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp), cursorBrush = SolidColor(c.textPrimary),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { if (hostname.isNotBlank() && !model.busy) submit() }),
                    modifier = Modifier.fillMaxWidth().padding(vertical = 13.dp).testTag("appSettingsDomainField").semantics { contentDescription = label },
                )
            }
            SheetPill("Connect", true, Modifier.fillMaxWidth(), "appSettingsDomainConnect", enabled = !model.busy && hostname.isNotBlank(), onClick = ::submit)
        }
    }
}

@Composable
private fun DomainCard(model: AppSettingsModel, d: AppDomain, target: String?) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var removing by remember { mutableStateOf(false) }
    val connected = d.status == "active"
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(d.hostname, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
            Row(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Box(Modifier.size(7.dp).clip(CircleShape).background(if (connected) AllternitStatic.StatusSuccess else AllternitStatic.StatusWarning))
                Text(domainStatus(d.status), color = c.textSecondary, fontSize = 13.sp)
            }
        }
        domainDetail(d.status)?.let { SettingsNote(it) }
        if (!connected) {
            SettingsNote("Add these two records where you bought the domain. Leave your email records alone.")
            SettingsNote("If this address already shows a website, it will switch to your app.")
            val check = model.checks[d.id]
            DnsRecord("TXT", d.txtName, d.txtValue, check?.txt)
            if (target != null) DnsRecord("CNAME", d.hostname, target, check?.cname)
        }
        if (removing) {
            SettingsNote("${d.hostname} stops showing your app. The app and its own link stay.")
            HoldButton("Hold to remove · can't undo", "appSettingsDomainRemoveConfirm", danger = true, enabled = !model.busy, deferDelete = false) { scope.launch { model.remove(d) } }
            SheetPill("Cancel", false, Modifier.fillMaxWidth(), "appSettingsDomainRemoveCancel", enabled = !model.busy) { removing = false }
        } else Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            if (connected) CopyPill("Copy link", "App link", "https://${d.hostname}", Modifier.weight(1f))
            else SheetPill("Check DNS", false, Modifier.weight(1f), "appSettingsDomainCheck", enabled = !model.busy) { scope.launch { model.check(d) } }
            Box(
                Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).testTag("appSettingsDomainRemove")
                    .clickable(enabled = !model.busy, role = Role.Button, onClickLabel = "Remove ${d.hostname}") { removing = true },
                contentAlignment = Alignment.Center,
            ) { Text("Remove", color = errorInk(), fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
        }
    }
}

@Composable
private fun DnsRecord(type: String, name: String, value: String, found: String?) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 4.dp)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 40.dp).padding(end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Type", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.width(52.dp))
            Text(type, color = c.textPrimary, fontSize = 13.sp, fontFamily = FontFamily.Monospace, modifier = Modifier.weight(1f))
            if (found != null) Text(recordFound(found), color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.semantics {
                contentDescription = "$type record: ${recordFound(found)}"
                liveRegion = LiveRegionMode.Polite
            })
        }
        listOf("Name" to name, "Value" to value).forEach { (label, text) ->
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(label, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.width(52.dp))
                Text(text, color = c.textPrimary, fontSize = 13.sp, fontFamily = FontFamily.Monospace, modifier = Modifier.weight(1f).padding(vertical = 6.dp))
                val (copied, copy) = rememberCopy("$type $label", text)
                Box(
                    Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = copy)
                        .semantics { contentDescription = if (copied) "Copied" else "Copy $type ${label.lowercase()}" },
                    contentAlignment = Alignment.Center,
                ) { Icon(painterResource(if (copied) DesignR.drawable.ph_check else DesignR.drawable.ph_copy), null, tint = c.textSecondary, modifier = Modifier.size(18.dp)) }
            }
        }
    }
}

/** The waiting version as it will look, with Publish under it. The live app does not change until then. */
@Composable
private fun PreviewPage(artifactId: String, version: Int, permissions: PendingPermissions?, model: AppSettingsModel, onPublish: (Int, JsonObject?) -> Unit) {
    val dark = AllternitTheme.colors.bgPrimary.luminance() < 0.5f
    var artifact by remember(version) { mutableStateOf<ArtifactV2?>(null) }
    var failure by remember(version) { mutableStateOf<String?>(null) }
    var attempt by remember(version) { mutableIntStateOf(0) }
    LaunchedEffect(version, attempt) {
        failure = null
        val latest = ArtifactsV2Client.get(artifactId)
        val record = (latest as? ApiResult.Ok)?.value
        val shown = if (record == null) latest else ArtifactsV2Client.showing(record, version)
        artifact = (shown as? ApiResult.Ok)?.value
        if (artifact == null) failure = artifactError(shown)
    }
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            val ready = artifact
            val failed = failure
            when {
                ready != null -> ArtifactBody(ready, dark)
                failed != null -> SettingsState("Couldn’t load version $version", failed, "Try again") { attempt++ }
                else -> LibrarySpinner("Loading version $version")
            }
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SettingsError(model.error)
            PendingVersion(model, version, permissions, !model.busy && artifact != null, null, onPublish)
        }
    }
}

// MARK: - Parts

@Composable
private fun SettingsRow(title: String, value: String, tag: String, web: Boolean = false, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
        Row(
            Modifier.fillMaxWidth().clickable(role = Role.Button, onClickLabel = if (web) "Open in your browser" else "Change", onClick = onClick)
                .heightIn(min = 56.dp).padding(vertical = 8.dp).testTag(tag),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            if (value.isNotEmpty()) Text(value, color = c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.End, modifier = Modifier.weight(1f))
            Icon(painterResource(if (web) DesignR.drawable.ph_arrow_square_out else DesignR.drawable.ph_caret_right), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
        }
    }
}

@Composable
private fun ChoiceRow(title: String, selected: Boolean, enabled: Boolean, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
        Row(
            Modifier.fillMaxWidth().selectable(selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
                .heightIn(min = 56.dp).padding(vertical = 8.dp).testTag(tag),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(title, color = if (enabled || selected) c.textPrimary else c.textTertiary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            if (selected) Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.textPrimary, modifier = Modifier.size(18.dp))
        }
    }
}

/** True for a moment after a copy, and the copy itself. */
@Composable
private fun rememberCopy(label: String, text: String): Pair<Boolean, () -> Unit> {
    val context = LocalContext.current
    var copies by remember(text) { mutableIntStateOf(0) }
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(text, copies) { if (copies > 0) { copied = true; delay(1_500); copied = false } }
    val copy: () -> Unit = { copyText(context, label, text); copies += 1 }
    return Pair(copied, copy)
}

@Composable
private fun CopyPill(title: String, label: String, text: String, modifier: Modifier = Modifier.width(96.dp)) {
    val (copied, copy) = rememberCopy(label, text)
    SheetPill(if (copied) "Copied" else title, false, modifier.semantics { liveRegion = LiveRegionMode.Polite }, "appSettingsCopy", onClick = copy)
}

/** Readable red text on both themes; the plain status red is too light on white. */
@Composable
private fun errorInk() = lerp(AllternitStatic.StatusError, AllternitTheme.colors.textPrimary, 0.35f)

@Composable
private fun SettingsError(text: String?) {
    if (text != null) Text(text, color = errorInk(), fontSize = 13.sp, modifier = Modifier.testTag("appSettingsError").semantics { liveRegion = LiveRegionMode.Assertive })
}

@Composable
private fun SettingsNote(text: String) = Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)

@Composable
private fun SettingsState(title: String, message: String, action: String, onAction: () -> Unit) {
    FriendlyState(FriendlyStyle.Empty, title, message, actionTitle = action, onAction = onAction, modifier = Modifier.testTag("appSettingsState")) {
        Icon(painterResource(DesignR.drawable.ph_app_window), null, tint = AllternitTheme.colors.textSecondary)
    }
}
