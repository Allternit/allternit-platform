package com.allternit.feature.bots

import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * Starts a team from a bundled template: mirrors the web's useTeamTemplate (templates/apply.ts:140-243)
 * and startProjectThreads (coordinator.ts:61). Bots reused or created, project, project bots, threads in
 * dependsOn order, paused routines, then the kickoff of the root threads.
 */
class TeamStarter(private val onBotsChanged: suspend () -> Unit = {}) : TeamTemplateStarter {
    override suspend fun start(team: TeamTemplate, brief: String): TeamStartResult {
        val made = mutableListOf<String>()
        val notes = mutableListOf<String>()
        fun fail(message: String) = TeamStartResult.Failed(TeamStartPlan.failureMessage(message, made))
        if (brief.isBlank()) return TeamStartResult.Failed("${team.briefLabel} is needed to start this team.")

        // Bots: reuse a bot made from the same template (config.templateId), create the rest (apply.ts:147-160).
        val existing = (BotsApi.listAgents() as? BotsResult.Ok)?.value.orEmpty().filter { it.isBot }
        val reuse = TeamStartPlan.matchBots(team.botIds, existing.map { it.id to it.config.str("templateId") })
        val catalog = BundledTemplates.cached()
        val botIds = mutableMapOf<String, String>()
        val botNames = mutableMapOf<String, String>()
        for (templateId in team.botIds) {
            val reused = reuse[templateId]
            if (reused != null) {
                botIds[templateId] = reused
                botNames[templateId] = existing.firstOrNull { it.id == reused }?.displayName ?: templateId
                continue
            }
            val name = catalog?.botName(templateId) ?: templateId
            when (val r = BotsApi.createFromTemplate(BundledTemplates.ID_PREFIX + templateId)) {
                is BotsResult.Ok -> { botIds[templateId] = r.value; botNames[templateId] = name; made += "bot $name"; onBotsChanged() }
                is BotsResult.Failed -> return fail("Couldn't create the $name bot: ${r.message}")
            }
        }

        // The project, with the brief as its objective (apply.ts:162-169).
        val title = TeamStartPlan.projectTitle(team, brief)
        val metadata = buildJsonObject {
            put("kind", "bots"); put("template", team.id); team.version?.let { put("templateVersion", it) }; put("objective", brief)
        }.toString()
        val projectId = when (val r = BotsApi.call("POST", "cowork/projects", buildJsonObject { put("title", title); put("description", brief); put("metadata", metadata) }, "start the project")) {
            is BotsResult.Ok -> r.value.obj?.child("project")?.str("id") ?: r.value.obj?.str("id") ?: return fail("The project wasn't created.")
            is BotsResult.Failed -> return fail(r.message)
        }
        made += "the project \"$title\""
        val teamBots = botIds.values.distinct()
        when (val r = BotsApi.call("PUT", "projects/${BotsApi.esc(projectId)}/bots", buildJsonObject { put("botIds", JsonArray(teamBots.map { JsonPrimitive(it) })) }, "add the bots to the project")) {
            is BotsResult.Failed -> return fail(r.message)
            is BotsResult.Ok -> Unit
        }

        // The plan as threads with dependencies (apply.ts:173-196).
        val standing = team.routines.isNotEmpty()
        val threads = mutableMapOf<String, Pair<String, String?>>() // step id -> (thread id, session id)
        for (step in TeamStartPlan.ordered(team.plan)) {
            val botId = botIds[step.botId] ?: continue
            val deps = step.dependsOn.mapNotNull { threads[it]?.first }
            val body = buildJsonObject {
                put("botId", botId); put("title", step.title); put("projectId", projectId)
                put("kind", if (standing) "standing" else "task")
                put("objective", step.objective)
                step.output?.let { put("successCriteria", "Hands on: $it") }
                if (step.checklist.isNotEmpty()) put("todo", buildJsonArray { step.checklist.forEach { t -> add(buildJsonObject { put("text", t); put("state", "pending") }) } })
                put("status", if (deps.isNotEmpty()) "queued" else "idle")
                put("dependsOn", JsonArray(deps.map { JsonPrimitive(it) }))
                put("createdBy", "template")
            }
            when (val r = BotsApi.call("POST", "threads", body, "add the step \"${step.title}\"")) {
                is BotsResult.Ok -> {
                    val t = r.value.obj?.child("thread") ?: return fail("The step \"${step.title}\" wasn't created.")
                    threads[step.id] = (t.str("id") ?: return fail("The step \"${step.title}\" wasn't created.")) to t.str("currentSessionId")
                    made += "step ${step.title}"
                }
                is BotsResult.Failed -> return fail(r.message)
            }
        }

        // Routines on the first step's bot, paused (apply.ts:198-217; bot-routine.service.ts:483). Recoverable from bot home.
        val firstBotId = team.plan.firstOrNull()?.botId?.let { botIds[it] }
        if (firstBotId != null) {
            val botName = botNames[team.plan.first().botId] ?: team.title
            team.routines.forEach { r -> installPausedRoutine(r, team, firstBotId, botName)?.let { notes += it } }
        }

        // Kickoff of the roots through the coordinator (apply.ts:219-240; coordinator.ts:61).
        val roots = team.plan.filter { it.dependsOn.isEmpty() }.mapNotNull { s -> threads[s.id]?.takeIf { it.second != null }?.let { s to it.first } }
        if (roots.isNotEmpty()) {
            val body = buildJsonObject {
                put("threads", buildJsonArray { roots.forEach { (s, threadId) -> add(buildJsonObject { put("threadId", threadId); put("text", TeamStartPlan.kickoffMessage(team, s, brief)) }) } })
            }
            if (BotsApi.call("POST", "projects/${BotsApi.esc(projectId)}/start", body, "start the team") is BotsResult.Failed) {
                notes += "The first threads didn\u2019t start. Open the project and start them there."
            }
        }
        return TeamStartResult.Ok(title, notes)
    }

