package com.allternit.feature.computer

import android.content.Context
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.api.gen.AllternitApi
import com.allternit.core.api.gen.ControlGrant
import com.allternit.core.api.gen.ControlOverview
import com.allternit.core.api.gen.ControlPlace
import com.allternit.core.api.gen.ControlRequestBody
import com.allternit.core.api.gen.ControlRequestItem
import com.allternit.core.api.gen.ControlScope
import com.allternit.core.api.gen.ControlTool
import com.allternit.core.api.gen.ControlWakeBody
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.openUrlExternally
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.util.Date

/*
 * Control on the phone (handoffs/remote-access-ref-2026-12-15 phone.jsx; iOS ControlView): health tiles, Requests with
 * Allow / Decline, places, then the kinds. People, Accounts & subs and Tools open as native lists; the role editor opens
 * web Control in a Custom Tab (a place tree by kind matrix does not fit a phone). Reached from ACI › Computers.
 *
 * Every route here is the Control contract (platform #3912, app-v1.yaml tag Control). Until the server has it, the
 * routes answer 404: the screen then shows one calm line and the kinds that work without it, never an error wall.
 */

// ---- Data ----

/** One Control read: the value, the route is not on this server yet (404/405/501), or a plain-words failure. */
internal sealed interface ControlLoad<out T> {
    data class Ok<T>(val value: T) : ControlLoad<T>
    data object Unavailable : ControlLoad<Nothing>
    data class Failed(val message: String) : ControlLoad<Nothing>
}

internal fun <T> ApiResult<T>.toControl(doing: String): ControlLoad<T> = when (this) {
    is ApiResult.Ok -> ControlLoad.Ok(value)
    is ApiResult.HttpError -> when {
        status == 404 || status == 405 || status == 501 -> ControlLoad.Unavailable
        status == 401 -> ControlLoad.Failed("Sign in to Allternit to $doing.")
        status == 403 && code == "ask_required" -> ControlLoad.Failed("Ask the owner first.")
        status == 403 -> ControlLoad.Failed("You don't have the rights to $doing.")
        status in 502..504 -> ControlLoad.Failed("Allternit isn't responding. Try again.")
        else -> ControlLoad.Failed(message?.takeIf { it.isNotBlank() } ?: "Couldn't $doing. Try again.")
    }
    is ApiResult.Network -> ControlLoad.Failed("You're offline. Check your connection and try again.")
    is ApiResult.Decode -> ControlLoad.Failed("This app needs an update to $doing.")
}

/** The answer to a button (Allow, Decline, Stop, Send request, Wake): null = done, else the line to show. */
internal fun ApiResult<*>.actionError(doing: String, notLive: String): String? = when (this) {
    is ApiResult.Ok -> null
    is ApiResult.HttpError -> when {
        status == 405 || status == 501 -> notLive
        status == 404 && (code == null || code == "not_found") && message.isNullOrBlank() -> notLive
        status == 404 || status == 409 -> message?.takeIf { it.isNotBlank() } ?: "This changed. Pull to refresh."
        status == 401 -> "Sign in to Allternit to $doing."
        status == 403 && code == "ask_required" -> "Ask the owner first."
        status == 403 -> message?.takeIf { it.isNotBlank() } ?: "You don't have the rights to $doing."
        status in 502..504 -> "Allternit isn't responding. Try again."
        else -> message?.takeIf { it.isNotBlank() } ?: "Couldn't $doing. Try again."
    }
    is ApiResult.Network -> "You're offline. Nothing was changed."
    is ApiResult.Decode -> null // The call went through; only the answer's shape is newer than this build.
}

internal data class ControlPerson(val name: String, val detail: String, val pending: Boolean)
internal data class ControlSub(val name: String, val detail: String, val ok: Boolean)

/** The Control calls (generated client, contracts/mobile-api) plus the existing People and Connections routes. */
internal object ControlApi {
    private val api by lazy { AllternitApi(LibraryNet.okHttp, LibraryNet.config) }

