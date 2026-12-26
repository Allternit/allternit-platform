package com.allternit.feature.automation

import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/*
 * Editing the steps of a workflow, as plain functions over the JSON the server sent. A step of a kind this build does
 * not know, and any field it does not show, goes through every edit untouched.
 */

data class FlowProblem(val stepId: String?, val field: String?, val message: String)

/** A kind of step the Add menu offers. */
internal class StepKind(val kind: String, val label: String, val line: String, val icon: Int)

internal val STEP_KINDS = listOf(
    StepKind("bot", "A bot does it", "One of your bots does the work", DesignR.drawable.ph_cpu),
    StepKind("code", "Gizzi Code", "Works on code on your computer", DesignR.drawable.ph_code),
    StepKind("app", "Use an app", "Read or change something in a connected app", DesignR.drawable.ph_plugs_connected),
    StepKind("text", "Send a text", "You read it and say yes first", DesignR.drawable.ph_chat_text),
    StepKind("call", "Make a call", "You see who and why, and say yes first", DesignR.drawable.ph_phone),
    StepKind("draft", "Write a draft", "Writes it for you. A draft never sends", DesignR.drawable.ph_note_pencil),
    StepKind("ask", "You say yes", "Stops until you answer", DesignR.drawable.ph_hand),
    StepKind("if", "Yes or no", "Goes one way or the other", DesignR.drawable.ph_git_branch),
    StepKind("all", "Wait for all", "Joins steps that run side by side", DesignR.drawable.ph_git_fork),
    StepKind("wait", "Wait", "For a while, a reply or GitHub checks", DesignR.drawable.ph_hourglass),
    StepKind("iphone", "Do it on my iPhone", "An action in an iPhone app", DesignR.drawable.ph_device_mobile),
    StepKind("replay", "Repeat what I showed", "Plays back something you recorded", DesignR.drawable.ph_repeat),
    StepKind("plan", "Gizzi plans it", "Gizzi splits a bigger job between helpers", DesignR.drawable.ph_tree_structure),
    StepKind("command", "Run a command", "Runs on your computer", DesignR.drawable.ph_terminal),
)

internal fun stepIcon(kind: String?): Int = STEP_KINDS.firstOrNull { it.kind == kind }?.icon ?: DesignR.drawable.ph_question
internal fun stepLabel(kind: String?): String = STEP_KINDS.firstOrNull { it.kind == kind }?.label ?: UPDATE_TO_SEE
internal fun knownKind(kind: String?): Boolean = STEP_KINDS.any { it.kind == kind }

internal object FlowEdit {
    private val JsonObject.sid: String get() = str("id").orEmpty()
    private val JsonObject.after: List<String> get() = words("after")
    private fun ids(list: List<String>): JsonElement = JsonArray(list.map { JsonPrimitive(it) })

    fun newId(base: String, used: Set<String>): String {
        val b = base.lowercase().replace(Regex("[^a-z0-9_]"), "").ifEmpty { "step" }.let { if (it[0].isLetter()) it else "s$it" }.take(24)
        if (b !in used) return b
        var n = 2
        while ("${b}_$n" in used) n++
        return "${b}_$n"
    }

    fun blank(kind: String, id: String, after: List<String>): JsonObject = buildJsonObject {
        put("id", id); put("kind", kind); put("title", stepLabel(kind)); put("after", ids(after))
        when (kind) {
            "bot", "code" -> { put("botId", ""); put("instructions", "") }
            "app" -> { put("connectorId", ""); put("tool", ""); putJsonObject("args") { } }
            "command" -> put("command", "")
            "if" -> { put("decide", "gizzi"); put("question", "") }
            "all" -> put("pass", "all")
            "wait" -> put("forSeconds", 3600)
            "ask" -> { put("covers", ids(emptyList())); put("ifNoAnswer", "wait"); put("stopAfterHours", 72) }
            "text" -> { put("from", "bot_number"); put("botId", ""); put("to", ""); put("body", "") }
            "draft" -> { put("for", "text"); put("to", ""); put("body", "") }
            "call" -> { put("fromBot", ""); put("to", ""); put("purpose", ""); put("maxMinutes", 5); put("tries", 1) }
            "iphone" -> { put("app", "allternit"); put("action", ""); putJsonObject("params") { } }
            "replay" -> { put("source", "teach"); put("skillId", "") }
            "plan" -> { put("goal", ""); put("maxHelpers", 6); put("maxMinutes", 30) }
            else -> Unit
        }
    }

