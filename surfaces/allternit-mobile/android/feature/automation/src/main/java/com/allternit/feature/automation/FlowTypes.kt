package com.allternit.feature.automation

import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.long
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.RoutineRule
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/*
 * Automation Tasks, format 1 (docs/contracts/CONTRACT-automation-tasks.md). Kinds, states and reasons stay strings: a
 * value this build does not know shows as a plain row with the server's message (section 1), never an error. A
 * definition keeps its whole JSON, so saving it back never drops a step or a field this build cannot show.
 */

internal const val UPDATE_COMPUTER = "Update Allternit on your computer"
internal const val NO_COMPUTER_NOTE = "No computer connected. You can set things up now. They start when one connects."
internal const val UPDATE_TO_SEE = "Update Allternit to see this"

internal fun JsonObject.with(vararg pairs: Pair<String, JsonElement>): JsonObject = JsonObject(this + pairs)
internal fun JsonObject.without(key: String): JsonObject = JsonObject(this - key)
internal fun js(s: String): JsonElement = JsonPrimitive(s)
internal fun JsonObject?.words(key: String): List<String> =
    (this?.get(key) as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull }

data class FlowLastRun(val id: String?, val state: String, val at: String?)

/** One row of `GET /automation/items` (section 9). */
data class FlowItem(
    /** `flow:<id>`, `routine:<id>`, `loop:<id>` or `goal:<id>`. */
    val id: String, val source: String, val kind: String, val subtype: String?, val name: String, val summary: String,
    val start: JsonObject?, val nextRunAt: String?, val dueDate: String?, val progress: Double?, val enabled: Boolean,
    val status: String, val lastRun: FlowLastRun?, val runsOn: String?, val brain: String?, val stepCount: Int,
) {
    val refId: String get() = id.substringAfter(':')

    companion object {
        fun parse(o: JsonObject): FlowItem? {
            val id = o.str("id") ?: return null
            return FlowItem(
                id, o.str("source") ?: id.substringBefore(':'), o.str("kind") ?: "task", o.str("subtype"), o.str("name").orEmpty(),
                o.str("summary").orEmpty(), o.child("start"), o.str("nextRunAt"), o.str("dueDate"), o.num("progress"),
                o.bool("enabled") ?: true, o.str("status") ?: "on",
                o.child("lastRun")?.let { FlowLastRun(it.str("id"), it.str("state").orEmpty(), it.str("at")) },
                o.str("runsOn"), o.str("brain"), o.num("stepCount")?.toInt() ?: 1,
            )
        }

        /** The same row made from the account's copy, when no computer answers (section 7, "No computer"). */
        fun of(d: FlowDef): FlowItem {
            val doing = d.steps.count { it.str("kind") != "ask" }
            return FlowItem(
                "flow:" + d.id, "flow", if (doing > 1) "workflow" else "task", null, d.name, "", d.start, null, null, null, d.enabled,
                if (d.enabled) "on" else "off", null, d.runsOn, d.brain, doing,
            )
        }
    }
}

/** A task or workflow: the JSON the server sent, whole. */
data class FlowDef(val json: JsonObject) {
    val id: String get() = json.str("id").orEmpty()
    val name: String get() = json.str("name").orEmpty()
    val version: Long get() = json.long("version") ?: 0
    val enabled: Boolean get() = json.bool("enabled") ?: true
    val runsOn: String? get() = json.str("runsOn")
    val brain: String? get() = json.str("brain")
    val start: JsonObject? get() = json.child("start")
    val steps: List<JsonObject> get() = json.list("steps")
    fun with(vararg pairs: Pair<String, JsonElement>): FlowDef = FlowDef(json.with(*pairs))
    fun withSteps(steps: List<JsonObject>): FlowDef = with("steps" to JsonArray(steps))
}

/** `needsYou` or `waiting` of a run. */
data class FlowHold(val reason: String, val stepId: String?, val message: String, val until: String?, val approvalId: String?)

