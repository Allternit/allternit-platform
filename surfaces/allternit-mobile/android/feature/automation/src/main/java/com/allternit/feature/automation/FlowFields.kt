package com.allternit.feature.automation

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiJson
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** Everything a step's fields need to read and change it. */
private class StepEdit(val state: EditorState, val id: String, val step: JsonObject, val store: AutomationStore, val choices: FlowChoices) {
    val results: List<Pair<String, String>> = FlowEdit.results(state.def.steps, id)
    fun put(key: String, v: JsonElement?) = state.step(id) { if (v == null) it.without(key) else it.with(key to v) }
    fun words(key: String): String = step.str(key).orEmpty()
}

/** One step's own page: what it does first, the rest under More. Changes land in the workflow at once; Save keeps them. */
@Composable
internal fun StepSheet(store: AutomationStore, state: EditorState, id: String, choices: FlowChoices, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val step = state.def.steps.firstOrNull { it.str("id") == id }
    if (step == null) return
    val e = StepEdit(state, id, step, store, choices)
    val kind = step.str("kind")
    var more by remember(id) { mutableStateOf(false) }
    var removing by remember(id) { mutableStateOf(false) }
    LibrarySheet(
        title = stepLabel(kind), testTag = "automationStepSheet", onDismiss = onClose,
        trailing = LibrarySheetAction("Done", bold = true, testTag = "automationStepDone", onClick = onClose),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            state.problemsOf(id).forEach { NoticeLine(it.message) }
            if (!knownKind(kind)) Text("$UPDATE_TO_SEE. It stays in the workflow as it is.", color = c.textSecondary, fontSize = 15.sp)
            else {
                LibraryField("Name", e.words("title"), stepLabel(kind), "automationStepTitle") { e.put("title", js(it.take(80))) }
                KindFields(e, kind.orEmpty())
                ActionLink(if (more) "Fewer options" else "More options", "automationStepMore") { more = !more }
                if (more) MoreFields(e, kind.orEmpty())
            }
            val keep = FlowEdit.keepReason(state.def.steps, id)
            if (keep == null) ActionLink("Remove this step", "automationStepRemove") { removing = true }
            else Text(keep, color = c.textSecondary, fontSize = 13.sp)
        }
    }
    if (removing) AskSheet(
        "Remove this step?", "The steps around it join up." + if (kind == "text" || kind == "call") " Its \"You say yes\" step goes too." else "", "Remove", "automationStepRemoveAsk", onNo = { removing = false },
        onYes = { removing = false; onClose(); state.steps(FlowEdit.remove(state.def.steps, id)) },
    )
}