    /**
     * Adds a step right after [afterId] (null = first) and returns the steps with the new step's id. What came next now
     * follows the new step. [branch] picks the Yes or No side of an `if`. A text or call brings its "You say yes" step.
     */
    fun add(steps: List<JsonObject>, afterId: String?, kind: String, branch: String? = null): Pair<List<JsonObject>, String> {
        val used = steps.map { it.sid }.toMutableSet()
        val made = ArrayList<JsonObject>()
        val before = listOfNotNull(afterId)
        val sends = kind == "text" || kind == "call"
        val id = newId(kind, if (sends) used + "say_yes" else used)
        if (sends) {
            val askId = newId("say_yes", used + id)
            made += blank("ask", askId, before).with("covers" to ids(listOf(id)))
            made += blank(kind, id, listOf(askId))
        } else made += blank(kind, id, before)
        if (branch != null && afterId != null) made[0] = made[0].with("branch" to buildJsonObject { put("of", afterId); put("is", branch) })
        val last = made.last().sid
        val rest = steps.map { s ->
            val b = s.child("branch")
            val onParent = b != null && b.str("of") == afterId
            when {
                afterId == null -> if (s.after.isEmpty()) s.with("after" to ids(listOf(last))) else s
                afterId !in s.after -> s
                branch == null -> if (onParent) s else s.with("after" to ids(s.after.map { if (it == afterId) last else it }))
                // The new step now carries the Yes or No; a step that also follows others keeps its own.
                onParent && b.str("is") == branch && s.after.size == 1 -> s.without("branch").with("after" to ids(listOf(last)))
                else -> s
            }
        }
        val at = if (afterId == null) 0 else rest.indexOfFirst { it.sid == afterId } + 1
        return (rest.take(at) + made + rest.drop(at)) to id
    }

    /** Why this step can't be removed, or null when it can. */
    fun keepReason(steps: List<JsonObject>, id: String): String? {
        val s = steps.firstOrNull { it.sid == id } ?: return "That step isn't there."
        // A yes that covers only this step goes with it, so it does not count as a step that stays.
        if (steps.none { it.sid != id && !(it.str("kind") == "ask" && it.words("covers") == listOf(id)) }) return "A task needs at least one step."
        if (s.str("kind") == "ask" && s.words("covers").isNotEmpty()) return "This is the yes for a step after it. Remove that step and this goes too."
        if (steps.any { it.child("branch").str("of") == id }) return "Remove the steps under Yes and No first."
        return null
    }

    /** Removes a step and joins what was around it. A "You say yes" step goes when the last step it covers does. */
    fun remove(steps: List<JsonObject>, id: String): List<JsonObject> {
        if (keepReason(steps, id) != null) return steps
        var out = drop(steps, id)
        steps.filter { it.str("kind") == "ask" && it.words("covers") == listOf(id) }.forEach { a -> if (keepReason(out, a.sid) == null) out = drop(out, a.sid) }
        return out
    }

    private fun drop(steps: List<JsonObject>, id: String): List<JsonObject> {
        val gone = steps.firstOrNull { it.sid == id } ?: return steps
        val branch = gone["branch"]
        return steps.filter { it.sid != id }.map { s ->
            var n = s
            if (id in s.after) {
                n = n.with("after" to ids(s.after.flatMap { if (it == id) gone.after else listOf(it) }.distinct()))
                if (branch is JsonObject && s["branch"] == null && s.after.size == 1) n = n.with("branch" to branch)
            }
            if (id in s.words("covers")) n = n.with("covers" to ids(s.words("covers") - id))
            if (s.str("sendBackTo") == id) n = n.without("sendBackTo")
            s.child("onFail")?.let { f -> if (f.str("goTo") == id) n = n.with("onFail" to f.without("goTo")) }
            n
        }
    }

    fun ancestors(steps: List<JsonObject>, id: String): Set<String> {
        val by = steps.associateBy { it.sid }
        val out = LinkedHashSet<String>()
        fun walk(x: String) { by[x]?.after?.forEach { if (out.add(it)) walk(it) } }
        walk(id)
        return out
    }

    /** Side by side steps read top to bottom: each after everything it follows, otherwise in the file's order. */
    fun ordered(steps: List<JsonObject>): List<JsonObject> {
        val out = ArrayList<JsonObject>()
        val left = steps.toMutableList()
        val done = HashSet<String>()
        while (left.isNotEmpty()) {
            val next = left.firstOrNull { s -> s.after.all { it in done || steps.none { x -> x.sid == it } } } ?: left.first()
            left.remove(next); out += next; done += next.sid
        }
        return out
    }

