package com.allternit.feature.automation

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiJson
import com.allternit.core.api.ApiResult
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** One edit from open to saved. The whole definition is kept as JSON, so what this app can't show is saved back as it came. */
internal class EditorState(val target: EditTarget, private val store: AutomationStore) {
    var def by mutableStateOf(target.def)
    /** What the server has, to know if anything changed. */
    private var base by mutableStateOf(target.def)
    /** An older one-step task: it saves through the routine routes until it needs more than they hold. */
    var routine by mutableStateOf(target.routine)
        private set
    var busy by mutableStateOf(false)
        private set
    var notice by mutableStateOf(target.notice)
    var problems by mutableStateOf<List<FlowProblem>>(emptyList())
        private set
    /** The version someone else saved while this one was open. */
    var newer by mutableStateOf<FlowDef?>(null)
        private set
    /** A plan to read about before it is used. */
    var asking by mutableStateOf<PlanAsk?>(null)
    var askError by mutableStateOf<String?>(null)
        private set
    private var accepted: Set<String>? = null

    class PlanAsk(val plan: PlanBrain, val apply: (JsonElement?) -> Unit, val brain: String)

    private val flows get() = store.flows
    val saved: Boolean get() = routine != null || def.id.isNotEmpty()
    val changed: Boolean get() = def != base
    val dirty: Boolean get() = !saved || changed
    val oneStep: Boolean get() = def.steps.size == 1 && def.steps[0].str("kind") == "bot"

    fun set(vararg pairs: Pair<String, JsonElement>) { def = def.with(*pairs); problems = emptyList() }
    fun steps(next: List<JsonObject>) { def = def.withSteps(next); problems = emptyList() }
    fun step(id: String, f: (JsonObject) -> JsonObject) = steps(FlowEdit.change(def.steps, id, f))
    fun problemsOf(id: String): List<FlowProblem> = problems.filter { it.stepId == id }

    /** Picks a brain; a plan that was never accepted for tasks is explained first, and only used after a yes. */
    suspend fun pickBrain(id: String, apply: (JsonElement?) -> Unit) {
        val plan = planBrain(id)
        if (plan == null) { apply(js(id)); return }
        val known = accepted ?: flows.client.consents().orNull()?.also { accepted = it }
        if (known != null && plan.vendor in known) apply(js(id)) else { askError = null; asking = PlanAsk(plan, apply, id) }
    }

    suspend fun acceptPlan() {
        val a = asking ?: return
        if (busy) return
        busy = true
        when (val r = flows.client.accept(a.plan.vendor)) {
            is FlowResult.Ok -> { accepted = accepted.orEmpty() + a.plan.vendor; a.apply(js(a.brain)); asking = null }
            is FlowResult.Fail -> askError = r.message
        }
        busy = false
    }

    /** True when it is saved. Anything missing is in [problems], anything else in [notice]. */
    suspend fun save(): Boolean {
        if (busy) return false
        problems = FlowEdit.problems(def)
        if (problems.isNotEmpty()) return false
        busy = true
        notice = null
        newer = null
        return try { write() } finally { busy = false }
    }

    private suspend fun write(): Boolean {
        val t = routine
        if (flows.place == FlowPlace.Computer && FlowEdit.staysRoutine(def) && (t != null || def.id.isEmpty())) return writeRoutine(t)
        if (t != null) {
            // It needs more than the older record holds: move it over, then save this edit onto it.
            when (val m = flows.client.fromRoutine(t.id)) {
                is FlowResult.Ok -> { base = m.value; def = FlowEdit.overMoved(m.value, def); routine = null }
                is FlowResult.Fail -> { notice = m.message; return false }
            }
        }
        return when (val r = if (def.id.isEmpty()) flows.client.create(def, flows.api) else flows.client.save(def, flows.api)) {
            is FlowResult.Ok -> { def = r.value; base = r.value; flows.saved(r.value); true }
            is FlowResult.Fail -> { refused(r); false }
        }
    }

    private suspend fun writeRoutine(t: AutoTask?): Boolean {
        val step = def.steps.single()
        val time = def.start.child("schedule")
        val cron = time.str("expression").orEmpty()
        val zone = time.str("timezone") ?: tz()
        val words = step.str("instructions").orEmpty()
        val bot = step.str("botId").orEmpty()
        val r = if (t == null) store.api.createRoutine(def.name, words, bot, cron, zone = zone)
        else store.api.saveRoutine(t, def.name, words, bot, cron.takeIf { time != base.start.child("schedule") }, zone)
        if (r !is AResult.Ok) { notice = (r as? AResult.Failed)?.message ?: "Connect a computer to do that."; return false }
        if (def.enabled != (t?.isActive ?: true) && t != null) {
            val on = store.api.setEnabled(t, def.enabled)
            if (on !is AResult.Ok) { notice = (on as? AResult.Failed)?.message ?: "Connect a computer to do that."; return false }
        }
        base = def
        return true
    }