    suspend fun overview(): ControlLoad<ControlOverview> = api.getControlOverview().toControl("load Control")
    suspend fun requests(): ControlLoad<List<ControlRequestItem>> = when (val r = api.listControlRequests().toControl("load requests")) {
        is ControlLoad.Ok -> ControlLoad.Ok(r.value.requests)
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }
    suspend fun tools(): ControlLoad<List<ControlTool>> = when (val r = api.listControlTools().toControl("load tools")) {
        is ControlLoad.Ok -> ControlLoad.Ok(r.value.tools)
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }

    suspend fun allow(computerId: String, handoffId: String) = api.acceptComputerControlHandoff(computerId, handoffId)
    suspend fun decline(computerId: String, handoffId: String) = api.declineComputerControlHandoff(computerId, handoffId)
    suspend fun stop(computerId: String, grantId: String) = api.stopComputerControlGrant(computerId, grantId)
    suspend fun ask(computerId: String, body: ControlRequestBody) = api.requestComputerControl(computerId, body)
    suspend fun wake(computerId: String) = api.wakeComputer(computerId, ControlWakeBody())

    /** People: every workspace's members (`GET /workspaces/:id/members`) and pending invites (`…/invites`). */
    suspend fun people(): ControlLoad<List<ControlPerson>> {
        val spaces = when (val r = LibraryNet.get("workspaces").toControl("load people")) {
            is ControlLoad.Ok -> r.value.listUnder("workspaces")
            is ControlLoad.Failed -> return r
            ControlLoad.Unavailable -> return ControlLoad.Unavailable
        }
        val out = mutableListOf<ControlPerson>()
        for (ws in spaces) {
            val id = ws.str("id") ?: continue
            val place = ws.str("name") ?: "Workspace"
            (LibraryNet.get("workspaces/${LibraryNet.escape(id)}/members") as? ApiResult.Ok)?.value.listUnder("members").forEach { m ->
                val who = m.str("name") ?: m.str("display_name") ?: m.str("email") ?: m.str("agent_id")?.let { "Agent" } ?: "Member"
                out += ControlPerson(who, listOfNotNull(m.str("role")?.replaceFirstChar { it.uppercase() }, place).joinToString(" · "), pending = false)
            }
            (LibraryNet.get("workspaces/${LibraryNet.escape(id)}/invites") as? ApiResult.Ok)?.value.listUnder("invites").forEach { i ->
                out += ControlPerson(i.str("email") ?: "Invite", listOfNotNull("Invited", i.str("role"), place).joinToString(" · "), pending = true)
            }
        }
        return ControlLoad.Ok(out)
    }

    /** Accounts & subs: the account's connections (`GET {cloud}/api/v1/connections`, the connect kit's rows). */
    suspend fun subs(): ControlLoad<List<ControlSub>> = when (val r = LibraryNet.cloud("GET", "connections").toControl("load your accounts")) {
        is ControlLoad.Ok -> ControlLoad.Ok(r.value.listUnder("connections").mapNotNull { o ->
            val id = o.str("id") ?: return@mapNotNull null
            val state = o.str("state").orEmpty()
            val name = id.split('-', '_').joinToString(" ") { it.replaceFirstChar { ch -> ch.uppercase() } }
            ControlSub(name, listOfNotNull(o.str("group")?.replaceFirstChar { it.uppercase() }, o.str("found") ?: state.ifEmpty { null }).joinToString(" · "),
                ok = state == "connected" || state == "ready" || state == "on")
        })
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }
}

/** Web Control (`ai.allternit.com/shell?view=control`) in a Custom Tab: the role editor and anything that needs a wide screen. */
internal fun openWebControl(context: Context, query: String = "") {
    val url = AppsShelfLinks.WEB_ORIGIN + "/shell?view=control" + query
    runCatching { CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(context, Uri.parse(url)) }
        .onFailure { openUrlExternally(context, url) }
}

internal fun durationLabel(secs: Long?): String? = when (secs) {
    null -> null
    900L -> "15 minutes"
    1800L -> "30 minutes"
    3600L -> "1 hour"
    7200L -> "2 hours"
    else -> if (secs >= 3600) "${secs / 3600} h" else "${secs / 60} minutes"
}