data class FlowStepState(
    val stepId: String, val state: String, val tries: Int, val startedAt: String?, val endedAt: String?, val result: JsonObject?,
    val errorCode: String?, val errorMessage: String?,
) {
    companion object {
        fun parse(o: JsonObject): FlowStepState? {
            val e = o.child("error")
            val id = o.str("stepId") ?: return null
            return FlowStepState(
                id, o.str("state") ?: "pending", o.num("tries")?.toInt() ?: 0, o.str("startedAt"), o.str("endedAt"),
                o.child("result"), e.str("code"), e.str("message"),
            )
        }
    }
}

/** `RunSummary`, plus what `GET /runs/:id` adds (section 10.1). */
data class FlowRun(
    val id: String, val automationId: String, val name: String, val state: String, val test: Boolean, val createdAt: String?,
    val startedAt: String?, val endedAt: String?, val needsYou: FlowHold?, val waiting: FlowHold?, val error: String?,
    val def: FlowDef?, val steps: List<FlowStepState>?,
) {
    val isFinal: Boolean get() = state in FINAL

    /** A newer summary over this run's detail. */
    fun updatedWith(s: FlowRun): FlowRun = s.copy(def = s.def ?: def, steps = s.steps ?: steps)

    companion object {
        val FINAL = setOf("done", "failed", "out_of_tries", "stopped")
        private fun hold(o: JsonObject?): FlowHold? = o?.let { FlowHold(it.str("reason").orEmpty(), it.str("stepId"), it.str("message").orEmpty(), it.str("until"), it.str("approvalId")) }
        fun parse(o: JsonObject): FlowRun? {
            val id = o.str("id") ?: return null
            return FlowRun(
                id, o.str("automationId").orEmpty(), o.str("automationName").orEmpty(), o.str("state") ?: "queued", o.bool("test") == true,
                o.str("createdAt"), o.str("startedAt"), o.str("endedAt"), hold(o.child("needsYou")), hold(o.child("waiting")), o.child("error").str("message"),
                o.child("definition")?.let { FlowDef(it) }, if (o["steps"] is JsonArray) o.list("steps").mapNotNull { FlowStepState.parse(it) } else null,
            )
        }
    }
}

internal fun runStateWords(state: String): String = when (state) {
    "queued" -> "Starting"
    "running" -> "Running"
    "waiting" -> "Waiting"
    "needs_you" -> "Needs you"
    "done" -> "Done"
    "failed" -> "Didn't work"
    "out_of_tries" -> "Out of tries"
    "stopped" -> "Stopped"
    "pending" -> "Not started"
    "skipped" -> "Skipped"
    "result_unknown" -> "Not sure it happened"
    else -> state.replace('_', ' ').replaceFirstChar { it.uppercase() }
}

// MARK: - Approvals (section 6)

data class ApprovalItem(
    val effectId: String, val kind: String, val fromLabel: String, val recipients: List<Pair<String?, String>>, val action: JsonObject,
    /** Business profile values a recorded task types, name to value, as the computer read them just now. Null when it didn't: another copy of this question has only the names. */
    val profile: Map<String, String?>? = null,
)