@Composable
private fun KindFields(e: StepEdit, kind: String) {
    val c = AllternitTheme.colors
    val s = e.step
    when (kind) {
        "bot", "code" -> {
            BotField("Bot", e, "botId")
            WordsField("What to do", e, "instructions", "Say what it should do", 8000)
            BrainField(e)
        }
        "app" -> {
            val app = e.choices.apps.firstOrNull { it.id == s.str("connectorId") }
            MenuField("App", e.choices.apps.map { it.id to it.name }, e.words("connectorId").ifBlank { null }, "automationStepApp", if (e.choices.apps.isEmpty()) "Connect an app first" else "Pick an app") { id ->
                if (id != s.str("connectorId")) e.state.step(e.id) { it.with("connectorId" to js(id), "tool" to js("")) }
            }
            if (app == null || app.tools.isEmpty()) LibraryField("What to do in it", e.words("tool"), "The action's name", "automationStepTool") { e.put("tool", js(it.trim())) }
            else MenuField("What to do in it", app.tools, e.words("tool").ifBlank { null }, "automationStepTool") { e.put("tool", js(it)) }
            PairsField("Details", e, "args", "Add a detail")
            Text("If it changes something, you say yes first.", color = c.textSecondary, fontSize = 13.sp)
        }
        "command" -> LibraryField("Command", e.words("command"), "Runs on your computer", "automationStepCommand", singleLine = false, minHeight = 72) { e.put("command", js(it.take(4000))) }
        "if" -> {
            MenuField("Who decides", listOf("gizzi" to "Gizzi reads it and decides", "rule" to "A rule", "me" to "I do"), s.str("decide"), "automationStepDecide") { d ->
                e.state.step(e.id) { x -> x.with("decide" to js(d)).let { if (d == "rule" && it.child("rule") == null) it.with("rule" to buildJsonObject { put("path", ""); put("op", "eq"); put("value", "") }) else it } }
            }
            WordsField("Question", e, "question", "A question with a yes or no answer", 500)
            if (s.str("decide") == "rule") RuleFields(e)
            if (s.str("decide") == "gizzi") BrainField(e)
        }
        "all" -> {
            MenuField("Goes on when", listOf("all" to "All of them pass", "any" to "At least one passes"), s.str("pass"), "automationStepPass") { e.put("pass", js(it)) }
            FollowField(e)
        }
        "wait" -> WaitFields(e)
        "ask" -> {
            val covers = s.words("covers")
            val steps = e.state.def.steps
            val after = FlowEdit.followers(steps, e.id)
            val known = steps.filter { it.str("id") in covers }
            if (covers.isNotEmpty()) Text("You read everything and say yes before: " + known.joinToString(", ") { it.str("title") ?: stepLabel(it.str("kind")) } + ".", color = c.textPrimary, fontSize = 15.sp)
            else LibraryField("Question", e.words("question"), "What do you want to be asked?", "automationStepQuestion", singleLine = false) { e.put("question", js(it.take(500))) }
            // Texts and calls always bring their own yes. App and iPhone steps can share this one.
            steps.filter { it.str("id") in after && it.str("kind") in setOf("app", "iphone") && (it.str("id") in covers || steps.none { a -> it.str("id") in a.words("covers") }) }.forEach { x ->
                val xid = x.str("id").orEmpty()
                CheckRow("Also covers " + (x.str("title") ?: stepLabel(x.str("kind"))), xid in covers, "automationCovers_$xid") { on ->
                    e.put("covers", JsonArray((if (on) covers + xid else covers - xid).map { JsonPrimitive(it) }))
                }
            }
            MenuField("If you don't answer", listOf("wait" to "Keep waiting", "stop" to "Stop the run"), s.str("ifNoAnswer"), "automationStepNoAnswer") { e.put("ifNoAnswer", js(it)) }
            if (s.str("ifNoAnswer") == "stop") NumberField("Stop after this many hours", e, "stopAfterHours", 72, 1..168)
        }
        "text" -> {
            MenuField("Goes out from", listOf("bot_number" to "A bot's phone number", "my_android" to "My Android", "my_iphone" to "My iPhone"), s.str("from"), "automationStepFrom") { from ->
                // Only a phone knows its own chats: a chat picked before does not go along to a bot's number.
                e.state.step(e.id) { x -> x.with("from" to js(from)).let { if (from == "bot_number") it.without("chatId").let { y -> if (y["to"] == null) y.with("to" to js("")) else y } else it } }
            }
            if (s.str("from") == "bot_number") BotField("Which bot", e, "botId")
            if (s.str("from") == "my_android") Text("On that phone, turn on Messages in Settings, Device Access.", color = c.textSecondary, fontSize = 13.sp)
            if (s.str("from") == "my_iphone") Text("Messages access must be on in Allternit on your iPhone, under Settings, Device Access. Without the Allternit Send Texts shortcut, each text opens on your iPhone and you tap Send there too.", color = c.textSecondary, fontSize = 13.sp)
            if (!s.str("chatId").isNullOrBlank()) {
                Text("Goes to one chat on your phone.", color = c.textPrimary, fontSize = 15.sp)
                ActionLink("Use a phone number", "automationStepUseNumber") { e.state.step(e.id) { it.without("chatId").with("to" to js("")) } }
            } else PeopleField(e, many = true)
            WordsField("Text", e, "body", "What it says", if (s.str("from") == "bot_number") 1600 else 4000)
            Text("You read it and say yes every time before it goes out.", color = c.textSecondary, fontSize = 13.sp)
        }
        "call" -> {
            BotField("Who calls", e, "fromBot")
            PeopleField(e, many = false)
            WordsField("Why", e, "purpose", "What the call is for", 500)
            NumberField("Longest call, in minutes", e, "maxMinutes", 5, 1..30)
            MenuField("Tries", listOf("1" to "Once", "2" to "Twice, if nobody answers"), s.num("tries")?.toInt()?.toString() ?: "1", "automationStepTries") { e.put("tries", JsonPrimitive(it.toInt())) }
            Text("You see who and why, and say yes every time before it calls.", color = c.textSecondary, fontSize = 13.sp)
        }
        "draft" -> {
            MenuField("What kind", listOf("text" to "Text", "email" to "Email", "post" to "Post"), s.str("for"), "automationStepDraftFor") { f -> e.state.step(e.id) { x -> x.with("for" to js(f)).let { if (f == "email") it else it.without("subject") } } }
            WordsField("Who it is for", e, "to", "A name or address", 320, tall = false)
            if (s.str("for") == "email") WordsField("Subject", e, "subject", "Optional", 200, tall = false)
            WordsField("What to write", e, "body", "Say what it should say", 8000)
            Text("A draft never sends.", color = c.textSecondary, fontSize = 13.sp)
        }
        "iphone" -> PhoneFields(e)
        "replay" -> {
            if (s.str("source") == "phone_skill") LibraryField("Recording", e.words("skillId"), "Its id", "automationStepSkill") { e.put("skillId", js(it.trim())) }
            else MenuField("Recording", e.choices.recordings, e.words("skillId").ifBlank { null }, "automationStepSkill", if (e.choices.recordings.isEmpty()) "Record something with Teach first" else "Pick one") { e.put("skillId", js(it)) }
            PairsField("What it needs", e, "inputs", "Add a value")
        }
        "plan" -> {
            WordsField("What to get done", e, "goal", "The whole job, in your words", 2000)
            NumberField("Most helpers at once", e, "maxHelpers", 6, 1..6)
            NumberField("Longest time, in minutes", e, "maxMinutes", 30, 1..120)
            BrainField(e)
        }
    }
}

