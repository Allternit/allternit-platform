package com.allternit.feature.artifacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull

// The Team map contract (handoffs/island-bar-team-map-2026-11-25/CONTRACT.md, Sections 2 and 5), shared by the Team map
// sheet (:feature:bots), the Inbox (:feature:shell) and the Fabric approvals screen (:feature:cowork). Same rows as iOS.

data class TeamNode(val id: String, val isBot: Boolean, val name: String, val role: String?, val state: String, val asks: Int)
data class TeamEdge(val from: String, val to: String, val kind: String)
data class TeamGrant(val bot: String, val appRef: String, val appName: String, val level: String)
data class TeamRule(val id: String, val text: String, val enabled: Boolean, val approverKind: String)
data class TeamJob(val jobId: String, val actor: String, val waitingOn: String?, val title: String, val state: String)
data class TeamResolve(val method: String, val path: String, val body: JsonElement?)
data class TeamAsk(
    val id: String, val store: String, val title: String, val summary: String, val actor: String?, val approverUserId: String?,
    val ruleId: String?, val appRef: String?, val appName: String?, val tool: String?, val jobId: String?, val resolve: TeamResolve?,
)

data class TeamMapData(
    val orgName: String?, val me: String, val nodes: List<TeamNode>, val edges: List<TeamEdge>, val grants: List<TeamGrant>,
    val rules: List<TeamRule>, val asks: List<TeamAsk>, val jobs: List<TeamJob>, val partial: List<String>,
) {
    fun node(id: String?): TeamNode? = id?.let { i -> nodes.firstOrNull { it.id == i } }
    val people get() = nodes.filter { !it.isBot }
    val bots get() = nodes.filter { it.isBot }
    /** The person who owns a bot (an `owns` edge person to bot). */
    fun ownerOf(botId: String): TeamNode? = node(edges.firstOrNull { it.kind == "owns" && it.to == botId }?.from)
    /** The ask behind an approval id from another store (Fabric `apr_…`, an inbox `approval:<id>`), matched on the id tail. */
    fun askFor(approvalId: String): TeamAsk? = asks.firstOrNull { it.id == approvalId || it.id.substringAfter(':') == approvalId || it.resolve?.body.let { b -> (b as? JsonObject).str("actionId") == approvalId } }
}

/** The rows on an approval: the rule that stopped it, the approver, who asked, the level (CONTRACT Section 4: `rule.text` as sent). */
data class TeamAskRowsData(val rule: String?, val approver: String?, val askedBy: String?, val level: String?)

fun TeamMapData.rowsFor(ask: TeamAsk): TeamAskRowsData {
    val rule = ask.ruleId?.let { id -> rules.firstOrNull { it.id == id } }
    val approverNode = node("p:${ask.approverUserId}")
    val approver = approverNode?.let { n ->
        when (rule?.approverKind) { "owner" -> "${n.name} (owner)"; "manager" -> "${n.name} (manager)"; else -> n.name }
    }
    val actor = node(ask.actor)
    val askedBy = when {
        actor == null -> null
        actor.isBot -> ownerOf(actor.id)?.let { "${it.name}, through ${actor.name}" } ?: "Through ${actor.name}"
        else -> actor.name
    }
    val level = grants.firstOrNull { it.bot == ask.actor && it.appRef == ask.appRef }?.let { "${it.appName} at ${levelWord(it.level)}" }
    return TeamAskRowsData(rule?.text, approver, askedBy, level)
}

fun levelWord(level: String): String = when (level) { "browser" -> "Browser"; "app" -> "App"; "full" -> "Full"; else -> level }

fun stateWords(state: String): String = when (state) {
    "idle" -> "Idle"; "working" -> "Working"; "needs_input" -> "Needs input"; "waiting_approval" -> "Waiting on approval"; "offline" -> "Offline"; else -> state
}

private fun JsonElement?.objs(key: String): List<JsonObject> = ((this as? JsonObject)?.get(key) as? JsonArray)?.mapNotNull { it as? JsonObject }.orEmpty()
private fun JsonObject?.child(key: String): JsonObject? = this?.get(key) as? JsonObject