data class Approval(
    val id: String, val runId: String, val automationName: String, val state: String, val test: Boolean, val title: String,
    val items: List<ApprovalItem>, val notices: List<String>, val hash: String, val expiresAt: String?, val validUntil: String?,
    val note: String?, val canSendBack: Boolean,
    /** False when a part of it could not be read, so it must not be approved here. */
    val whole: Boolean,
) {
    /** A text goes to a chat that has no name yet. It can't be approved; "Don't send" and "Send back" still work. */
    val unnamedChat: Boolean get() = items.any { isUnnamedChat(it) }

    /** A recorded task would type something else than it would have when this was asked. */
    val profileChanged: Boolean get() = items.any { profileChanged(it) }

    companion object {
        /** The names of the business profile values a recorded task types. */
        private fun profileNames(i: ApprovalItem): Set<String> = i.action.child("args").child("profile")?.keys.orEmpty()

        private fun isRecorded(a: JsonObject): Boolean = a.str("type") == "app" && a.str("connectorId") == "replay"

        private fun profileChanged(i: ApprovalItem): Boolean = i.profile != null && profileNames(i).any { i.profile[it] == null }

        fun parse(o: JsonObject): Approval? {
            val id = o.str("id") ?: return null
            val raw = (o["items"] as? JsonArray).orEmpty()
            val items = raw.mapNotNull { e ->
                val i = e as? JsonObject ?: return@mapNotNull null
                val action = i.child("action") ?: return@mapNotNull null
                val d = i.child("display")
                ApprovalItem(
                    i.str("effectId").orEmpty(), i.str("kind") ?: action.str("type").orEmpty(), d.str("fromLabel").orEmpty(),
                    d.list("recipients").map { it.str("name") to it.str("address").orEmpty() }, action,
                    if (d?.get("profile") is JsonArray) d.list("profile").mapNotNull { p -> p.str("name")?.let { it to p.str("value") } }.toMap() else null,
                )
            }
            val hash = o.str("hash").orEmpty()
            return Approval(
                id, o.str("runId").orEmpty(), o.str("automationName").orEmpty(), o.str("state") ?: "pending", o.bool("test") == true,
                o.str("title").orEmpty(), items, o.words("notices"), hash, o.str("expiresAt"), o.str("validUntil"), o.str("note"),
                o.bool("canSendBack") == true,
                whole = hash.isNotEmpty() && raw.isNotEmpty() && items.size == raw.size && o["notices"] is JsonArray && items.all { shown(it) },
            )
        }

        /** Every part a person must read is there. An action type this build does not know can't be approved here. */
        private fun shown(i: ApprovalItem): Boolean = when (i.action.str("type")) {
            // A chat's id is not who it is: a chat needs a name.
            "text" -> !i.action.str("body").isNullOrBlank() && if (i.action.str("chatId").isNullOrBlank()) addresses(i).isNotEmpty() else chatNames(i).isNotEmpty()
            "call" -> !i.action.str("purpose").isNullOrBlank() && !i.action.str("to").isNullOrBlank() && i.action.num("maxMinutes") != null
            "app" -> !i.action.str("tool").isNullOrBlank() && replyShown(i.action.child("args")) && !profileChanged(i)
            else -> false
        }

        private fun chatNames(i: ApprovalItem): List<String> = i.recipients.mapNotNull { (name, _) -> name?.takeIf { it.isNotBlank() } }

        private fun isUnnamedChat(i: ApprovalItem): Boolean =
            i.action.str("type") == "text" && !i.action.str("chatId").isNullOrBlank() && chatNames(i).isEmpty()

        /** A mail reply or saved draft carries what will be sent in `args.approvedReply`: every part of it must be readable. */
        private fun replyShown(args: JsonObject?): Boolean {
            val raw = args?.get("approvedReply") ?: return true
            val reply = raw as? JsonObject ?: return false
            var people = 0
            for (key in listOf("to", "cc", "bcc")) {
                val list = (reply[key] ?: continue) as? JsonArray ?: return false
                if (list.any { mailPerson(it) == null }) return false
                people += list.size
            }
            val files = reply["files"]
            if (files != null && (files !is JsonArray || files.any { fileName(it) == null })) return false
            return people > 0 && reply.str("subject") != null && reply.str("body") != null
        }

        /** An address as plain text, or `{name, address}`. */
        private fun mailPerson(e: JsonElement): String? {
            if (e is JsonPrimitive) return e.contentOrNull?.takeIf { it.isNotBlank() }
            val o = e as? JsonObject ?: return null
            val address = (o.str("address") ?: o.str("email"))?.takeIf { it.isNotBlank() } ?: return null
            return listOfNotNull(o.str("name")?.takeIf { it.isNotBlank() }, address).joinToString("\n")
        }

        private fun fileName(e: JsonElement): String? =
            (e as? JsonObject).let { it.str("name") ?: it.str("filename") }?.takeIf { it.isNotBlank() }

        private fun replyRows(reply: JsonObject): List<Pair<String, String>> {
            val out = ArrayList<Pair<String, String>>()
            listOf("to" to "To", "cc" to "Cc", "bcc" to "Bcc").forEach { (key, label) ->
                (reply[key] as? JsonArray).orEmpty().forEach { out += label to (mailPerson(it) ?: plainValue(it)) }
            }
            out += "Subject" to reply.str("subject").orEmpty().ifEmpty { "No subject" }
            out += "Text" to reply.str("body").orEmpty()
            val files = (reply["files"] as? JsonArray).orEmpty()
            if (files.isNotEmpty()) out += "Files" to files.joinToString("\n") { fileName(it) ?: plainValue(it) }
            (reply.keys - REPLY_KNOWN).forEach { k -> out += plainKey(k) to plainValue(reply[k]) }
            return out
        }

        /** Said by the rows above, or a hash that means nothing to a person. */
        private val RECORDED_KNOWN = setOf("title", "source", "content", "profile")

        /** Which email it is, as ids. The rows say it in words. */
        private val MAIL_IDS = setOf("threadId", "draftId", "messageId")

        private val REPLY_KNOWN = setOf("to", "cc", "bcc", "subject", "body", "files", "threadId", "draftId", "contentSha256")

        /** Who it goes to: the server's names, plus any address in the action that the names leave out. */
        fun addresses(i: ApprovalItem): List<Pair<String?, String>> {
            val to = i.action["to"]
            val exact = when (to) {
                is JsonArray -> to.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
                is JsonPrimitive -> listOfNotNull(to.contentOrNull)
                else -> emptyList()
            }
            val shown = i.recipients.filter { it.second.isNotBlank() }
            return shown + exact.filter { a -> shown.none { it.second == a } }.map { address -> null to address }
        }

        /** The action as label and value rows, nothing cut and nothing left out. */
        fun rows(i: ApprovalItem): List<Pair<String, String>> {
            val a = i.action
            val out = ArrayList<Pair<String, String>>()
            if (i.fromLabel.isNotBlank()) out += "From" to i.fromLabel
            // A chat is only an id until the phone it is on says who it is.
            if (a.str("type") == "text" && !a.str("chatId").isNullOrBlank()) {
                val names = i.recipients.mapNotNull { (name, _) -> name?.takeIf { it.isNotBlank() } }
                out += "To" to names.joinToString("\n").ifEmpty { "A chat on your phone. To see who it is, open Allternit there, then open this again." }
            } else if (a.str("type") != "app") addresses(i).forEach { (name, address) -> out += "To" to listOfNotNull(name?.takeIf { it.isNotBlank() }, address).joinToString("\n") }
            when (a.str("type")) {
                "text" -> out += "Text" to a.str("body").orEmpty()
                "call" -> {
                    out += "Why" to a.str("purpose").orEmpty()
                    val m = a.num("maxMinutes")?.toInt() ?: 0
                    out += "Longest" to "Up to $m minute${if (m == 1) "" else "s"}"
                    val tries = a.num("tries")?.toInt() ?: 1
                    out += "Tries" to if (tries > 1) "Up to $tries tries" else "1 try"
                }
                "app" -> {
                    a.child("account")?.let { acc -> out += "Account" to (acc.str("name") ?: acc.str("id").orEmpty()) }
                    val recorded = isRecorded(a)
                    if (!recorded) out += "App" to a.str("connectorId").orEmpty()
                    val args = a.child("args")
                    val reply = args.child("approvedReply")
                    out += "Does" to when {
                        recorded -> "Recorded task: " + (args.str("title")?.takeIf { it.isNotBlank() } ?: a.str("tool").orEmpty())
                        reply == null -> a.str("tool").orEmpty()
                        reply.str("draftId") != null -> "Send a saved draft"
                        else -> "Reply to an email"
                    }
                    if (reply != null) out += replyRows(reply)
                    else i.recipients.filter { it.second.isNotBlank() }.forEach { (n, addr) -> out += "To" to listOfNotNull(n?.takeIf { it.isNotBlank() }, addr).joinToString("\n") }
                    args.orEmpty().forEach { (k, v) ->
                        // The reply's own rows already say these.
                        val said = reply != null && (k == "approvedReply" || k in MAIL_IDS || v == reply["body"])
                        val inWords = recorded && k in RECORDED_KNOWN
                        if (!said && !inWords) out += plainKey(k) to plainValue(v)
                    }
                    if (recorded) profileNames(i).forEach { name ->
                        out += "From your business profile" to plainKey(name) + ": " + when {
                            i.profile == null -> "shown when that computer is on"
                            else -> i.profile[name] ?: "changed since this was asked"
                        }
                    }
                    if (a["args"] != null && a["args"] !is JsonObject && a["args"] !is JsonNull) out += "Details" to plainValue(a["args"])
                }
            }
            (a.keys - KNOWN).forEach { k -> out += plainKey(k) to plainValue(a[k]) }
            return out
        }

        /** Ids the labels above already say in words. */
        private val KNOWN = setOf("type", "from", "numberId", "phoneId", "botId", "to", "chatId", "body", "purpose", "maxMinutes", "tries", "account", "connectorId", "tool", "args")
    }
}