    /** What a step gives to the steps after it: label and reference. */
    fun results(steps: List<JsonObject>, forId: String): List<Pair<String, String>> {
        val mine = ancestors(steps, forId)
        return ordered(steps).filter { it.sid in mine }.flatMap { s ->
            val t = s.str("title").orEmpty().ifBlank { s.sid }
            val many = !s.str("forEach").isNullOrBlank()
            when (s.str("kind")) {
                "bot", "code" -> listOf(t to "text") + s.words("outputFields").map { "$t: ${plainKey(it)}" to it }
                "app" -> listOf(if (many) "$t: every result" to "items" else t to "output")
                "command" -> listOf(t to "stdout")
                "if" -> listOf("$t: yes or no" to "answer")
                "ask" -> listOf("$t: your note" to "note")
                "draft" -> listOf(if (many) "$t: every draft" to "items" else t to "text")
                "call" -> listOf(if (many) "$t: every call" to "items" else "$t: what was said" to "summary")
                "wait" -> listOf("$t: replies" to "replies", "$t: who didn't reply" to "unreplied")
                "iphone" -> listOf(t to "output")
                "replay" -> listOf(t to "vars")
                "plan" -> listOf(t to "result")
                else -> emptyList()
            }.map { (l, k) -> l to "{{steps.${s.sid}.$k}}" }
        } + ("What started it" to "{{start}}")
    }

    private val REF = Regex("\\{\\{\\s*steps\\.([a-z][a-z0-9_]*)")
    private val E164 = Regex("^\\+[1-9][0-9]{6,14}$")

    /** "(612) 555-0142" and "612-555-0142" become "+16125550142"; a reference or anything unclear stays as typed. */
    fun phone(raw: String): String {
        val t = raw.trim()
        if (t.contains("{{")) return t
        val digits = t.filter { it.isDigit() }
        return when {
            t.startsWith("+") -> "+$digits"
            digits.length == 10 -> "+1$digits"
            digits.length == 11 && digits.startsWith("1") -> "+$digits"
            else -> t
        }
    }

    fun isPhone(s: String): Boolean = s.contains("{{") || E164.matches(s)

    /** What is missing before a save, in plain words. The server checks everything again. */
    fun problems(d: FlowDef): List<FlowProblem> {
        val out = ArrayList<FlowProblem>()
        if (d.name.isBlank()) out += FlowProblem(null, "name", "Give it a name.")
        else if (d.name.length > 80) out += FlowProblem(null, "name", "Use a shorter name.")
        startProblem(d.start)?.let { out += FlowProblem(null, "start", it) }
        val steps = d.steps
        if (steps.isEmpty()) out += FlowProblem(null, "steps", "Add a step.")
        steps.forEach { s ->
            fun need(field: String, message: String) { if (s.str(field).isNullOrBlank()) out += FlowProblem(s.sid, field, message) }
            when (s.str("kind")) {
                "bot", "code" -> { need("botId", "Pick a bot."); need("instructions", "Say what it should do.") }
                "app" -> { need("connectorId", "Pick an app."); need("tool", "Pick what to do in the app.") }
                "command" -> { need("command", "Type the command."); if (s.str("command").orEmpty().contains("{{")) out += FlowProblem(s.sid, "command", "A command can't hold an earlier result.") }
                "if" -> {
                    need("question", "Write the question.")
                    if (s.str("decide") == "rule" && s.child("rule").str("path").isNullOrBlank()) out += FlowProblem(s.sid, "rule", "Pick what to check.")
                }
                "text" -> {
                    if (s.str("from") == "bot_number") need("botId", "Pick the bot whose number sends it.")
                    val to = s["to"]
                    val list = if (to is JsonArray) s.words("to") else listOfNotNull(s.str("to")?.takeIf { it.isNotBlank() })
                    if (list.isEmpty() && s.str("chatId").isNullOrBlank()) out += FlowProblem(s.sid, "to", "Type a phone number.")
                    else if (list.any { !isPhone(it) }) out += FlowProblem(s.sid, "to", "Use the whole number, like +1 612 555 0142.")
                    need("body", "Write the text.")
                }
                "call" -> {
                    need("fromBot", "Pick the bot that calls."); need("purpose", "Say why it calls.")
                    if (!isPhone(s.str("to").orEmpty())) out += FlowProblem(s.sid, "to", "Use the whole number, like +1 612 555 0142.")
                }
                "draft" -> { need("to", "Say who it is for."); need("body", "Say what to write.") }
                "wait" -> if (s.num("forSeconds") == null && s.child("event") == null) out += FlowProblem(s.sid, "forSeconds", "Say how long to wait.")
                "iphone" -> if (s.str("action").isNullOrBlank() && s.str("shortcut").isNullOrBlank()) out += FlowProblem(s.sid, "action", "Pick what to do.")
                "replay" -> need("skillId", "Pick a recording.")
                "plan" -> need("goal", "Say what to get done.")
            }
            if ((s.str("kind") == "text" || s.str("kind") == "call") && steps.none { it.str("kind") == "ask" && s.sid in it.words("covers") })
                out += FlowProblem(s.sid, "covers", "This needs a \"You say yes\" step before it.")
            val before = ancestors(steps, s.sid)
            REF.findAll(s.toString()).map { it.groupValues[1] }.distinct().filter { it !in before }.forEach { _ ->
                out += FlowProblem(s.sid, "reference", "It uses a result from a step that isn't before it.")
            }
        }
        return out
    }