internal fun scopesLabel(scopes: List<ControlScope>?): String? = scopes.orEmpty().mapNotNull {
    when (it) {
        ControlScope.Input -> "Mouse and keyboard"
        ControlScope.Terminal -> "Terminal"
        ControlScope.Files -> "Files"
        ControlScope.Unknown -> null
    }
}.takeIf { it.isNotEmpty() }?.joinToString(", ")

internal fun clockTime(iso: String?): String? {
    val ms = parseTime(iso).takeIf { it > 0 } ?: return null
    return DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(ms))
}

// ---- Screen ----

private enum class ControlPage { Home, People, Subs, Tools }

/** Control (phone.jsx "Control on the phone"). [devices] fill the Computers tile and name computers in Requests; Back returns to Computers. */
@Composable
internal fun ControlScreen(devices: List<AciDevice>?, onBack: () -> Unit) {
    var page by remember { mutableStateOf(ControlPage.Home) }
    when (page) {
        ControlPage.People -> ControlListPage("People", "aciControlPeople", { page = ControlPage.Home }, load = { ControlApi.people() }) { p ->
            ControlListRow(p.name, p.detail, if (p.pending) "Pending" else null, "aciControlPersonRow")
        }
        ControlPage.Subs -> ControlListPage("Accounts & subs", "aciControlSubs", { page = ControlPage.Home }, load = { ControlApi.subs() }) { s ->
            ControlListRow(s.name, s.detail, null, "aciControlSubRow", dot = if (s.ok) AllternitStatic.StatusSuccess else null)
        }
        ControlPage.Tools -> ControlListPage("Tools & connections", "aciControlTools", { page = ControlPage.Home }, load = { ControlApi.tools() }, grouped = { t -> toolGroup(t.kind) }) { t ->
            val used = t.usedBy?.takeIf { it.isNotEmpty() }?.let { "Used by " + it.joinToString(", ") }
            val last = t.lastUsedAt?.let { parseTime(it).takeIf { ms -> ms > 0 } }?.let { "last used " + relativeTime(it) }
            ControlListRow(t.name, listOfNotNull(t.status.replaceFirstChar { it.uppercase() }, used, last).joinToString(" · "), null, "aciControlToolRow")
        }
        ControlPage.Home -> ControlHome(devices, onBack, onOpen = { page = it })
    }
}

private fun toolGroup(kind: String) = when (kind) {
    "connector" -> "Connectors"
    "mcp" -> "MCP servers"
    "secret" -> "Keys & secrets"
    "ssh_host" -> "SSH hosts"
    "extension" -> "Browser extension"
    else -> "Other"
}