    /** Null when installed and paused; otherwise the note to show the owner. */
    private suspend fun installPausedRoutine(r: TeamRoutine, team: TeamTemplate, botId: String, botName: String): String? {
        val cron = r.cron
        val shown = r.event?.let(::eventRoutineLabel) ?: r.label
        val title = "${team.title}: $shown"
        val body = buildJsonObject {
            put("name", "[bot:$botName] $title")
            put("description", r.prompt)
            put("agent_id", botId)
            if (cron == null) put("execution_domain", "local")
            put("schedule_type", if (cron != null) "cron" else "manual")
            put("schedule_expression", cron.orEmpty())
            if (cron != null) put("timezone", java.util.TimeZone.getDefault().id)
            put("config", buildJsonObject { put("jobType", "agent"); put("prompt", r.prompt); if (cron == null) r.event?.let { put("trigger", it) } })
            put("metadata", buildJsonObject { put("source", "bot-routine"); put("botName", botName); put("title", title); put("fromTemplate", true) })
        }
        val missed = "The \u201C$shown\u201D routine wasn\u2019t added. Add it from $botName\u2019s page."
        val created = BotsApi.call("POST", "automation/routines", body, "add the routine") as? BotsResult.Ok ?: return missed
        val id = created.value.obj?.str("id") ?: created.value.obj?.child("routine")?.str("id") ?: return missed
        // The server creates routines active; pause it, or remove it rather than leave one running (pauseNewRoutine).
        if (BotsApi.call("PUT", "automation/routines/${BotsApi.esc(id)}", buildJsonObject { put("status", "paused") }, "pause the routine") is BotsResult.Failed) {
            BotsApi.call("DELETE", "automation/routines/${BotsApi.esc(id)}", null, "remove the routine")
            return missed
        }
        return null
    }
}

/** The pure parts of starting a team, kept apart so they are unit-tested. */
internal object TeamStartPlan {
    /** Template id to the bot id reused for it: a bot whose config.templateId is that id, each bot used once (gallery.ts roleMatchScore templateId). */
    fun matchBots(templateIds: List<String>, bots: List<Pair<String, String?>>): Map<String, String> {
        val used = mutableSetOf<String>()
        val out = mutableMapOf<String, String>()
        for (t in templateIds) {
            if (t in out) continue // a template listed twice keeps its first bot
            val hit = bots.firstOrNull { (id, origin) -> origin == t && id !in used } ?: continue
            used += hit.first; out[t] = hit.first
        }
        return out
    }

    /** Steps with every step after the ones it depends on, plan order otherwise. */
    fun ordered(plan: List<BundledPlanStep>): List<BundledPlanStep> {
        val done = mutableSetOf<String>()
        val out = mutableListOf<BundledPlanStep>()
        val rest = plan.toMutableList()
        while (rest.isNotEmpty()) {
            val next = rest.firstOrNull { s -> s.dependsOn.all { it in done || plan.none { p -> p.id == it } } } ?: rest.first()
            rest.remove(next); done += next.id; out += next
        }
        return out
    }

    fun projectTitle(team: TeamTemplate, brief: String) = "${team.title}: $brief".take(120)

    /** apply.ts kickoffMessage (:122-138), word for word. */
    fun kickoffMessage(team: TeamTemplate, step: BundledPlanStep, brief: String): String {
        val lines = mutableListOf("${step.title}: ${step.objective}", "", "${team.briefLabel} ${brief.trim()}")
        step.output?.let { lines += listOf("", "Hand on: $it.") }
        if (step.approvalGate) lines += listOf("", "Stop and ask me to approve before this result moves on.")
        if (step.checklist.isNotEmpty()) {
            lines += listOf("", "End your report with this checklist, marking [x] only for steps you actually finished:", "Checklist:")
            step.checklist.forEachIndexed { i, t -> lines += "[ ] ${i + 1}. $t" }
        }
        return lines.joinToString("\n")
    }

    fun failureMessage(problem: String, made: List<String>): String =
        if (made.isEmpty()) problem else "$problem Already made, and left in place: ${made.joinToString(", ")}."
}