/** "due_date" and "dueDate" read "Due date". */
internal fun plainKey(k: String): String = k.replace(Regex("([a-z0-9])([A-Z])"), "$1 $2").replace('_', ' ').replace('-', ' ').lowercase().replaceFirstChar { it.uppercase() }

/** A value in full: plain text as it is, lists and objects one entry per line. */
internal fun plainValue(v: JsonElement?, indent: String = ""): String = when (v) {
    null, is JsonNull -> "Nothing"
    is JsonPrimitive -> v.content
    is JsonArray -> if (v.isEmpty()) "Nothing" else v.joinToString("\n") { indent + "- " + plainValue(it, "$indent  ") }
    is JsonObject -> if (v.isEmpty()) "Nothing" else v.entries.joinToString("\n") { (k, x) ->
        indent + plainKey(k) + ": " + (if (x is JsonPrimitive) plainValue(x) else "\n" + plainValue(x, "$indent  "))
    }
}

// MARK: - Starts in words

internal val ALLTERNIT_EVENTS = listOf(
    "call.ended" to "A call with a bot ends", "bot.needs_you" to "A bot needs you", "bot.message_received" to "A bot gets a message",
    "bot.run_completed" to "A bot finishes", "task.failed" to "A task doesn't work", "computer.offline" to "A computer goes offline",
    "spend.alert" to "A spending alert", "reminder.due" to "A reminder is due",
)
/** Nothing on the computer reports these yet (contract, open points), so they are named where a task has one but never offered. */
internal val SILENT_EVENTS = setOf("spend.alert", "computer.offline")
internal val IPHONE_EVENTS = listOf(
    "alarm_stopped" to "My alarm stops", "arrived" to "I arrive", "left" to "I leave", "focus_on" to "A Focus turns on",
    "message_received" to "I get a message", "app_opened" to "I open an app", "nfc_tag" to "I tap an NFC tag",
    "carplay_connected" to "CarPlay connects", "charging" to "I start charging",
)
internal val GITHUB_EVENTS = listOf("issues.opened" to "An issue is opened", "issues.labeled" to "An issue gets a label", "pull_request.opened" to "A pull request opens", "push" to "Code is pushed")

