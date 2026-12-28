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
import androidx.compose.ui.semantics.contentDescription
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
import com.allternit.core.api.gen.ComputerSession
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiJson
import com.allternit.core.api.launchDeleteBound
import com.allternit.core.rfb.ComputerRoute
import com.allternit.core.rfb.ComputersApi
import com.allternit.core.rfb.ScreenAnswer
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
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.arr
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.IOException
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

/** A pairing ask's phone and the six digits it shows (to compare before Allow). */
internal data class PairingAsk(val phoneId: String, val code: String?, val platform: String?)
internal data class ControlRequests(val items: List<ControlRequestItem>, val pairing: Map<String, PairingAsk>)

/** "482 913": the code grouped the way the phone shows it. */
internal fun pairCodeLabel(code: String) = code.take(3) + " " + code.drop(3)

internal data class ControlPerson(val name: String, val detail: String, val pending: Boolean)
internal data class ControlSub(val name: String, val detail: String, val ok: Boolean)

/** The Control calls (generated client, contracts/mobile-api) plus the existing People and Connections routes. */
internal object ControlApi {
    private val api by lazy { AllternitApi(LibraryNet.okHttp, LibraryNet.config) }

    suspend fun overview(): ControlLoad<ControlOverview> = api.getControlOverview().toControl("load Control")
    /**
     * `GET /control/requests`, read as JSON so a pairing ask keeps `phone_id` and `code` (A3 fields the generated
     * [ControlRequestItem] does not carry yet). Each row still decodes through the generated model.
     */
    suspend fun requests(): ControlLoad<ControlRequests> = when (val r = LibraryNet.get("control/requests").toControl("load requests")) {
        is ControlLoad.Ok -> {
            val rows = (r.value as? JsonObject)?.get("requests")?.arr.orEmpty()
            val items = rows.mapNotNull { runCatching { ApiJson.default.decodeFromJsonElement(ControlRequestItem.serializer(), it) }.getOrNull() }
            val pairing = rows.mapNotNull { it as? JsonObject }.filter { it.str("kind") == "pairing" }.mapNotNull { o ->
                val id = o.str("id") ?: return@mapNotNull null
                val phone = o.str("phone_id")?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
                id to PairingAsk(phone, o.str("code")?.filter { it.isDigit() }?.takeIf { it.length == 6 }, o.str("platform"))
            }.toMap()
            ControlLoad.Ok(ControlRequests(items, pairing))
        }
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }

    /**
     * A phone waiting to pair: the same decision Phones sends (`PhonesData.decide`: cloud-api
     * `POST app-phones/:id/pair/decision`, relayed to the runtime's `phones/app/pair/:id/decision`), never the
     * computer-code route. Null = answered, else the line to show.
     */
    suspend fun pairDecision(phoneId: String, approve: Boolean): String? =
        when (val r = LibraryNet.cloud("POST", "app-phones/${LibraryNet.escape(phoneId)}/pair/decision", buildJsonObject { put("approve", approve) })) {
            is ApiResult.Ok, is ApiResult.Decode -> null
            is ApiResult.HttpError -> if (r.status == 404) "That request expired. Ask the phone to try again." else r.message?.takeIf { it.isNotBlank() } ?: "Couldn't answer the request. Try again."
            is ApiResult.Network -> "You're offline. Nothing was changed."
        }

    suspend fun session(computerId: String): ControlLoad<ComputerSession> = api.getComputerSession(computerId).toControl("load who's on it")
    suspend fun tools(): ControlLoad<List<ControlTool>> = when (val r = api.listControlTools().toControl("load tools")) {
        is ControlLoad.Ok -> ControlLoad.Ok(r.value.tools)
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }

