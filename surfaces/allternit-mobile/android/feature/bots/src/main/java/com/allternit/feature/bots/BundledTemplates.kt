package com.allternit.feature.bots

import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiJson
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** A bot template from the bundled catalog (`meet-bot-catalog.json`, the same asset onboarding reads). */
data class BundledBotTemplate(val id: String, val name: String, val tagline: String, val category: String, internal val createBody: JsonObject?)

data class BundledPlanStep(val id: String, val title: String, val botId: String, val approvalGate: Boolean)

/** A team template: a set of bots plus a plan with approval gates. */
data class TeamTemplate(
    val id: String, val title: String, val tagline: String, val description: String,
    val botIds: List<String>, val plan: List<BundledPlanStep>, val routines: List<String>, val budgetUsd: Double?,
)

/** Starts a team from a template. The sheet shows "Start this team" only when one is provided. */
interface TeamTemplateStarter {
    fun start(team: TeamTemplate)
}

/**
 * Reads the bundled catalog straight from the APK assets. feature/bots cannot depend on feature/shell
 * (shell depends on bots), and the asset ships in the app regardless of which module owns it.
 */
object BundledTemplates {
    const val ID_PREFIX = "bundled:"

    class Catalog(val bots: List<BundledBotTemplate>, val teams: List<TeamTemplate>) {
        fun botName(id: String) = bots.firstOrNull { it.id == id }?.name ?: id
    }

    @Volatile private var cached: Catalog? = null

    fun get(context: Context): Catalog = cached ?: synchronized(this) { cached ?: load(context.applicationContext).also { cached = it } }

    /** The create body for a bot hired from the bundled catalog (`bundled:<id>`), model left to the default. */
    internal fun createBody(templateId: String): JsonObject? {
        val id = templateId.removePrefix(ID_PREFIX)
        val body = cached?.bots?.firstOrNull { it.id == id }?.createBody ?: return null
        return fill(body) as? JsonObject
    }

    private fun fill(v: JsonElement): JsonElement = when (v) {
        is JsonPrimitive -> if (v.isString && (v.content == "__MODEL__" || v.content == "__PROVIDER__")) JsonPrimitive("") else v
        is JsonArray -> JsonArray(v.map { fill(it) })
        is JsonObject -> JsonObject(v.mapValues { fill(it.value) })
    }

    private fun strings(v: JsonElement?): List<String> = (v as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.content }.orEmpty()

    private fun load(context: Context): Catalog {
        val text = runCatching { context.assets.open("meet-bot-catalog.json").bufferedReader().use { it.readText() } }.getOrNull()
        val root = text?.let { runCatching { ApiJson.default.parseToJsonElement(it) as? JsonObject }.getOrNull() } ?: return Catalog(emptyList(), emptyList())
        val bots = root.list("templates").mapNotNull { o ->
            val id = o.str("id") ?: return@mapNotNull null
            BundledBotTemplate(id, o.str("name") ?: id, o.str("tagline").orEmpty(), o.str("category") ?: "ops", o["createBody"] as? JsonObject)
        }.filter { it.createBody != null }
        val teams = root.list("teams").mapNotNull { o ->
            val id = o.str("id") ?: return@mapNotNull null
            TeamTemplate(
                id = id, title = o.str("title") ?: id, tagline = o.str("tagline").orEmpty(), description = o.str("description").orEmpty(),
                botIds = strings(o["bots"]),
                plan = o.list("plan").mapNotNull { s ->
                    val sid = s.str("id") ?: return@mapNotNull null
                    BundledPlanStep(sid, s.str("title") ?: sid, s.str("bot").orEmpty(), (s["approvalGate"] as? JsonPrimitive)?.content == "true")
                },
                routines = o.list("routines").mapNotNull { r -> r.str("label")?.takeIf { it.isNotEmpty() } },
                budgetUsd = o.num("budgetUsd"),
            )
        }
        return Catalog(bots, teams)
    }
}

private fun money(v: Double) = if (v % 1.0 == 0.0) "$${v.toLong()}" else "$${"%.2f".format(v)}"

/** "Allternit templates" block at the top of the template sheet: bot templates, then team templates. */
@Composable
internal fun BundledTemplatesSection(catalog: BundledTemplates.Catalog, onPickBot: (BundledBotTemplate) -> Unit, onPickTeam: (TeamTemplate) -> Unit) {
    val c = AllternitTheme.colors
    if (catalog.bots.isEmpty() && catalog.teams.isEmpty()) return
    Text("Allternit templates", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
    RowGroup {
        catalog.bots.forEachIndexed { i, t ->
            Column(Modifier.fillMaxWidth().testTag("bundledBot${t.id}").clickable { onPickBot(t) }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                Text(t.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                if (t.tagline.isNotEmpty()) Text(t.tagline, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2)
            }
            if (i < catalog.bots.lastIndex || catalog.teams.isNotEmpty()) Hairline()
        }
        catalog.teams.forEachIndexed { i, t ->
            Column(Modifier.fillMaxWidth().testTag("bundledTeam${t.id}").clickable { onPickTeam(t) }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                Text("${t.title} (team)", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                if (t.tagline.isNotEmpty()) Text(t.tagline, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 2)
                Text("${t.botIds.size} bot${if (t.botIds.size == 1) "" else "s"}", color = c.textTertiary, fontSize = 12.sp)
            }
            if (i < catalog.teams.lastIndex) Hairline()
        }
    }
    Text("From your workspace", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 6.dp))
}

/** Team detail: description, bots, plan steps (approval gates marked), routines in plain words, budget. */
@Composable
internal fun TeamTemplateSheet(team: TeamTemplate, catalog: BundledTemplates.Catalog, starter: TeamTemplateStarter?, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    LibrarySheet(
        title = team.title, testTag = "teamTemplateSheet", onDismiss = onDismiss, leading = LibrarySheetAction("Close", onClick = onDismiss),
        trailing = starter?.let { s -> LibrarySheetAction("Start this team", bold = true, testTag = "teamTemplateStart") { onDismiss(); s.start(team) } },
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(20.dp)) {
            if (team.description.isNotEmpty()) Text(team.description, color = c.textSecondary, fontSize = 14.sp)
            Text("Bots", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
            Text(team.botIds.joinToString(", ") { catalog.botName(it) }, color = c.textPrimary, fontSize = 14.sp)
            Text("Plan", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
            team.plan.forEachIndexed { i, s ->
                val bot = if (s.botId.isEmpty()) "" else " · ${catalog.botName(s.botId)}"
                Text("${i + 1}. ${s.title}$bot", color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.padding(vertical = 2.dp))
                if (s.approvalGate) Text("Waits for your approval", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(start = 16.dp))
            }
            if (team.routines.isNotEmpty()) {
                Text("Routines", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
                team.routines.forEach { Text(it, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.padding(vertical = 2.dp)) }
            }
            team.budgetUsd?.let {
                Text("Budget", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 16.dp, bottom = 4.dp))
                Text("Up to ${money(it)} per run", color = c.textPrimary, fontSize = 14.sp)
            }
        }
    }
}