internal fun scheduleWords(type: String, expression: String): String = when (type) {
    "once" -> CronWords.nextLabel(expression)?.let { "Once, $it" } ?: "Once"
    "interval" -> "Every $expression"
    else -> RoutineRule.fromCron(expression)?.label ?: expression.ifBlank { "On a time" }
}

/** "Weekdays · 9:00 AM", "An issue gets a label", "When you ask". */
internal fun startWords(start: JsonObject?): String {
    val event = start.str("event").orEmpty()
    return when (start.str("kind")) {
        "time" -> start.child("schedule").let { scheduleWords(it.str("type").orEmpty(), it.str("expression").orEmpty()) }
        "ask" -> start.str("phrase")?.takeIf { it.isNotBlank() }?.let { "When you say \"$it\"" } ?: "When you ask"
        "event" -> when (start.str("source")) {
            "allternit" -> ALLTERNIT_EVENTS.firstOrNull { it.first == event }?.second ?: plainKey(event.replace('.', ' '))
            "iphone" -> "On your iPhone: " + (IPHONE_EVENTS.firstOrNull { it.first == event }?.second ?: plainKey(event)) + (start.str("detail")?.takeIf { it.isNotBlank() }?.let { " · $it" } ?: "")
            "github" -> (GITHUB_EVENTS.firstOrNull { it.first == event }?.second ?: plainKey(event.replace('.', ' '))) + (start.str("repo")?.takeIf { it.isNotBlank() }?.let { " · $it" } ?: "")
            "webhook" -> "A webhook is called"
            "app" -> plainKey(event.replace('.', ' ')).ifBlank { "Something happens" } + (start.str("connectorId")?.takeIf { it.isNotBlank() }?.let { " · " + plainKey(it) } ?: "")
            else -> "Something happens"
        }
        else -> "No start yet"
    }
}