    private suspend fun refused(r: FlowResult.Fail) {
        notice = r.message
        when (r.code) {
            "stale_version" -> flows.client.flow(def.id, flows.api).orNull()?.let { newer = it; notice = null }
            "invalid_definition", "approval_step_missing" -> if (flows.place == FlowPlace.Computer) flows.client.problems(def).takeIf { it.isNotEmpty() }?.let { problems = it; notice = null }
            "plan_consent_required" -> planOf(def)?.let { (plan, id) -> accepted = null; askError = null; asking = PlanAsk(plan, { }, id) }
        }
    }

    private fun planOf(d: FlowDef): Pair<PlanBrain, String>? =
        (listOf(d.brain) + d.steps.map { it.str("brain") }).firstNotNullOfOrNull { id -> planBrain(id)?.let { it to id.orEmpty() } }

    /** A webhook start with no address yet: the editor stays open after the save to give it one. */
    val needsAddress: Boolean get() = def.id.isNotEmpty() && def.start.str("source") == "webhook" && def.start.str("triggerId") == null && flows.place == FlowPlace.Computer

    /** Reads the task again after the server changed it. Only called with nothing unsaved. */
    suspend fun reload() {
        val unsaved = changed
        when (val r = flows.client.flow(def.id, flows.api)) {
            is FlowResult.Ok -> if (!unsaved) { def = r.value; base = r.value; flows.saved(r.value) }
            is FlowResult.Fail -> notice = r.message
        }
    }

    /** Shows the other version; this edit is dropped. */
    fun takeNewer() { newer?.let { def = it; base = it }; newer = null }
    /** Keeps this edit: the next save goes on top of the newer version. */
    fun keepMine() { newer?.let { n -> base = n; def = def.with("version" to JsonPrimitive(n.version)) }; newer = null }
}

/** What the pickers offer. Every list may be empty: then the field takes typed words. */
internal class FlowChoices(
    val brains: List<Pair<String, String>> = emptyList(),
    /** An app's id, its name and what it can do. */
    val apps: List<AppChoice> = emptyList(),
    val recordings: List<Pair<String, String>> = emptyList(),
    val iphone: List<PhoneApp> = emptyList(),
) {
    class AppChoice(val id: String, val name: String, val tools: List<Pair<String, String>>)
    class PhoneAction(val id: String, val title: String, val params: List<String>)
    class PhoneApp(val id: String, val name: String, val actions: List<PhoneAction>)

    /** Allternit Cloud's first model, for "Use Allternit Cloud". */
    val cloud: String? get() = brains.firstOrNull { it.first.substringBefore('/').startsWith("allternit") }?.first

    companion object {
        private fun rows(r: ApiResult<JsonElement>, vararg keys: String): List<JsonObject> {
            val v = (r as? ApiResult.Ok)?.value ?: return emptyList()
            val a = v as? JsonArray ?: keys.firstNotNullOfOrNull { (v as? JsonObject)?.get(it) as? JsonArray }
            return a.orEmpty().mapNotNull { it as? JsonObject }
        }

        suspend fun load(context: Context, backend: ChatBackend): FlowChoices {
            val brains = rows(LibraryNet.get("models"), "models", "items").mapNotNull { m ->
                val raw = m.str("id") ?: return@mapNotNull null
                val from = m.str("provider") ?: m.str("providerId")
                val id = if ('/' in raw || from == null) raw else "$from/$raw"
                // A plan that goes through our servers works in chat only, never in a task.
                if ('/' !in id || isChatOnlyBrain(id)) null else id to (m.str("name") ?: m.str("displayName") ?: raw) + (planBrain(id)?.let { " · your ${it.plan}" } ?: "")
            }.distinctBy { it.first }
            val apps = rows(LibraryNet.get("connectors"), "connectors", "items").mapNotNull { a ->
                val id = a.str("id") ?: return@mapNotNull null
                val tools = (a["tools"] as? JsonArray).orEmpty().mapNotNull { t ->
                    val tool = (t as? JsonPrimitive)?.contentOrNull ?: (t as? JsonObject)?.let { it.str("name") ?: it.str("id") } ?: return@mapNotNull null
                    tool to ((t as? JsonObject).str("title") ?: plainKey(tool.removePrefix("$id.").replace('.', ' ')))
                }
                AppChoice(id, a.str("name") ?: plainKey(id), tools)
            }.sortedBy { it.name.lowercase() }
            val recordings = (backend.runtimeJson("GET", "/api/har-derived-api/teach/skills", null) as? RuntimeCall.Ok)?.body?.obj.list("skills")
                .mapNotNull { s -> s.str("id")?.let { it to (s.str("title")?.ifBlank { null } ?: "Untitled recording") } }
            return FlowChoices(brains, apps, recordings, phone(context))
        }

        private fun phone(context: Context): List<PhoneApp> = runCatching {
            val text = context.resources.openRawResource(R.raw.iphone_actions).bufferedReader().use { it.readText() }
            ApiJson.default.parseToJsonElement(text).obj.list("apps").map { a ->
                PhoneApp(a.str("id").orEmpty(), a.str("name").orEmpty(), a.list("actions").map { PhoneAction(it.str("id").orEmpty(), it.str("title").orEmpty(), it.words("params")) })
            }
        }.getOrDefault(emptyList())
    }
}