    suspend fun allow(computerId: String, handoffId: String) = api.acceptComputerControlHandoff(computerId, handoffId)
    suspend fun decline(computerId: String, handoffId: String) = api.declineComputerControlHandoff(computerId, handoffId)
    suspend fun stop(computerId: String, grantId: String) = api.stopComputerControlGrant(computerId, grantId)
    /** [on]: the computer an open screen is pinned to; null goes through the API origin. */
    suspend fun ask(computerId: String, body: ControlRequestBody, on: ComputerRoute? = null): ApiResult<*> {
        if (on == null) return api.requestComputerControl(computerId, body)
        val json = ApiJson.default.encodeToString(ControlRequestBody.serializer(), body)
        return try {
            when (val r = on.send("POST", "computers/${ComputersApi.esc(computerId)}/control/request", json)) {
                is ScreenAnswer.Ok -> ApiResult.Ok(r.body)
                is ScreenAnswer.Refused -> ApiResult.HttpError(r.status, r.code, r.message)
            }
        } catch (e: IOException) {
            ApiResult.HttpError(503, null, e.message)
        }
    }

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
    /** Pairing asks by request id: the phone and its code. */
    var pairing by mutableStateOf<Map<String, PairingAsk>>(emptyMap())
    /** Pairing asks allowed here: the row says the phone is paired until the next read drops it. */
    val paired = mutableStateListOf<String>()
    var reload by mutableIntStateOf(0)
}