fun parseTeamMap(j: JsonElement): TeamMapData {
    val root = j as? JsonObject
    return TeamMapData(
        orgName = root.child("org").str("name"),
        me = root.str("me").orEmpty(),
        nodes = j.objs("nodes").map { n ->
            TeamNode(n.str("id").orEmpty(), n.str("kind") == "bot", n.str("name").orEmpty(), n.str("role"), n.str("state") ?: "idle", (n.child("counts").num("asks") ?: 0.0).toInt())
        },
        edges = j.objs("edges").map { TeamEdge(it.str("from").orEmpty(), it.str("to").orEmpty(), it.str("kind").orEmpty()) },
        grants = j.objs("grants").map { g -> TeamGrant(g.str("bot").orEmpty(), g.child("app").str("ref").orEmpty(), g.child("app").str("name").orEmpty(), g.str("level").orEmpty()) },
        rules = j.objs("rules").map { r -> TeamRule(r.str("id").orEmpty(), r.str("text").orEmpty(), (r["enabled"] as? JsonPrimitive)?.booleanOrNull ?: true, r.child("approver").str("kind").orEmpty()) },
        asks = j.objs("asks").map(::parseTeamAsk),
        jobs = j.objs("jobs").map { TeamJob(it.str("job_id").orEmpty(), it.str("actor").orEmpty(), it.str("waiting_on"), it.str("title").orEmpty(), it.str("state").orEmpty()) },
        partial = ((root?.get("partial")) as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.content }.orEmpty(),
    )
}

fun parseTeamAsk(a: JsonObject): TeamAsk = TeamAsk(
    id = a.str("id").orEmpty(), store = a.str("store").orEmpty(), title = a.str("title").orEmpty(), summary = a.str("summary").orEmpty(),
    actor = a.str("actor"), approverUserId = a.str("approver_user_id"), ruleId = a.str("rule_id"),
    appRef = a.child("app").str("ref"), appName = a.child("app").str("name"), tool = a.str("tool"), jobId = a.str("job_id"),
    resolve = a.child("resolve")?.let { r -> r.str("method")?.let { m -> r.str("path")?.let { p -> TeamResolve(m, p, r["body"]?.takeIf { it !is JsonNull }) } } },
)

/** Team routes under `/api/v1/team/*` (allternit-api). A 404 means the server has no Team map yet: callers show nothing, not an error. */
object TeamMapApi {
    fun enabled(context: android.content.Context): Boolean = com.allternit.core.api.FeatureFlags.isOn(context, com.allternit.core.api.FeatureFlags.TEAM_MAP, false)

    suspend fun map(): ApiResult<TeamMapData> = when (val r = LibraryNet.get("team/map")) {
        is ApiResult.Ok -> try { ApiResult.Ok(parseTeamMap(r.value)) } catch (e: Exception) { ApiResult.Decode(200, kotlinx.serialization.SerializationException("team map: ${e.message}")) }
        is ApiResult.HttpError -> r
        is ApiResult.Network -> r
        is ApiResult.Decode -> r
    }

    /** Decide an ask through its own `resolve` call (never a route of ours). Platform asks carry none: read-only. */
    suspend fun decide(ask: TeamAsk, approve: Boolean): ApiResult<JsonElement> {
        val r = ask.resolve ?: return ApiResult.HttpError(0, "read_only", "This ask is decided where it was made.")
        val path = r.path.removePrefix("/api/v1/").trimStart('/')
        val body = (r.body as? JsonObject)?.let { b ->
            JsonObject(b.toMutableMap().also { m -> if ("decision" in m) m["decision"] = JsonPrimitive(if (approve) "approve" else "deny") })
        } ?: r.body
        return LibraryNet.send(r.method, path, body)
    }
}

/** One shared copy of the last map read, so the Inbox rows and the Fabric card read the rule without a call per row. */
object TeamMapCache {
    var data by mutableStateOf<TeamMapData?>(null)
    suspend fun refresh() { (TeamMapApi.map() as? ApiResult.Ok)?.let { data = it.value } }
}

/** Rule / Approver / Asked by / Level rows (B-team-map-phones.jsx Approvals). Nothing when the ask names none of them. */
@Composable
fun TeamAskRows(rows: TeamAskRowsData, tag: String, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    if (rows.rule == null && rows.approver == null && rows.askedBy == null && rows.level == null) return
    Column(modifier.fillMaxWidth().testTag(tag), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        rows.rule?.let { rule ->
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(9.dp)).background(c.fillNeutral).padding(horizontal = 8.dp, vertical = 7.dp),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_shield_check), null, tint = c.textPrimary, modifier = Modifier.size(14.dp).padding(top = 1.dp))
                Text("Rule: $rule", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium, modifier = Modifier.testTag("$tag.rule"))
            }
        }
        listOf("Approver" to rows.approver, "Asked by" to rows.askedBy, "Level" to rows.level).forEach { (k, v) ->
            if (v != null) Row(Modifier.padding(top = 2.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(k, color = c.textSecondary, fontSize = 11.sp, modifier = Modifier.width(56.dp))
                Text(v, color = c.textPrimary, fontSize = 11.sp, modifier = Modifier.testTag("$tag.$k"))
            }
        }
    }
}