// MARK: - Brains (section 7)

/** A vendor's plan that runs on the person's own computer. */
internal data class PlanBrain(val vendor: String, val plan: String, val company: String)

private val PLANS = listOf(
    Regex("^claude$") to PlanBrain("claude", "Claude plan", "Anthropic"),
    Regex("^(codex|chatgpt)$") to PlanBrain("chatgpt", "ChatGPT plan", "OpenAI"),
    Regex("^(gemini|agy|antigravity)$") to PlanBrain("gemini", "Gemini plan", "Google"),
    Regex("^copilot$") to PlanBrain("copilot", "Copilot plan", "GitHub"),
    Regex("^grok$") to PlanBrain("grok", "Grok plan", "xAI"),
    Regex("^kimi$") to PlanBrain("kimi", "Kimi plan", "Moonshot AI"),
    Regex("^qwen$") to PlanBrain("qwen", "Qwen plan", "Alibaba"),
    Regex("^cursor$") to PlanBrain("cursor", "Cursor plan", "Cursor"),
)

/** Plans that go through our servers: a person's chat only, never a task. */
internal fun isChatOnlyBrain(id: String?): Boolean = id != null && Regex("^(plan|plan-[a-z]+|copilot|copilot-plan|claude-org|linked)/").containsMatchIn(id)

/** The plan behind a vendor's own program (or `chatgpt/…`), else null. The same rules as the web's brains.ts. */
internal fun planBrain(id: String?): PlanBrain? {
    if (id == null || isChatOnlyBrain(id)) return null
    val provider = id.substringBefore('/').lowercase()
    val program = Regex("-(cli|code|agent)$").containsMatchIn(provider) || provider in setOf("claude", "codex", "chatgpt", "agy", "antigravity") || provider.startsWith("subs-")
    if (!program) return null
    val name = when (val n = provider.removePrefix("subs-").replace(Regex("-(cli|code|agent)$"), "")) { "anthropic" -> "claude"; "openai" -> "chatgpt"; "google" -> "gemini"; else -> n }
    return PLANS.firstOrNull { it.first.matches(name) }?.second
}