@Composable
internal fun rememberControlRequests(): ControlRequestsState {
    val s = remember { ControlRequestsState() }
    LaunchedEffect(s.reload) {
        while (true) {
            val next = ControlApi.requests()
            s.load = when (next) {
                is ControlLoad.Ok -> { s.pairing = next.value.pairing; ControlLoad.Ok(next.value.items) }
                is ControlLoad.Failed -> next
                ControlLoad.Unavailable -> ControlLoad.Unavailable
            }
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
                "pairing" -> "$who wants to pair with your account"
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
                val pair = if (r.kind == "pairing") s.pairing[r.id] else null
                pair?.code?.let { code ->
                    Text(
                        "Allow only if the phone shows ${pairCodeLabel(code)}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(top = 4.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                            .padding(horizontal = 12.dp, vertical = 10.dp)
                            .semantics { contentDescription = "Allow only if the phone shows " + code.toList().joinToString(" ") }
                            .testTag("aciControlPairingCode"),
                    )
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
                    r.id in s.paired -> Text(
                        "Allowed. The phone is paired.", color = AllternitStatic.StatusSuccess, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(top = 8.dp).fillMaxWidth().clip(CircleShape).background(AllternitStatic.StatusSuccess.copy(alpha = 0.14f))
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                    )
                    (r.kind == "control" && cid != null) || (pair?.code != null) -> Row(Modifier.padding(top = 8.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val busy = r.id in s.busy
                        fun answer(allow: Boolean) {
                            if (busy) return
                            s.busy += r.id
                            s.errors.remove(r.id)
                            scope.launch {
                                val notLive = "Allow and Decline aren't on your server yet."
                                if (pair != null) {
                                    val err = ControlApi.pairDecision(pair.phoneId, allow)
                                    if (err != null) s.errors[r.id] = err
                                    else if (allow) { s.paired += r.id; Haptics.perform(view, Haptics.Kind.Success) }
                                    else { Toast.makeText(context, "Declined", Toast.LENGTH_SHORT).show(); s.reload++ }
                                } else if (cid == null) {
                                    s.errors[r.id] = "Answer this one where it was asked."
                                } else if (allow) {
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
                    r.kind == "pairing" -> Text("This ask has no code to compare. Answer it on the phone being paired.", color = c.textSecondary, fontSize = 13.sp)
                    // Agent approvals are answered where their details are (web Control's Requests).
                    else -> AciPillButton("Review", "aciControlReview", label = "Review in Control on the web") { openWebControl(context, "&kind=requests") }
                }
            }
        }
    }
}

// ---- Wake (Wake-on-LAN), with the host picker (contract A4) ----

/** A computer a `choose_host` answer offers: `{id, name, subnet}`. */
internal data class WakeHost(val id: String, val name: String, val subnet: String?) {
    val networkLine: String get() = subnet?.let { "Network $it" } ?: "Network not reported"
}

/** A device with no agent (NAS, desk PC) that a computer in its place wakes (`/control/wake-targets`). */
internal data class WakeTarget(val id: String, val placeId: String, val name: String, val mac: String)

internal sealed interface WakeOutcome {
    data class Sent(val viaHostId: String?) : WakeOutcome
    /** 409 `choose_host`: the place has computers on more than one network; resend with `via_host_id`. */
    data class ChooseHost(val message: String, val hosts: List<WakeHost>) : WakeOutcome
    /** Anything else, as the plain line to show (`via_host_unsuitable` with its reason, `no_lan_facts`, not live, …). */
    data class Refused(val message: String) : WakeOutcome
}

/**
 * `POST /computers/:id/wake` and `POST /control/wake-targets/:id/wake` read raw, because [ApiResult.HttpError] keeps
 * only `error` and `message` and a `choose_host` answer carries `hosts`. The other wake-target calls use [LibraryNet].
 */
internal object WakeApi {
    suspend fun wakeComputer(computerId: String, via: String?) = wake("computers/${LibraryNet.escape(computerId)}/wake", via)
    suspend fun wakeTarget(id: String, via: String?) = wake("control/wake-targets/${LibraryNet.escape(id)}/wake", via)

    private suspend fun wake(path: String, via: String?): WakeOutcome {
        val body = buildJsonObject { if (via != null) put("via_host_id", via) }
        val (status, json) = withContext(Dispatchers.IO) {
            try {
                LibraryNet.okHttp.newCall(ApiCall.request("POST", LibraryNet.url(path), body.toString())).execute().use { r ->
                    r.code to runCatching { ApiJson.default.parseToJsonElement(r.body?.string().orEmpty()) as? JsonObject }.getOrNull()
                }
            } catch (e: IOException) {
                0 to null
            }
        }
        if (status in 200..299) {
            return if (json.bool("sent") == false) WakeOutcome.Refused("No computer on its network could send the wake.")
            else WakeOutcome.Sent(json.str("via_host_id"))
        }
        val code = json.str("error")
        val message = wakeMessage(code, json.str("reason"), json.str("message"))
        return when {
            status == 0 -> WakeOutcome.Refused("You're offline. Nothing was sent.")
            code == "choose_host" -> WakeOutcome.ChooseHost(
                message ?: "Pick the computer on the same network as the device.",
                json.list("hosts").mapNotNull { h -> WakeHost(h.str("id") ?: return@mapNotNull null, h.str("name") ?: "A computer", h.str("subnet")) },
            )
            message != null -> WakeOutcome.Refused(message)
            status == 404 || status == 405 || status == 501 -> WakeOutcome.Refused("Wake isn't on your server yet. Try again after it updates.")
            status == 401 -> WakeOutcome.Refused("Sign in to Allternit to wake it.")
            status == 403 -> WakeOutcome.Refused("Waking needs Full on Computers for this place.")
            status in 502..504 -> WakeOutcome.Refused("Allternit isn't responding. Try again.")
            else -> WakeOutcome.Refused(json.str("message") ?: "Couldn't wake it. Try again.")
        }
    }

    suspend fun targets(): ControlLoad<List<WakeTarget>> = when (val r = LibraryNet.get("control/wake-targets").toControl("load wake devices")) {
        is ControlLoad.Ok -> ControlLoad.Ok(r.value.listUnder("targets").mapNotNull { t ->
            WakeTarget(t.str("id") ?: return@mapNotNull null, t.str("place_id").orEmpty(), t.str("name") ?: "Device", t.str("mac").orEmpty())
        })
        is ControlLoad.Failed -> r
        ControlLoad.Unavailable -> ControlLoad.Unavailable
    }

    /** The new target, or the line to show. */
    suspend fun add(placeId: String, name: String, mac: String): Pair<WakeTarget?, String?> {
        val r = LibraryNet.send("POST", "control/wake-targets", buildJsonObject { put("place_id", placeId); put("name", name); put("mac", mac) })
        val o = (r as? ApiResult.Ok)?.value as? JsonObject
        if (o != null) return WakeTarget(o.str("id").orEmpty(), o.str("place_id") ?: placeId, o.str("name") ?: name, o.str("mac") ?: mac) to null
        val err = (r as? ApiResult.HttpError)?.let { wakeMessage(it.code, null, it.message) }
        return null to (err ?: r.actionError("add it", "Wake-on-LAN devices aren't on your server yet.") ?: "Couldn't add it. Try again.")
    }

    suspend fun remove(id: String): String? =
        LibraryNet.send("DELETE", "control/wake-targets/${LibraryNet.escape(id)}").actionError("remove it", "Wake-on-LAN devices aren't on your server yet.")
}

/** The plain line for a wake refusal; the server's message wins, these are for a runtime that sends none. Null = not a wake code. */
internal fun wakeMessage(code: String?, reason: String?, message: String?): String? {
    val fallback = when (code) {
        "choose_host" -> "This place has computers on more than one network. Pick the one on the same network as the device."
        "via_host_unsuitable" -> when (reason) {
            "same_computer" -> "A computer can't wake itself. Pick another computer on its network."
            "offline" -> "That computer is offline, so it can't send the wake."
            "other_place" -> "That computer is in another place."
            "no_relay" -> "That computer can't send a wake. Pick one of your paired computers."
            else -> "That computer is on another network."
        }
        "via_host_not_found" -> "That computer isn't in this place."
        "no_lan_facts" -> "This computer hasn't reported its network yet. Turn it on once with Allternit running, then it can be woken."
        "no_wake_host" -> "No computer on that network is online to send the wake. Turn on another computer there with Allternit running."
        "already_on" -> "This computer is already on."
        "host_offline" -> "The computer that would send the wake isn't connected right now. Try again."
        "wake_failed" -> "The wake couldn't be sent. Try again."
        "invalid_mac" -> "That isn't a network card address. It looks like aa:bb:cc:dd:ee:ff."
        else -> return null
    }
    return message?.takeIf { it.isNotBlank() } ?: fallback
}

internal data class WakePick(val key: String, val name: String, val message: String, val hosts: List<WakeHost>, val call: suspend (String?) -> WakeOutcome)

/** One screen's wakes: which row is busy, the host picker, and each row's last line (ok, text). */
internal class WakeFlow(private val scope: CoroutineScope, private val view: android.view.View) {
    var busy by mutableStateOf<String?>(null)
    var pick by mutableStateOf<WakePick?>(null)
    val notes = mutableStateMapOf<String, Pair<Boolean, String>>()

    fun wake(key: String, name: String, via: WakeHost? = null, call: suspend (String?) -> WakeOutcome) {
        if (busy != null) return
        busy = key
        notes.remove(key)
        scope.launch {
            val r = call(via?.id)
            busy = null
            when (r) {
                is WakeOutcome.Sent -> {
                    Haptics.perform(view, Haptics.Kind.Success)
                    notes[key] = true to ("Wake sent" + (via?.name?.let { " through $it" } ?: "") + ". $name should be on in a minute.")
                }
                is WakeOutcome.ChooseHost -> if (r.hosts.isEmpty()) notes[key] = false to r.message else pick = WakePick(key, name, r.message, r.hosts, call)
                is WakeOutcome.Refused -> { Haptics.perform(view, Haptics.Kind.Warning); notes[key] = false to r.message }
            }
        }
    }
}

@Composable
internal fun rememberWakeFlow(): WakeFlow {
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    return remember { WakeFlow(scope, view) }
}

@Composable
internal fun WakeNote(note: Pair<Boolean, String>?, modifier: Modifier = Modifier) {
    val (ok, text) = note ?: return
    Text(text, color = if (ok) AllternitTheme.colors.textSecondary else AllternitStatic.StatusWarning, fontSize = 13.sp,
        modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("aciWakeNote"))
}

/** The host picker (web b4-wake-host-picker): "Wake <name>", the message, one row per computer (name + network), Send wake. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
internal fun WakeHostPicker(flow: WakeFlow) {
    val p = flow.pick ?: return
    val c = AllternitTheme.colors
    var chosen by remember(p) { mutableStateOf(p.hosts.singleOrNull()?.id) }
    androidx.compose.material3.ModalBottomSheet(onDismissRequest = { flow.pick = null }, containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, bottom = 28.dp).testTag("aciWakeHostPicker"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("Wake ${p.name}", color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            Text(p.message, color = c.textSecondary, fontSize = 14.sp)
            p.hosts.forEach { h ->
                val on = chosen == h.id
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(16.dp)).background(if (on) c.fillNeutral else c.bgPrimary)
                        .border(1.dp, if (on) c.textPrimary else c.borderSubtle, RoundedCornerShape(16.dp))
                        .clickable(onClickLabel = "Send through ${h.name}") { chosen = h.id }.padding(14.dp).testTag("aciWakeHost"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    androidx.compose.material3.RadioButton(selected = on, onClick = null)
                    Column(Modifier.weight(1f)) {
                        Text(h.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Text(h.networkLine, color = c.textSecondary, fontSize = 13.sp)
                    }
                }
            }
            Row(Modifier.padding(top = 4.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                AciPillButton("Cancel", "aciWakeCancel") { flow.pick = null }
                val host = p.hosts.firstOrNull { it.id == chosen }
                Box(
                    Modifier.heightIn(min = 44.dp).clip(CircleShape).background(if (host != null) c.accentPrimary else c.fillNeutral)
                        .clickable(enabled = host != null, onClickLabel = "Send wake") { flow.pick = null; flow.wake(p.key, p.name, host, p.call) }
                        .padding(horizontal = 18.dp).testTag("aciWakeSend"),
                    contentAlignment = Alignment.Center,
                ) { Text("Send wake", color = if (host != null) c.onAccent else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold) }
            }
        }
    }
}

/** The relay device's id as Control knows it (`GET /computers`), matched by id, then name or host; else the device id. */
internal suspend fun controlComputerId(d: AciDevice): String {
    val computers = (ComputersApi.list() as? ComputersApi.Result.Ok)?.value.orEmpty()
    return (computers.firstOrNull { it.id == d.id } ?: computers.firstOrNull { it.name == d.displayName || (it.host != null && it.host == d.hostname) })?.id ?: d.id
}

/**
 * Wake-on-LAN devices (web Control's Wake-on-LAN card; iOS Control › Computers): devices with no agent in the caller's
 * places, each with Wake and Remove, and Add device. Not on the server yet: one line and Try again.
 */
@Composable
internal fun AciWakeTargetsSection(flow: WakeFlow, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var load by remember { mutableStateOf<ControlLoad<List<WakeTarget>>?>(null) }
    var places by remember { mutableStateOf<List<ControlPlace>>(emptyList()) }
    var attempt by remember { mutableIntStateOf(0) }
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<String?>(null) }
    var removeError by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(attempt) {
        load = WakeApi.targets()
        if (load is ControlLoad.Ok) (ControlApi.overview() as? ControlLoad.Ok)?.let { places = it.value.places }
    }
    Column(modifier.fillMaxWidth().testTag("aciWakeTargets")) {
        Text("Wake-on-LAN", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(bottom = 8.dp).semantics { heading() })
        when (val l = load) {
            null -> Text("Loading…", color = c.textTertiary, fontSize = 13.sp)
            ControlLoad.Unavailable -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Wake-on-LAN devices show here once Control is on your server.", color = c.textSecondary, fontSize = 13.sp)
                AciPillButton("Try again", "aciWakeTargetsRetry") { attempt++ }
            }
            is ControlLoad.Failed -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(l.message, color = c.textSecondary, fontSize = 13.sp)
                AciPillButton("Try again", "aciWakeTargetsRetry") { attempt++ }
            }
            is ControlLoad.Ok -> AciRoundedCard {
                if (l.value.isEmpty()) Text(
                    "Add a NAS, a desk PC or anything else with Wake-on-LAN. A computer in the same place sends the wake.",
                    color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(vertical = 14.dp),
                )
                l.value.forEach { t ->
                    val key = "d:${t.id}"
                    Column(Modifier.fillMaxWidth().padding(vertical = 10.dp).testTag("aciWakeTargetRow")) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Column(Modifier.weight(1f)) {
                                Text(t.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                                Text(listOfNotNull(t.mac, places.firstOrNull { it.id == t.placeId }?.name).joinToString(" · "),
                                    color = c.textSecondary, fontSize = 12.sp, fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace)
                            }
                            if (flow.busy == key) CircularProgressIndicator(Modifier.padding(horizontal = 18.dp).size(18.dp), strokeWidth = 2.dp)
                            else AciPillButton("Wake", "aciWakeTargetWake", label = "Wake ${t.name}") { flow.wake(key, t.name) { via -> WakeApi.wakeTarget(t.id, via) } }
                            Icon(painterResource(DesignR.drawable.ph_trash), "Remove ${t.name}", tint = c.textSecondary,
                                modifier = Modifier.size(44.dp).clip(CircleShape).clickable(onClickLabel = "Remove ${t.name}") {
                                    removing = if (removing == t.id) null else t.id
                                }.padding(12.dp).testTag("aciWakeTargetRemove"))
                        }
                        WakeNote(flow.notes[key], Modifier.padding(top = 4.dp))
                        if (removing == t.id) com.allternit.core.design.RecordDeleteAction("Remove", "wake-target:${t.id}", Modifier.padding(top = 6.dp)) {
                            scope.launchDeleteBound {
                                val err = WakeApi.remove(t.id)
                                removing = null
                                if (err == null) load = ControlLoad.Ok(l.value.filter { it.id != t.id }) else removeError = "Couldn't remove ${t.name}. $err"
                            }
                        }
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderSubtle))
                }
                removeError?.let { Text(it, color = AllternitStatic.StatusWarning, fontSize = 13.sp, modifier = Modifier.padding(top = 8.dp)) }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClickLabel = "Add a Wake-on-LAN device") { adding = true }.testTag("aciWakeTargetAdd"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textPrimary, modifier = Modifier.size(16.dp))
                    Text("Add device", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
    if (adding) AddWakeTargetSheet(places, onDismiss = { adding = false }) { added ->
        adding = false
        val now = (load as? ControlLoad.Ok)?.value.orEmpty()
        load = ControlLoad.Ok(now + added)
    }
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun AddWakeTargetSheet(places: List<ControlPlace>, onDismiss: () -> Unit, onAdded: (WakeTarget) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf("") }
    var mac by remember { mutableStateOf("") }
    var placeId by remember { mutableStateOf(places.firstOrNull()?.id) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val canSave = name.isNotBlank() && mac.count { it.isLetterOrDigit() && it.lowercaseChar() in "0123456789abcdef" } == 12 && placeId != null && !saving
    androidx.compose.material3.ModalBottomSheet(
        onDismissRequest = onDismiss, sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary,
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 28.dp).testTag("aciAddWakeTarget"),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text("Add device", color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            if (places.isEmpty()) {
                Text("Wake-on-LAN devices belong to a place. Make a place in Control on the web first.", color = c.textSecondary, fontSize = 14.sp)
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { AciPillButton("Close", "aciAddWakeClose") { onDismiss() } }
                return@Column
            }
            androidx.compose.material3.OutlinedTextField(name, { name = it; error = null }, label = { Text("Name, like NAS") }, singleLine = true,
                modifier = Modifier.fillMaxWidth().testTag("aciAddWakeName"))
            androidx.compose.material3.OutlinedTextField(mac, { mac = it; error = null }, label = { Text("Network card address") }, singleLine = true,
                placeholder = { Text("aa:bb:cc:dd:ee:ff") }, modifier = Modifier.fillMaxWidth().testTag("aciAddWakeMac"))
            Text("A computer in the place you pick sends the wake on the device's network.", color = c.textTertiary, fontSize = 12.5.sp)
            Text("Place", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
            places.forEach { p ->
                val on = placeId == p.id
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(onClickLabel = p.name) { placeId = p.id },
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    androidx.compose.material3.RadioButton(selected = on, onClick = null)
                    Text(p.name, color = c.textPrimary, fontSize = 14.sp)
                }
            }
            error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
            Row(Modifier.padding(top = 8.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                AciPillButton("Cancel", "aciAddWakeCancel") { onDismiss() }
                Box(
                    Modifier.heightIn(min = 44.dp).clip(CircleShape).background(if (canSave) c.accentPrimary else c.fillNeutral)
                        .clickable(enabled = canSave, onClickLabel = "Add device") {
                            val place = placeId ?: return@clickable
                            saving = true
                            scope.launch {
                                val (added, err) = WakeApi.add(place, name.trim(), mac.trim())
                                saving = false
                                if (added != null) onAdded(added) else error = err
                            }
                        }.padding(horizontal = 18.dp).testTag("aciAddWakeSave"),
                    contentAlignment = Alignment.Center,
                ) {
                    if (saving) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.onAccent)
                    else Text("Add", color = if (canSave) c.onAccent else c.textTertiary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

// ---- Session facts on a computer's detail (iOS ControlComputerControls) ----

/** "23 min left", "1 h 5 min left", or "Ending now" for a grant's `ends_at`. */
internal fun timeLeft(iso: String?, now: Long = System.currentTimeMillis()): String {
    val end = parseTime(iso).takeIf { it > 0 } ?: return "Time limit set"
    val mins = ((end - now + 59_999) / 60_000).toInt()
    if (mins <= 0) return "Ending now"
    if (mins < 60) return "$mins min left"
    val h = mins / 60
    val m = mins % 60
    return if (m == 0) "$h h left" else "$h h $m min left"
}

/**
 * Control on a computer's detail: who holds it, the grant's time left (Stop while one is live), who is watching
 * (`GET /computers/:id/session`), then Ask to control and, offline, Wake. Not on the server yet: one line and Try again.
 */
@Composable
internal fun ControlSessionCard(device: AciDevice, onAsk: (id: String, name: String) -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val flow = rememberWakeFlow()
    var computerId by remember { mutableStateOf<String?>(null) }
    var session by remember { mutableStateOf<ControlLoad<ComputerSession>?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var stopping by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    LaunchedEffect(device.id, attempt) {
        val id = computerId ?: controlComputerId(device).also { computerId = it }
        session = ControlApi.session(id)
    }
    // Keep "N min left" current while the card is shown.
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) { while (true) { delay(30_000); tick++ } }
    Column(
        Modifier.padding(top = 12.dp).fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(c.bgPrimary)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(18.dp)).padding(14.dp).testTag("aciControlSession"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text("Control", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
        @Composable fun row(k: String, v: String) = Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(k, color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.width(84.dp))
            Text(v, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f))
        }
        when (val s = session) {
            null -> Text("Checking who's on it…", color = c.textTertiary, fontSize = 13.sp)
            ControlLoad.Unavailable -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Who's on it, live viewers and time limits show here once Control is on your server.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                AciPillButton("Try again", "aciSessionRetry") { attempt++ }
            }
            is ControlLoad.Failed -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(s.message, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                AciPillButton("Try again", "aciSessionRetry") { attempt++ }
            }
            is ControlLoad.Ok -> {
                val v = s.value
                val lease = v.lease
                row("In control", lease?.holder?.label ?: if (lease == null) "Nobody" else "Someone")
                v.grant?.let { g ->
                    val now = remember(tick) { System.currentTimeMillis() }
                    row("Allowed", "${g.granteeLabel ?: "Someone"} · ${timeLeft(g.endsAt, now)}")
                    row("Until", listOfNotNull(clockTime(g.endsAt), scopesLabel(g.scopes), if (g.shared) "shared" else null).joinToString(" · "))
                }
                row("Watching", if (v.viewers.isEmpty()) "Nobody" else v.viewers.joinToString(", ") { w ->
                    (w.label ?: "Someone") + (w.kind?.let { " ($it)" } ?: "")
                })
                v.os?.let { row("System", it) }
                v.resolution?.let { row("Screen", it) }
                v.agentVersion?.let { row("Agent", it) }
                v.grant?.let { g ->
                    val who = g.granteeLabel ?: "this grant"
                    Box(Modifier.padding(top = 4.dp)) {
                        AciPillButton(if (stopping) "Stopping…" else "Stop $who", "aciSessionStop", label = "Stop $who's control") {
                            if (stopping) return@AciPillButton
                            stopping = true
                            scope.launch {
                                val err = ControlApi.stop(g.computerId, g.id).actionError("stop it", "Stop isn't on your server yet.")
                                stopping = false
                                if (err == null) { Haptics.perform(view, Haptics.Kind.Success); note = true to "Stopped. Control is back with you."; attempt++ }
                                else note = false to err
                            }
                        }
                    }
                }
            }
        }
        Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            AciPillButton("Ask to control", "aciSessionAsk") { onAsk(computerId ?: device.id, device.displayName) }
            if (!device.isOnline) {
                val key = "c:${device.id}"
                if (flow.busy == key) CircularProgressIndicator(Modifier.padding(horizontal = 18.dp).size(18.dp), strokeWidth = 2.dp)
                else AciPillButton("Wake", "aciSessionWake", label = "Wake ${device.displayName}") {
                    flow.wake(key, device.displayName) { via -> WakeApi.wakeComputer(computerId ?: controlComputerId(device), via) }
                }
            }
        }
        WakeNote(flow.notes["c:${device.id}"])
        WakeNote(note)
    }
    WakeHostPicker(flow)
}