@Composable
private fun ControlHome(devices: List<AciDevice>?, onBack: () -> Unit, onOpen: (ControlPage) -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var overview by remember { mutableStateOf<ControlLoad<ControlOverview>?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(attempt) { overview = null; overview = ControlApi.overview() }
    val requests = rememberControlRequests()
    BackHandler { onBack() }
    AciFullPage {
        Column(Modifier.fillMaxSize()) {
            AciTopBar("Control", "Computers", onBack)
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 40.dp).testTag("aciControl")) {
                Text("Control", color = c.textPrimary, fontSize = 24.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.4).sp,
                    modifier = Modifier.padding(bottom = 12.dp).semantics { heading() })
                val ov = (overview as? ControlLoad.Ok)?.value
                val pending = (requests.load as? ControlLoad.Ok)?.value.orEmpty()
                // Tiles: always drawn from what this phone has (devices) and what the server adds when it has Control.
                val online = devices?.count { it.isOnline }
                val total = devices?.size
                val computerNote = ov?.needsAttention?.firstOrNull { it.kind == "computer" }?.title
                val botCount = ov?.places?.sumOf { it.counts["bot"] ?: 0L }
                val botNote = ov?.needsAttention?.firstOrNull { it.kind == "bot" }?.title
                val subNote = ov?.needsAttention?.firstOrNull { it.kind == "sub" }
                val needYou = pending.size + (ov?.needsAttention?.count { it.kind != "computer" && it.kind != "bot" && it.kind != "sub" } ?: 0)
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ControlTile(DesignR.drawable.ph_tray, if (needYou == 0) "All clear" else "$needYou need you",
                            pending.firstOrNull()?.let { askLine(it, devices) } ?: "Nothing is waiting", null, warn = needYou > 0, tag = "aciControlTileNeedYou",
                            modifier = Modifier.weight(1f).fillMaxHeight())
                        ControlTile(DesignR.drawable.ph_desktop, "Computers",
                            if (online != null && total != null) "$online of $total online" else "Loading…", computerNote, warn = computerNote != null,
                            tag = "aciControlTileComputers", modifier = Modifier.weight(1f).fillMaxHeight(), onClick = onBack)
                    }
                    Row(Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ControlTile(DesignR.drawable.ph_users_three, "Bots", botCount?.let { "$it in your places" } ?: "In your places", botNote, warn = botNote != null,
                            tag = "aciControlTileBots", modifier = Modifier.weight(1f).fillMaxHeight())
                        ControlTile(DesignR.drawable.ph_credit_card, subNote?.title ?: "Accounts & subs", subNote?.detail ?: "Your linked plans", null, warn = subNote != null,
                            tag = "aciControlTileSubs", modifier = Modifier.weight(1f).fillMaxHeight(), onClick = { onOpen(ControlPage.Subs) })
                    }
                }

                ControlRequestsSection(requests, devices, Modifier.padding(top = 20.dp))

                when (val o = overview) {
                    null -> Row(Modifier.padding(vertical = 20.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        Text("Loading places…", color = c.textSecondary, fontSize = 14.sp)
                    }
                    ControlLoad.Unavailable -> FriendlyState(
                        FriendlyStyle.Empty, "Places and health aren't on your server yet",
                        "They show here after your Allternit server updates. Your computers, people and tools work as before.",
                        Modifier.padding(vertical = 16.dp).testTag("aciControlNotLive"), art = EmptyArtKind.ConnectScene,
                    ) { }
                    is ControlLoad.Failed -> Column(Modifier.padding(vertical = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(o.message, color = c.textSecondary, fontSize = 14.sp)
                        AciPillButton("Try again", "aciControlRetry") { attempt++ }
                    }
                    is ControlLoad.Ok -> {
                        if (o.value.health.isNotEmpty()) {
                            ControlSectionTitle("Health")
                            HealthStrip(o.value.health)
                        }
                        if (o.value.needsAttention.isNotEmpty()) {
                            ControlSectionTitle("Needs attention")
                            o.value.needsAttention.forEach { a ->
                                ControlListRow(a.title, a.detail, a.action.takeIf { it.isNotBlank() }, "aciControlAttentionRow")
                            }
                        }
                        ControlSectionTitle("Places")
                        if (o.value.places.isEmpty()) Text("No places yet. Make one in Control on the web.", color = c.textSecondary, fontSize = 14.sp)
                        o.value.places.forEach { PlaceCard(it) }
                    }
                }

                ControlSectionTitle("Kinds")
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp)) {
                    KindRow(DesignR.drawable.ph_desktop, "Computers", if (online != null && total != null) "$online of $total online" else null, "aciControlKindComputers", onClick = onBack)
                    KindRow(DesignR.drawable.ph_users_three, "People", "Members and invites", "aciControlKindPeople") { onOpen(ControlPage.People) }
                    KindRow(DesignR.drawable.ph_credit_card, "Accounts & subs", "Plans and linked accounts", "aciControlKindSubs") { onOpen(ControlPage.Subs) }
                    KindRow(DesignR.drawable.ph_plugs_connected, "Tools & connections", "Connectors, MCP, keys, SSH", "aciControlKindTools") { onOpen(ControlPage.Tools) }
                    KindRow(DesignR.drawable.ph_shield, "Roles and rights", "Opens Control on the web", "aciControlKindRoles", divider = false) {
                        openWebControl(context, "&kind=people&tab=roles")
                    }
                }
            }
        }
    }
}