    private fun startProblem(s: JsonObject?): String? = when (s.str("kind")) {
        null -> "Pick how it starts."
        "time" -> if (s.child("schedule").str("expression").isNullOrBlank()) "Pick a time." else null
        "event" -> when (s.str("source")) {
            "github" -> if (!Regex("^[^/\\s]+/[^/\\s]+$").matches(s.str("repo").orEmpty())) "Type the repository as owner/name." else null
            "app" -> if (s.str("connectorId").isNullOrBlank() || s.str("event").isNullOrBlank()) "Pick the app and what happens in it." else null
            "webhook" -> null
            else -> if (s.str("event").isNullOrBlank()) "Pick what starts it." else null
        }
        else -> null
    }

    /** A new task as the panel opens it: one bot step and a time. */
    fun fresh(name: String, words: String, botId: String, cron: String, zone: String): FlowDef = FlowDef(buildJsonObject {
        put("format", 1); put("name", name); put("enabled", true); put("runsOn", kotlinx.serialization.json.JsonNull); put("brain", kotlinx.serialization.json.JsonNull)
        put("start", timeStart("cron", cron, zone)); put("inputs", JsonArray(emptyList()))
        putJsonObject("limits") { put("maxRunsPerDay", 20); put("maxStepsPerRun", 100) }
        put("steps", JsonArray(listOf(blank("bot", "do", emptyList()).with("title" to js("Do it"), "botId" to js(botId), "instructions" to js(words)))))
    })

    private val ROUTINE_FIELDS = setOf("id", "kind", "title", "after", "botId", "instructions")
    private val FRESH_LIMITS: JsonElement = buildJsonObject { put("maxRunsPerDay", 20); put("maxStepsPerRun", 100) }
    private fun isEmpty(v: JsonElement?): Boolean = when (v) { null, is kotlinx.serialization.json.JsonNull -> true; is JsonArray -> v.isEmpty(); is JsonObject -> v.isEmpty(); is JsonPrimitive -> v.content.isBlank() }

    /**
     * An older one-step task became a record: my edits over what the server made of it. The first step keeps every field
     * the server gave it that this app does not show.
     */
    fun overMoved(moved: FlowDef, mine: FlowDef): FlowDef {
        val was = moved.steps.firstOrNull()?.without("after")?.without("id") ?: JsonObject(emptyMap())
        val steps = mine.steps.mapIndexed { i, s -> if (i == 0 && s.str("kind") == was.str("kind")) JsonObject(was + s) else s }
        val kept = listOf("name", "start", "enabled", "brain").mapNotNull { k -> mine.json[k]?.let { k to it } }.toTypedArray()
        return moved.with(*kept).withSteps(steps)
    }

    /** Ids that come after [id], so a step can't be made to follow itself. */
    fun followers(steps: List<JsonObject>, id: String): Set<String> = steps.map { it.sid }.filter { id in ancestors(steps, it) }.toSet()

    /** Makes a step follow [others]. A Yes or No side goes when its question is no longer right before the step. */
    fun follow(steps: List<JsonObject>, id: String, others: List<String>): List<JsonObject> = steps.map { s ->
        if (s.sid != id) return@map s
        val n = s.with("after" to ids(others))
        if (n.child("branch").str("of").let { it != null && it !in others }) n.without("branch") else n
    }

    fun change(steps: List<JsonObject>, id: String, f: (JsonObject) -> JsonObject): List<JsonObject> = steps.map { if (it.sid == id) f(it) else it }

    fun timeStart(type: String, expression: String, zone: String): JsonObject = buildJsonObject {
        put("kind", "time"); putJsonObject("schedule") { put("type", type); put("expression", expression); put("timezone", zone) }
    }

    /** Contract section 8: one bot step on a time (or by hand), and a computer to hold it, stays with the older kind of record. */
    fun staysRoutine(d: FlowDef): Boolean {
        val s = d.steps.singleOrNull() ?: return false
        if (s.str("kind") != "bot" || d.brain != null) return false
        // A routine has no place for anything else, so a task that says more is never squeezed into one.
        if (s.any { (k, v) -> k !in ROUTINE_FIELDS && !isEmpty(v) }) return false
        if (!isEmpty(d.json["inputs"]) || (d.json["limits"]?.let { it != FRESH_LIMITS } ?: false)) return false
        return d.start.str("kind") == "time" && d.start.child("schedule").str("type") == "cron"
    }
}