@Composable
private fun MoreFields(e: StepEdit, kind: String) {
    if (kind != "all") FollowField(e)
    if (kind in setOf("app", "text", "draft", "call")) {
        MenuField("Do it for each", listOf("" to "Just once") + e.results.filter { !it.second.contains("{{start}}") }.map { it.second to it.first }, e.words("forEach"), "automationStepEach") { v -> e.put("forEach", if (v.isEmpty()) null else js(v)) }
        if (e.words("forEach").isNotBlank()) Text("Use \"Each one\" in the fields for the person or thing it is doing now.", color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
    }
    if (kind in setOf("bot", "code", "command")) LibraryField("Folder", e.words("workdir"), "The usual one", "automationStepFolder") { e.put("workdir", if (it.isBlank()) null else js(it)) }
    if (kind == "command") PairsField("Values it can use", e, "env", "Add a value")
    if (kind == "bot" || kind == "code") {
        var typed by remember(e.id) { mutableStateOf(e.step.words("outputFields").joinToString(", ")) }
        LibraryField("Parts to hand on", typed, "Like name, total (optional)", "automationStepOutputs") { v ->
            typed = v
            val names = v.split(',').map { it.trim() }.filter { it.isNotEmpty() }.distinct().take(10)
            e.put("outputFields", if (names.isEmpty()) null else JsonArray(names.map { JsonPrimitive(it) }))
        }
    }
    if (kind == "plan") BotField("Bot", e, "botId", optional = true)
    if (kind == "ask") {
        val before = FlowEdit.ancestors(e.state.def.steps, e.id)
        MenuField("Send back to", listOf("" to "Nobody") + e.state.def.steps.filter { it.str("id") in before }.map { it.str("id").orEmpty() to (it.str("title") ?: stepLabel(it.str("kind"))) }, e.words("sendBackTo"), "automationStepSendBack") { v ->
            e.put("sendBackTo", if (v.isEmpty()) null else js(v))
        }
    } else FailFields(e, kind)
    if (kind != "ask" && kind != "all" && e.step.num("forSeconds") == null) NumberField("Give up after this many minutes", e, "timeoutMinutes", if (kind in setOf("wait", "text", "call", "iphone", "replay")) 1440 else 30, 1..10080)
}

/** What happens when it doesn't work. Texts and calls are never tried again by themselves. */
@Composable
private fun FailFields(e: StepEdit, kind: String) {
    val f = e.step.child("onFail")
    val doing = f.str("do") ?: "stop"
    val sends = kind == "text" || kind == "call"
    val options = listOfNotNull("stop" to "Stop", "ask" to "Ask me", if (sends && doing != "retry") null else "retry" to "Try again")
    fun set(next: JsonObject) = e.put("onFail", next)
    MenuField("If it doesn't work", options, doing, "automationStepFail") { d -> set((f ?: JsonObject(emptyMap())).with("do" to js(d)).let { if (d == "retry") it else it.without("goTo") }) }
    if (doing == "retry") {
        val before = FlowEdit.ancestors(e.state.def.steps, e.id)
        MenuField("Start again from", listOf("" to "This step") + e.state.def.steps.filter { it.str("id") in before }.map { it.str("id").orEmpty() to (it.str("title") ?: stepLabel(it.str("kind"))) }, f.str("goTo").orEmpty(), "automationStepGoTo") { v ->
            set((f ?: JsonObject(emptyMap())).let { if (v.isEmpty()) it.without("goTo") else it.with("goTo" to js(v)) })
        }
        MenuField("Tries", (1..10).map { "$it" to "$it" }, (f.num("maxTries")?.toInt() ?: 3).toString(), "automationStepMaxTries") { v -> set((f ?: JsonObject(emptyMap())).with("maxTries" to JsonPrimitive(v.toInt()))) }
    }
}

// The parts

@Composable
private fun BotField(label: String, e: StepEdit, key: String, optional: Boolean = false) {
    val bots = e.store.bots.map { it.id to it.name }
    MenuField(label, if (optional) listOf("" to "Gizzi picks") + bots else bots, e.words(key).ifBlank { if (optional) "" else null }, "automationStepBot", if (bots.isEmpty()) "Create a bot first" else "Pick a bot") { v ->
        e.put(key, if (v.isEmpty()) null else js(v))
    }
}

@Composable
private fun BrainField(e: StepEdit) {
    BrainPicker(e.state, e.choices, e.step.str("brain"), if (e.state.def.brain != null) "The workflow's brain" else "The bot's own") { v -> e.put("brain", v) }
}

/** The brain it runs on. A plan is explained before it is used; [none] names what runs with nothing picked. */
@Composable
internal fun BrainPicker(state: EditorState, choices: FlowChoices, brain: String?, none: String, apply: (JsonElement?) -> Unit) {
    val scope = rememberCoroutineScope()
    MenuField("Brain", listOf("" to none) + choices.brains, brain.orEmpty(), "automationBrain") { v -> if (v.isEmpty()) apply(null) else scope.launch { state.pickBrain(v, apply) } }
}

/** A field of words, with a menu that puts an earlier result in. What it uses is named under it. */
@Composable
private fun WordsField(label: String, e: StepEdit, key: String, placeholder: String, max: Int, tall: Boolean = true) {
    val v = e.words(key)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LibraryField(label, v, placeholder, "automationStep_$key", singleLine = !tall, minHeight = if (tall) 88 else 48) { e.put(key, js(it.take(max))) }
        ResultMenu(e, v) { ref -> if (v.length + ref.length < max) e.put(key, js(if (v.isBlank()) ref else v.trimEnd() + " " + ref)) }
    }
}