private fun askLine(r: ControlRequestItem, devices: List<AciDevice>?): String {
    val who = r.requesterName?.takeIf { it.isNotBlank() } ?: "Someone"
    val what = r.computerId?.let { id -> devices?.firstOrNull { it.id == id }?.displayName }
    return when (r.kind) {
        "pairing" -> "$who wants to pair"
        "agent_approval" -> "$who needs an approval"
        else -> if (what != null) "$who wants $what" else "$who asks for control"
    }
}

@Composable
private fun ControlSectionTitle(text: String) {
    Text(text.uppercase(), color = AllternitTheme.colors.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.6.sp,
        modifier = Modifier.padding(top = 22.dp, bottom = 8.dp).semantics { heading() })
}

@Composable
private fun ControlTile(icon: Int, title: String, value: String, detail: String?, warn: Boolean, tag: String, modifier: Modifier, onClick: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(22.dp)
    Column(
        modifier.clip(shape).background(c.bgPrimary)
            .border(1.dp, if (warn) AllternitStatic.StatusWarning.copy(alpha = 0.45f) else c.borderSubtle, shape)
            .then(if (onClick != null) Modifier.clickable(onClickLabel = title) { onClick() } else Modifier)
            .padding(14.dp).testTag(tag),
    ) {
        Icon(painterResource(icon), null, tint = if (warn) AllternitStatic.StatusWarning else c.textSecondary, modifier = Modifier.size(18.dp))
        Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 8.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(value, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (detail != null) Text(detail, color = c.textTertiary, fontSize = 11.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

/** The 48 health buckets as thin bars: good, degraded, bad; a negative or missing value is "no data". */
@Composable
private fun HealthStrip(values: List<Double>) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { }.testTag("aciControlHealth"), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        values.forEach { v ->
            val color = when {
                v.isNaN() || v < 0 -> c.fillNeutral
                v >= 0.95 -> AllternitStatic.StatusSuccess
                v >= 0.7 -> AllternitStatic.StatusWarning
                else -> AllternitStatic.StatusError
            }
            Box(Modifier.weight(1f).height(10.dp).clip(RoundedCornerShape(2.dp)).background(color.copy(alpha = if (color == c.fillNeutral) 1f else 0.85f)))
        }
    }
}

/** Item kind → (one, many), in the order a place card lists them. */
private val COUNT_ORDER = listOf(
    "computer" to ("computer" to "computers"), "bot" to ("bot" to "bots"), "agent_run" to ("agent run" to "agent runs"),
    "phone" to ("phone" to "phones"), "person" to ("person" to "people"), "sub" to ("sub" to "subs"), "tool" to ("tool" to "tools"),
)

@Composable
private fun PlaceCard(p: ControlPlace) {
    val c = AllternitTheme.colors
    val line = COUNT_ORDER.mapNotNull { (k, words) ->
        val n = p.counts[k] ?: return@mapNotNull null
        if (n == 0L) null else "$n " + if (n == 1L) words.first else words.second
    }.joinToString(" · ").ifEmpty { "Empty" }
    Row(
        Modifier.padding(bottom = 8.dp).fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(c.bgPrimary)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(18.dp)).padding(12.dp).testTag("aciControlPlace"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
            Icon(painterResource(DesignR.drawable.ph_buildings), null, tint = c.textPrimary, modifier = Modifier.size(15.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(p.name, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(line, color = c.textTertiary, fontSize = 11.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun KindRow(icon: Int, title: String, sub: String?, tag: String, divider: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(onClickLabel = "Open $title") { onClick() }.padding(vertical = 10.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            if (sub != null) Text(sub, color = c.textTertiary, fontSize = 12.5.sp)
        }
        Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(13.dp))
    }
    if (divider) Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
}

@Composable
internal fun ControlListRow(title: String, detail: String, badge: String?, tag: String, dot: Color? = null) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(vertical = 10.dp).testTag(tag), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (dot != null) Box(Modifier.size(8.dp).clip(CircleShape).background(dot))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (detail.isNotBlank()) Text(detail, color = c.textTertiary, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        if (badge != null) Text(badge, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.clip(CircleShape).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 4.dp))
    }
    Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
}

/** A native list page (People, Accounts & subs, Tools): loading, not-on-this-server, failed with Try again, empty, rows. */
@Composable
private fun <T> ControlListPage(
    title: String, tag: String, onBack: () -> Unit, load: suspend () -> ControlLoad<List<T>>,
    grouped: ((T) -> String)? = null, row: @Composable (T) -> Unit,
) {
    val c = AllternitTheme.colors
    var state by remember { mutableStateOf<ControlLoad<List<T>>?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(attempt) { state = null; state = load() }
    BackHandler { onBack() }
    AciFullPage {
        Column(Modifier.fillMaxSize()) {
            AciTopBar(title, "Control", onBack)
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp).testTag(tag)) {
                when (val s = state) {
                    null -> CircularProgressIndicator(Modifier.padding(24.dp).size(22.dp), strokeWidth = 2.dp)
                    ControlLoad.Unavailable -> FriendlyState(FriendlyStyle.Empty, "Not on your server yet",
                        "$title shows here after your Allternit server updates.", Modifier.padding(24.dp), art = EmptyArtKind.ConnectScene) { }
                    is ControlLoad.Failed -> FriendlyState(FriendlyStyle.Error, "Couldn't load $title", s.message, Modifier.padding(24.dp),
                        actionTitle = "Try again", onAction = { attempt++ }) { Icon(painterResource(DesignR.drawable.ph_warning), null, tint = AllternitStatic.StatusError) }
                    is ControlLoad.Ok -> if (s.value.isEmpty()) {
                        FriendlyState(FriendlyStyle.Empty, "Nothing here yet", "", Modifier.padding(24.dp), art = EmptyArtKind.Search) { }
                    } else if (grouped != null) {
                        s.value.groupBy(grouped).forEach { (g, rows) ->
                            ControlSectionTitle(g)
                            rows.forEach { row(it) }
                        }
                    } else s.value.forEach { row(it) }
                }
                Spacer(Modifier.height(32.dp))
            }
        }
    }
}

// ---- Requests (shared with ACI › Computers) ----

/** The pending requests, re-read every 20 s while shown, plus each row's in-flight and answered state. */
internal class ControlRequestsState {
    var load by mutableStateOf<ControlLoad<List<ControlRequestItem>>?>(null)
    val busy = mutableStateListOf<String>()
    /** Allowed rows keep showing "Allowed until …" with Stop until the next read drops them. */
    val allowed = mutableStateMapOf<String, ControlGrant>()
    val errors = mutableStateMapOf<String, String>()
    var reload by mutableIntStateOf(0)
}

@Composable
internal fun rememberControlRequests(): ControlRequestsState {
    val s = remember { ControlRequestsState() }
    LaunchedEffect(s.reload) {
        while (true) {
            val next = ControlApi.requests()
            s.load = next
            if (next is ControlLoad.Unavailable) break // Not on this server: no polling.
            delay(20_000)
        }
    }
    return s
}

/**
 * Requests (phone.jsx lock-screen card, in the app): "<who> asks to control <computer>", For / Why / Can, Decline and Allow.
 * Allow turns the row into "Allowed until 10:11 · Stop any time". Hidden while empty or not on this server.
 */
@Composable
internal fun ControlRequestsSection(s: ControlRequestsState, devices: List<AciDevice>?, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val rows = (s.load as? ControlLoad.Ok)?.value.orEmpty()
    if (rows.isEmpty()) return
    Column(modifier.fillMaxWidth().testTag("aciControlRequests"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text("Requests", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
        rows.forEach { r ->
            val who = r.requesterName?.takeIf { it.isNotBlank() } ?: "Someone"
            val computer = r.computerId?.let { id -> devices?.firstOrNull { it.id == id }?.displayName }
            val title = when (r.kind) {
                "pairing" -> "$who wants to pair a computer"
                "agent_approval" -> "$who needs your approval"
                else -> if (computer != null) "$who asks to control $computer" else "$who asks to control a computer"
            }
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(24.dp))
                    .padding(16.dp).semantics { liveRegion = LiveRegionMode.Polite }.testTag("aciControlRequestRow"),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.size(28.dp).clip(RoundedCornerShape(7.dp)).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                        Text(who.take(1).uppercase(), color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                    }
                    Column(Modifier.weight(1f)) {
                        Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        Text(listOfNotNull(r.requesterRole, r.place, parseTime(r.askedAt).takeIf { it > 0 }?.let { relativeTime(it) }).joinToString(" · "),
                            color = c.textTertiary, fontSize = 11.5.sp)
                    }
                }
                listOfNotNull(
                    durationLabel(r.durationSecs)?.let { "For" to it },
                    r.reason?.takeIf { it.isNotBlank() }?.let { "Why" to it },
                    scopesLabel(r.scopes)?.let { "Can" to it },
                ).forEach { (k, v) ->
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(k, color = c.textTertiary, fontSize = 12.5.sp, modifier = Modifier.width(52.dp))
                        Text(v, color = c.textPrimary, fontSize = 12.5.sp, modifier = Modifier.weight(1f))
                    }
                }
                s.errors[r.id]?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.5.sp) }
                val grant = s.allowed[r.id]
                val cid = r.computerId
                when {
                    grant != null -> Row(
                        Modifier.padding(top = 8.dp).fillMaxWidth().clip(CircleShape).background(AllternitStatic.StatusSuccess.copy(alpha = 0.14f))
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Allowed until ${clockTime(grant.endsAt) ?: "the time ends"}", color = AllternitStatic.StatusSuccess, fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                        Text("Stop", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clip(CircleShape).clickable(onClickLabel = "Stop control") {
                                scope.launch {
                                    val err = ControlApi.stop(grant.computerId, grant.id).actionError("stop it", "Stop isn't on your server yet.")
                                    if (err == null) { s.allowed.remove(r.id); Haptics.perform(view, Haptics.Kind.Success); s.reload++ } else s.errors[r.id] = err
                                }
                            }.padding(horizontal = 8.dp, vertical = 4.dp).testTag("aciControlStop"))
                    }
                    r.kind == "control" && cid != null -> Row(Modifier.padding(top = 8.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val busy = r.id in s.busy
                        fun answer(allow: Boolean) {
                            if (busy) return
                            s.busy += r.id
                            s.errors.remove(r.id)
                            scope.launch {
                                val notLive = "Allow and Decline aren't on your server yet."
                                if (allow) {
                                    when (val res = ControlApi.allow(cid, r.id)) {
                                        is ApiResult.Ok -> {
                                            res.value.grant?.let { s.allowed[r.id] = it } ?: s.reload++
                                            Haptics.perform(view, Haptics.Kind.Success)
                                        }
                                        else -> res.actionError("allow it", notLive)?.let { s.errors[r.id] = it } ?: s.reload++
                                    }
                                } else {
                                    val err = ControlApi.decline(cid, r.id).actionError("decline it", notLive)
                                    if (err == null) { Toast.makeText(context, "Declined", Toast.LENGTH_SHORT).show(); s.reload++ } else s.errors[r.id] = err
                                }
                                s.busy -= r.id
                            }
                        }
                        Box(
                            Modifier.weight(1f).heightIn(min = 44.dp).clip(CircleShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CircleShape)
                                .clickable(enabled = !busy, onClickLabel = "Decline") { answer(false) }.testTag("aciControlDecline"),
                            contentAlignment = Alignment.Center,
                        ) { Text("Decline", color = c.textPrimary, fontSize = 13.5.sp, fontWeight = FontWeight.Medium) }
                        Box(
                            Modifier.weight(1f).heightIn(min = 44.dp).clip(CircleShape).background(c.accentPrimary)
                                .clickable(enabled = !busy, onClickLabel = "Allow") { answer(true) }.testTag("aciControlAllow"),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (busy) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.onAccent)
                            else Text("Allow", color = c.onAccent, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold)
                        }
                    }
                    // Pairing asks and agent approvals are answered where their details are (web Control's Requests).
                    else -> AciPillButton("Review", "aciControlReview", label = "Review in Control on the web") { openWebControl(context, "&kind=requests") }
                }
            }
        }
    }
}