@Composable
private fun ResultMenu(e: StepEdit, now: String, onPick: (String) -> Unit) {
    val options = (if (e.words("forEach").isNotBlank()) listOf("Each one" to "{{item}}") else emptyList()) + e.results
    MenuField("", options.map { it.second to it.first }, null, "automationStepInsert", "Use an earlier result", onPick)
    val used = options.filter { it.second in now }.joinToString(", ") { it.first }
    if (used.isNotEmpty()) Text("Uses: $used", color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
}

/** Any phone number, typed as people write them, or a number from an earlier result. */
@Composable
private fun PeopleField(e: StepEdit, many: Boolean) {
    val to = e.step["to"]
    val stored = if (to is JsonArray) e.step.words("to") else listOfNotNull(e.step.str("to")?.takeIf { it.isNotBlank() })
    var typed by remember(e.id) { mutableStateOf(stored.joinToString(", ")) }
    fun set(v: String) {
        typed = v
        val list = (if (many) v.split(',', ';', '\n') else listOf(v)).map { FlowEdit.phone(it) }.filter { it.isNotEmpty() }.distinct()
        e.put("to", if (many && list.size > 1) JsonArray(list.map { JsonPrimitive(it) }) else js(list.firstOrNull().orEmpty()))
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LibraryField(if (many) "Phone numbers" else "Phone number", typed, if (many) "+1 612 555 0142, one or more" else "+1 612 555 0142", "automationStepTo", singleLine = !many) { set(it) }
        val shown = stored.filter { it !in typed }
        if (shown.isNotEmpty()) Text("Goes to " + shown.joinToString(", "), color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
        ResultMenu(e, typed) { ref -> set(if (many && typed.isNotBlank()) typed.trimEnd().trimEnd(',') + ", " + ref else ref) }
    }
}

@Composable
private fun NumberField(label: String, e: StepEdit, key: String, usual: Int, range: IntRange) {
    val stored = e.step.num(key)?.toInt()
    var typed by remember(e.id, key) { mutableStateOf(stored?.toString().orEmpty()) }
    LibraryField(label, typed, "$usual", "automationStep_$key") { v ->
        typed = v.filter { it.isDigit() }.take(5)
        val n = typed.toIntOrNull()
        e.put(key, JsonPrimitive((n ?: usual).coerceIn(range)))
    }
    if (typed.toIntOrNull()?.let { it !in range } == true) Text("Between ${range.first} and ${range.last}.", color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
}

/** Named values. One that isn't plain words (a list, a number) shows as it is written and keeps its type. */
@Composable
private fun PairsField(label: String, e: StepEdit, key: String, add: String) {
    val o = e.step.child(key) ?: JsonObject(emptyMap())
    var name by remember(e.id, key) { mutableStateOf("") }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        FieldLabel(label)
        o.forEach { (k, v) ->
            val plain = v is JsonPrimitive && v.isString
            var typed by remember(e.id, key, k) { mutableStateOf(if (v is JsonPrimitive) v.content else v.toString()) }
            fun set(t: String) { typed = t; e.put(key, o.with(k to if (plain) js(t) else (runCatching { ApiJson.default.parseToJsonElement(t) }.getOrNull() ?: js(t)))) }
            LibraryField(plainKey(k), typed, "", "automationPair_$k", singleLine = false) { set(it) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) { if (plain) ResultMenu(e, typed) { ref -> set(if (typed.isBlank()) ref else "$typed $ref") } }
                ActionLink("Remove", "automationPairRemove_$k") { e.put(key, o.without(k)) }
            }
        }
        LibraryField("", name, "Name of it", "automationPairName") { name = it }
        ActionLink(add, "automationPairAdd", enabled = name.isNotBlank() && name.trim() !in o) { e.put(key, o.with(name.trim() to js(""))); name = "" }
    }
}

@Composable
private fun RuleFields(e: StepEdit) {
    val r = e.step.child("rule") ?: JsonObject(emptyMap())
    val op = r.str("op") ?: "eq"
    fun set(k: String, v: String) = e.put("rule", r.with(k to js(v)))
    MenuField("Check", e.results.map { it.second.removeSurrounding("{{", "}}") to it.first }, r.str("path")?.ifBlank { null }, "automationRulePath") { set("path", it) }
    MenuField("Is it", listOf("eq" to "The same as", "ne" to "Not the same as", "contains" to "Has in it", "gt" to "More than", "gte" to "At least", "lt" to "Less than", "lte" to "At most", "exists" to "There at all", "empty" to "Empty"), op, "automationRuleOp") { set("op", it) }
    if (op != "exists" && op != "empty") {
        // A number stays a number, so "more than 5" compares as one.
        LibraryField("This", r.str("value").orEmpty(), "A word or a number", "automationRuleValue") { v -> e.put("rule", r.with("value" to (v.toLongOrNull()?.let { JsonPrimitive(it) } ?: js(v)))) }
    }
}

private val WAIT_UNITS = listOf("60" to "Minutes", "3600" to "Hours", "86400" to "Days")

@Composable
private fun WaitFields(e: StepEdit) {
    val event = e.step.child("event")
    val type = event.str("type") ?: "time"
    MenuField("Wait for", listOf("time" to "Some time", "reply" to "A reply to a text", "github_checks" to "GitHub checks"), type, "automationWaitType") { t ->
        if (t != type) e.state.step(e.id) { s ->
            when (t) {
                "time" -> s.without("event").with("forSeconds" to JsonPrimitive(3600))
                "reply" -> s.without("forSeconds").with("event" to buildJsonObject { put("type", "reply"); put("ofStep", "") })
                else -> s.without("forSeconds").with("event" to buildJsonObject { put("type", "github_checks"); put("repo", ""); put("ref", "") })
            }
        }
    }
    when (type) {
        "time" -> {
            val seconds = e.step.num("forSeconds")?.toLong() ?: 3600L
            var unit by remember(e.id) { mutableStateOf(if (seconds % 86400 == 0L) 86400L else if (seconds % 3600 == 0L) 3600L else 60L) }
            var typed by remember(e.id) { mutableStateOf((seconds / unit).toString()) }
            fun set() { e.put("forSeconds", JsonPrimitive(((typed.toLongOrNull() ?: 1L) * unit).coerceIn(60L, 604800L))) }
            LibraryField("How long", typed, "1", "automationWaitCount") { v -> typed = v.filter { it.isDigit() }.take(5); set() }
            MenuField("", WAIT_UNITS, unit.toString(), "automationWaitUnit") { unit = it.toLong(); set() }
            Text("From a minute up to 7 days.", color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
        }
        "reply" -> {
            val before = FlowEdit.ancestors(e.state.def.steps, e.id)
            MenuField("Reply to", e.state.def.steps.filter { it.str("id") in before && it.str("kind") == "text" }.map { it.str("id").orEmpty() to (it.str("title") ?: "Text") }, event.str("ofStep")?.ifBlank { null }, "automationWaitOf", "Add a text before this") { v ->
                e.put("event", event.orEmpty().let { JsonObject(it) }.with("ofStep" to js(v)))
            }
        }
        "github_checks" -> {
            val o = JsonObject(event.orEmpty())
            LibraryField("Repository", o.str("repo").orEmpty(), "owner/name", "automationWaitRepo") { e.put("event", o.with("repo" to js(it.trim()))) }
            LibraryField("Branch or commit", o.str("ref").orEmpty(), "main", "automationWaitRef") { e.put("event", o.with("ref" to js(it.trim()))) }
        }
        else -> Text(UPDATE_TO_SEE, color = AllternitTheme.colors.textSecondary, fontSize = 13.sp)
    }
}

@Composable
private fun PhoneFields(e: StepEdit) {
    val s = e.step
    val shortcut = s["shortcut"] != null
    MenuField("What to use", listOf("action" to "An app's action", "shortcut" to "One of my shortcuts"), if (shortcut) "shortcut" else "action", "automationPhoneMode") { m ->
        e.state.step(e.id) { x -> if (m == "shortcut") x.without("action").without("params").with("shortcut" to (x["shortcut"] ?: js(""))) else x.without("shortcut").with("action" to (x["action"] ?: js("")), "params" to (x["params"] ?: JsonObject(emptyMap()))) }
    }
    if (shortcut) {
        LibraryField("Shortcut", e.words("shortcut"), "Its name on your iPhone", "automationPhoneShortcut") { e.put("shortcut", js(it.take(80))) }
        return
    }
    val app = e.choices.iphone.firstOrNull { it.id == s.str("app") }
    MenuField("App", e.choices.iphone.map { it.id to it.name }, s.str("app"), "automationPhoneApp") { id -> if (id != s.str("app")) e.state.step(e.id) { it.with("app" to js(id), "action" to js(""), "params" to JsonObject(emptyMap())) } }
    MenuField("Action", app?.actions.orEmpty().map { it.id to it.title }, e.words("action").ifBlank { null }, "automationPhoneAction") { id ->
        val fields = app?.actions?.firstOrNull { it.id == id }?.params.orEmpty()
        val had = s.child("params")
        e.state.step(e.id) { it.with("action" to js(id), "params" to JsonObject(fields.associateWith { p -> had?.get(p) ?: js("") })) }
    }
    PairsField("Details", e, "params", "Add a detail")
}

@Composable
private fun CheckRow(label: String, on: Boolean, testTag: String, onChange: (Boolean) -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag(testTag).toggleable(value = on, role = Role.Checkbox, onValueChange = onChange),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Checkbox(on, null, colors = CheckboxDefaults.colors(checkedColor = c.textPrimary, checkmarkColor = c.bgPrimary, uncheckedColor = c.borderStrong))
        Text(label, color = c.textPrimary, fontSize = 15.sp)
    }
}

/** The steps right before this one. Two steps after the same one run side by side. */
@Composable
private fun FollowField(e: StepEdit) {
    val steps = e.state.def.steps
    val after = e.step.words("after")
    val later = FlowEdit.followers(steps, e.id)
    val others = FlowEdit.ordered(steps).filter { it.str("id") != e.id && it.str("id") !in later }
    if (others.isNotEmpty()) Column {
        FieldLabel("Starts after")
        others.forEach { o ->
            val oid = o.str("id").orEmpty()
            CheckRow(o.str("title") ?: stepLabel(o.str("kind")), oid in after, "automationAfter_$oid") { on -> e.state.steps(FlowEdit.follow(steps, e.id, if (on) after + oid else after - oid)) }
        }
    }
    val asks = others.filter { it.str("kind") == "if" && it.str("id") in after }
    if (asks.isNotEmpty()) {
        val b = e.step.child("branch")
        MenuField("Runs when", listOf("" to "Either way") + asks.flatMap { q -> listOf("yes", "no").map { "${q.str("id")}:$it" to "${q.str("title") ?: "It"}: $it" } }, b?.let { "${it.str("of")}:${it.str("is")}" }.orEmpty(), "automationBranch") { v ->
            e.put("branch", if (v.isEmpty()) null else buildJsonObject { put("of", v.substringBefore(':')); put("is", v.substringAfter(':')) })
        }
    }
}
