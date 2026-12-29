package com.allternit.feature.office.company

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.BotsApi
import com.allternit.feature.bots.BotsResult
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.ChatSendRequest
import com.allternit.feature.chat.ChatViewModel
import com.allternit.feature.chat.SessionContext
import com.allternit.feature.office.OfficeFeature
import java.io.File
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** The copies of each company on this phone, one file per account and organization, so Office opens offline. */
internal object CompanyDevice {
    private const val DIR = "office-company"

    private fun file(context: Context, user: String, org: String): File {
        val name = MessageDigest.getInstance("SHA-256").digest("$user:$org".toByteArray()).joinToString("") { "%02x".format(it) }
        return File(File(context.filesDir, DIR), "$name.json")
    }

    fun read(context: Context, user: String, org: String): Kept? = runCatching { file(context, user, org).takeIf { it.exists() }?.readText()?.let { Kept.from(it) } }.getOrNull()

    fun write(context: Context, user: String, org: String, kept: Kept) {
        runCatching {
            val to = file(context, user, org)
            to.parentFile?.mkdirs()
            // Written beside, then moved over: a stop halfway never leaves half a company.
            val next = File(to.parentFile, "${to.name}.new")
            next.writeText(kept.json().toString())
            if (!next.renameTo(to)) { to.delete(); next.renameTo(to) }
        }
    }

    /** Whether any copy here still has changes the account does not. */
    fun hasUnsaved(context: Context): Boolean =
        File(context.filesDir, DIR).listFiles().orEmpty().any { f -> f.name.endsWith(".json") && runCatching { Kept.from(f.readText())?.dirty == true }.getOrDefault(false) }

    fun clear(context: Context) { File(context.filesDir, DIR).deleteRecursively() }
}

internal enum class CompanyTrouble(val text: String) {
    Offline("You’re offline. Your changes are kept on this device and save when you’re back."),
    SignIn("Sign in again to save your company to your account. Your changes are kept on this device."),
    Big("Your company has more text than your account can keep. Remove a document you don’t need."),
    Failed("Your changes did not save to your account. They are kept on this device."),
    Changed("Your company changed on another device, so the newest version was opened."),
    Load("Your company could not be opened."),
    /** The sign-in ended before it could be opened, and there is no copy here. */
    Account("Sign in again to open your company"),
}

/**
 * [LibraryNet.send] with the person's own proof. Platform #4033 adds the real one as a member of [LibraryNet], and a member
 * always wins over this extension, so it takes over by itself at the merge; delete this then. Until then no proof goes out
 * and the computer refuses to loosen a rule.
 */
private suspend fun LibraryNet.sendAsPerson(method: String, path: String, body: JsonElement? = null): ApiResult<JsonElement> = send(method, path, body)

/** One screen of the company, kept here so coming back from a chat or a room opens where the person was. */
internal data class CompanyPlace(val page: String, val item: String? = null)

/**
 * The company of one account and organization: loads the record once, then saves every change a moment after it is made
 * (web live.tsx `useRecord` and `Live`). It outlives the screen, so a save, a job or a team being made is never cut off
 * by leaving Office. State is read and written on the main thread only.
 */
internal class CompanyStore private constructor(private val app: Context, val user: String, val org: String, private val you: String) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    private val disk = Dispatchers.IO.limitedParallelism(1)

    /** This account must still be the signed-in one: a late save never lands in someone else's account. */
    private fun mine(): Boolean = (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.let { it.userId == user && (it.organizationId ?: PERSONAL) == org } == true

    private val account = CompanyAccount(org) { method, path, body ->
        if (!mine()) AccountReply(401)
        else when (val r = LibraryNet.account(method, path, body)) {
            is ApiResult.Ok -> AccountReply(200, r.value)
            is ApiResult.HttpError -> AccountReply(r.status)
            is ApiResult.Network -> AccountReply(0)
            is ApiResult.Decode -> AccountReply(502)
        }
    }

    var kept by mutableStateOf<Kept?>(null); private set
    var trouble by mutableStateOf<CompanyTrouble?>(null); private set
    var catalog by mutableStateOf<CompanyCatalog?>(null); private set
    /** Something that did not work, in plain words, until the person closes it. */
    var problem by mutableStateOf<String?>(null)
    var path by mutableStateOf(listOf<CompanyPlace>())
    var reading by mutableStateOf(false); private set
    /** The parts of the company and how far each is, from the press on Create until its last screen is left. Null when it is not creating. */
    var making by mutableStateOf<List<MakePart>?>(null); private set
    private var working = false

    /** The open company belongs to who is signed in now. */
    val isMine: Boolean get() = !closed && mine()
    /** Choices count only before the company is made. After that only its progress is left to show. */
    val canSetUp: Boolean get() = isMine && catalog != null && making == null && company?.flag("made") == false

    val company: JsonObject? get() = kept?.company

    private var timer: Job? = null
    private var saving = false
    private var saveAgain = false
    private var loading = false
    @Volatile private var closed = false

    private fun close() { closed = true; scope.cancel() }

    // MARK: The record

    private fun keep(next: Kept) {
        kept = next
        if (!closed) scope.launch(disk) { if (!closed) CompanyDevice.write(app, user, org, next) }
    }

    /** Opening Office, and coming back to it: what another device saved is picked up, unless something here is unsaved. */
    fun open() {
        scope.launch {
            if (catalog == null) catalog = withContext(Dispatchers.IO) { runCatching { CompanyCatalog.load(app) }.getOrNull() }
            if (kept == null) withContext(disk) { CompanyDevice.read(app, user, org) }?.let { if (kept == null) kept = it }
            load()
            checkCaps()
        }
    }

    fun retry() { scope.launch { if (kept?.dirty == true) push() else load() } }

    fun dismissTrouble() { trouble = null }

    private suspend fun load() {
        if (loading || saving || timer?.isActive == true) return
        loading = true
        var send = false
        try {
            val r = account.load()
            val here = kept
            when (r) {
                is CompanyLoad.Failed -> trouble = when { here == null -> if (r.status == 401) CompanyTrouble.Account else CompanyTrouble.Load; r.status == 401 -> CompanyTrouble.SignIn; r.status == 0 -> CompanyTrouble.Offline; here.dirty -> CompanyTrouble.Failed; else -> null }
                is CompanyLoad.Ok -> {
                    val theirs = r.kept
                    trouble = null
                    when {
                        // A company nobody touched makes no row in the account.
                        theirs == null && here != null && here.rev == null && !here.dirty -> Unit
                        theirs == null && here != null -> { keep(here.copy(id = null, rev = null, dirty = true)); send = true }
                        theirs == null -> keep(Kept(null, null, false, blankCompany(you)))
                        here?.dirty == true && here.rev == theirs.rev -> send = true
                        here?.rev != theirs.rev || here == null -> { keep(theirs); if (here?.dirty == true) trouble = CompanyTrouble.Changed }
                    }
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // A record this app cannot read stays as it is in the account.
            trouble = if (kept == null) CompanyTrouble.Load else CompanyTrouble.Failed
        } finally {
            loading = false
        }
        if (send) push()
    }

    private suspend fun push() {
        val k = kept ?: return
        if (saving) { saveAgain = true; return }
        saving = true
        try {
            when (val r = account.save(k)) {
                is CompanySave.Ok -> {
                    val now = kept ?: k
                    keep(now.copy(id = r.id, rev = r.rev, dirty = now.company !== k.company))
                    trouble = null
                }
                is CompanySave.Failed -> trouble = when (r.why) {
                    SaveProblem.Offline -> CompanyTrouble.Offline
                    SaveProblem.SignIn -> CompanyTrouble.SignIn
                    SaveProblem.Big -> CompanyTrouble.Big
                    SaveProblem.Failed -> CompanyTrouble.Failed
                    SaveProblem.Changed -> {
                        val theirs = (account.load() as? CompanyLoad.Ok)?.kept
                        if (theirs != null) { keep(theirs); CompanyTrouble.Changed } else CompanyTrouble.Failed
                    }
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            trouble = CompanyTrouble.Failed
        } finally {
            saving = false
        }
        if (saveAgain) { saveAgain = false; if (kept?.dirty == true) push() }
    }

    /** Saves what is still unsaved now, instead of a moment later. */
    private suspend fun flush() {
        if (kept == null) withContext(disk) { CompanyDevice.read(app, user, org) }?.let { if (kept == null) kept = it }
        timer?.cancel()
        timer = null
        // A save or a load on its way decides the revision, so this waits for it.
        while (saving || loading) delay(50)
        if (kept?.dirty == true && mine()) push()
    }

    /** Waits for the copies already on their way to this phone's storage. */
    private suspend fun settle() = withContext(disk) { }

    /** One change to the raw record. It is kept on this phone at once and saved to the account a moment later. */
    fun edit(change: (JsonObject) -> JsonObject) {
        val k = kept ?: return
        val next = change(k.company)
        if (next == k.company) return
        keep(k.copy(company = next, dirty = true))
        timer?.cancel()
        timer = scope.launch { delay(900); timer = null; push() }
    }

    /** One change to Set up's draft, from a page or from 3D. */
    fun change(change: (CompanyDraft) -> CompanyDraft) {
        val list = catalog ?: return
        edit { c ->
            val was = c.section("setup")
            val next = change(CompanyDraft(was, list)).saved
            if (next == was) c else c.with("setup", next)
        }
    }

    // MARK: What the computer holds its bots to

    /** The person's change to one bot's rule on its way to the computer ([why] null), or why it did not get there. */
    private data class CapWork(val edits: Set<CapPart>, val why: CapTrouble?)

    /** The caps as the computer last gave them. Null until it answered, and again when it stops answering. */
    var caps by mutableStateOf<CapBook?>(null); private set
    /** Why they could not be read. */
    private var capTrouble by mutableStateOf<CapTrouble?>(null)
    private var capWork by mutableStateOf<Map<String, CapWork>>(emptyMap())
    /** One call at a time, so each write carries the version the last one left. */
    private val capLock = Mutex()

    /** Where a bot's rule stands on the computer, against the seats it holds here. */
    fun capState(bot: String): CapState {
        val work = capWork[bot]
        if (work != null) return if (work.why == null) CapState.Saving else CapState.Trouble(work.why)
        capTrouble?.let { return CapState.Trouble(it) }
        val book = caps ?: return CapState.Checking
        val want = company?.capFor(bot)?.second ?: SeatCap.NONE
        val row = book.rows[bot]
        val has = row?.cap ?: SeatCap.NONE
        return when {
            has == want -> CapState.Applied(has, row?.spentToday ?: 0L)
            SeatCap.tighter(has, want) == has -> CapState.Stricter(has)
            else -> CapState.Different(has)
        }
    }

    /** Bots that left their seat here and are still held to its rule: only the person can lift it. */
    fun capsLeftBehind(): List<Pair<String, SeatCap>> =
        caps?.rows.orEmpty().filter { (bot, row) -> (row.org.isNullOrEmpty() || row.org == org) && row.cap != SeatCap.NONE && company?.capFor(bot) == null }.map { (bot, row) -> bot to row.cap }

    /** Compares only. Nothing is written until the person changes a rule, an amount or who holds a seat. */
    private suspend fun checkCaps() = capLock.withLock {
        readCaps()
        capWork = capWork.filterValues { it.why == null }
    }

    private suspend fun readCaps(): CapTrouble? {
        val r = if (mine()) LibraryNet.get("office/seat-caps") else ApiResult.HttpError(401, null, null)
        val book = CapBook.from((r as? ApiResult.Ok)?.value)
        val why = CapTrouble.of(r) ?: if (book == null) CapTrouble.Failed else null
        caps = book
        capTrouble = why
        return why
    }

    /**
     * Puts the rule of [bot]'s seat on the computer after the person changed it. Only [edits], the parts the person changed
     * themselves, may get looser there; a new holder ([edits] empty) only tightens.
     */
    fun syncCap(bot: String?, edits: Set<CapPart>) {
        if (bot == null) return
        capWork = capWork + (bot to CapWork(capWork[bot]?.edits.orEmpty() + edits, null))
        scope.launch { capLock.withLock { putCap(bot) } }
    }

    /** Try again, with the change that did not get there. */
    fun retryCap(bot: String) {
        if (capWork[bot] != null) syncCap(bot, emptySet()) else scope.launch { checkCaps() }
    }

    private suspend fun putCap(bot: String) {
        val work = capWork[bot] ?: return
        if (work.why != null) return
        var why = if (caps == null) readCaps() else null
        val book = caps
        if (why == null && book != null) {
            val held = company?.capFor(bot)
            val row = book.rows[bot]
            val has = row?.cap ?: SeatCap.NONE
            val next = SeatCap.next(held?.second ?: SeatCap.NONE, has, work.edits)
            val moved = next != SeatCap.NONE && (row?.seat != held?.first?.id || row?.org != org)
            if (next != has || moved) {
                val path = "office/seat-caps/${LibraryNet.escape(bot)}"
                val body = next.body(held?.first?.id, org, row?.version)
                why = CapTrouble.of(if (!mine()) ApiResult.HttpError(401, null, null) else if (work.edits.isEmpty()) LibraryNet.send("PUT", path, body) else LibraryNet.sendAsPerson("PUT", path, body))
                // Read back: the rule counts as applied only when the computer says it has it.
                if (why == null || why == CapTrouble.Changed) readCaps()?.let { why = it }
            }
        }
        // A newer change waits for its turn. After a change made elsewhere nothing here is sent again by itself.
        if (capWork[bot] === work || why == CapTrouble.Changed) {
            capWork = if (why == null) capWork - bot else capWork + (bot to CapWork(if (why == CapTrouble.Changed) emptySet() else work.edits, why))
        }
    }

    // MARK: Where the person is

    fun go(page: String, item: String? = null) { path = path + CompanyPlace(page, item) }
    /** Changes what the open page shows, without a step to go back through. */
    fun show(item: String?) { path.lastOrNull()?.let { path = path.dropLast(1) + it.copy(item = item) } }
    /** False when there is nothing left to go back to inside the company. */
    fun back(): Boolean { if (path.isEmpty()) return false; path = path.dropLast(1); return true }

    // MARK: Documents

    fun addFiles(uris: List<Uri>, onNames: (List<String>) -> Unit = {}) {
        if (uris.isEmpty()) return
        scope.launch {
            reading = true
            val added = mutableListOf<String>()
            try {
                uris.forEachIndexed { i, uri ->
                    val name = withContext(Dispatchers.IO) { CompanyFiles.nameOf(app, uri) }
                    val text = CompanyFiles.textOf(app, uri, name)
                    val c = company
                    if (text == null || c == null) { problem = "$name has no words it can read. Try a PDF, Word, text or spreadsheet file."; return@forEachIndexed }
                    val said = clean(text, c.leavesOut())
                    edit { it.addDoc("d-${System.currentTimeMillis().toString(36)}-$i", name, "Added ${SimpleDateFormat("MMM d", Locale.US).format(Date())}", said) }
                    added += name
                }
            } finally { reading = false }
            if (added.isNotEmpty()) onNames(added)
        }
    }

    // MARK: Bots

    private val creating = mutableSetOf<String>()

    private fun <T> BotsResult<T>.orThrow(or: String): T = when (this) {
        is BotsResult.Ok -> value
        is BotsResult.Failed -> throw CompanyProblem(plainProblem(message, or))
    }

    /** Runs [work] past the screen that asked for it; throws [CompanyProblem] in plain words. */
    private suspend fun keepGoing(or: String, work: suspend () -> Unit) {
        val asked = currentCoroutineContext()[Job]
        // The failure is carried as a value: this scope must not end because one piece of work did.
        val failed: CompanyProblem? = scope.async {
            try { work(); null } catch (e: CancellationException) { throw e } catch (e: Exception) {
                val why = e as? CompanyProblem ?: CompanyProblem(or)
                // The screen that asked is gone, so the notice says it instead.
                if (asked?.isActive == false) problem = why.message
                why
            }
        }.await()
        if (failed != null) throw failed
    }

    /** Makes a team's bots, or finds the ones already made. [off] are the ones left out. */
    suspend fun makeTeam(bots: BotModeStore, team: CatalogTeam, off: Set<String> = emptySet()) = keepGoing("The bots could not be made. Try again.") {
        if (!creating.add(team.id)) throw CompanyProblem("Its bots are already being made.")
        try {
            // Asks the account, never only this screen: a list that has not loaded yet would make every bot twice.
            val here = (BotsApi.listAgents() as? BotsResult.Ok)?.value?.filter { it.isBot } ?: throw CompanyProblem("Your bots could not be listed, so none were made. Try again.")
            val helpers = team.bots.filter { it.first !in off }
            val roles = listOf(Triple("lead", team.lead, team.art)) + helpers.map { Triple(it.first, it.first, it.second) }
            for ((role, was, art) in roles) {
                val c = company ?: return@keepGoing
                val lead = role == "lead"
                val name = c.nameOf(if (lead) "bot:${team.lead}" else "bot:${team.id}/$role", was)
                val made = c.crew(team.id)[role]
                val own = here.firstOrNull { it.id == made } ?: here.firstOrNull { it.config.str("officeTeam") == team.id && it.config.str("officeRole") == role }
                val id = own?.id ?: BotsApi.createAgent(botBody(team, role, name, art, lead, c.rules(team), helpers.map { it.first })).orThrow("$name could not be made. Try again.")
                val seated = company?.capFor(id) != null
                edit { it.setCrew(team.id, role, id).linkBot(name, id) }
                // The seat's rule goes on as soon as its bot is real.
                if (!seated && company?.capFor(id) != null) syncCap(id, emptySet())
            }
        } finally {
            creating.remove(team.id)
            bots.refreshAgents()
        }
    }

    /** One bot of a team, made the way Create bot makes one (web live.tsx `makeBot`). */
    private fun botBody(team: CatalogTeam, role: String, name: String, art: String, lead: Boolean, rules: List<String>, helpers: List<String>): JsonObject {
        val job = if (lead) "Leads ${team.name}" else "$role in ${team.name}"
        val prompt = listOf(
            if (lead) "You are $name. You lead the ${team.name} team: ${helpers.joinToString(", ")}. You take a job, split it into parts, give each part to the right bot, check what comes back and send weak work back."
            else "You are $name, the $role on the ${team.name} team. You take work from the team's lead, do your part well and hand it back with proof.",
            "The team: ${team.line}. Its goal: ${team.goal}.",
            "You may do these without asking:\n${team.alone.joinToString("\n") { "- $it" }}",
            "ALWAYS ASK FIRST (never do these without the user's explicit yes):\n${team.asks.joinToString("\n") { "- $it" }}",
        ).joinToString("\n\n") + rulesText(rules)
        val slug = BotModeStore.slugify(name).take(64).ifEmpty { "my-bot" }
        // The model picked in chat ("provider/model"); without one the bot asks for a brain on its first turn.
        val picked = OfficeFeature.selectedModel().first?.takeIf { '/' in it && !it.startsWith("ondevice/") }
        val profile = buildJsonObject {
            put("displayName", name); put("tagline", job)
            put("welcomeMessage", "Hi, I’m $name. ${if (lead) "Give ${team.name} a job and I’ll get it done with the team." else "I work for ${team.name}."}")
            put("starterPrompts", JsonArray(if (lead) team.jobs.take(3).map { JsonPrimitive(it) } else emptyList()))
            put("accentColor", "#6B7280"); put("groupChatEnabled", true); put("botCategory", "custom")
        }
        val config = buildJsonObject {
            put("isBot", true); put("botProfile", profile); put("officeTeam", team.id); put("officeRole", role)
            avatarOf(art)?.let { put("avatar", it) }
        }
        return buildJsonObject {
            put("name", if (slug.length >= 3) slug else "$slug-bot"); put("description", "$job. ${team.line}."); put("type", "specialist")
            put("model", picked?.substringAfter('/').orEmpty()); put("provider", picked?.substringBefore('/').orEmpty())
            put("capabilities", JsonArray(emptyList())); put("tools", JsonArray(emptyList())); put("max_iterations", 10); put("temperature", 0.7)
            put("system_prompt", prompt); put("trust_tier", "standard"); put("enabled_modes", JsonArray(listOf(JsonPrimitive("chat"))))
            put("tags", JsonArray(listOf(JsonPrimitive("office"), JsonPrimitive(team.id))))
            put("is_bot", true); put("harness_config", buildJsonObject { put("mode", "cloud") }); put("bot_profile", profile); put("config", config)
        }
    }

    suspend fun renameBot(bots: BotModeStore, id: String, name: String) = keepGoing("The bot could not be renamed. Try again.") {
        val bot = bots.bot(id) ?: throw CompanyProblem("That bot is not here any more.")
        val profile = (bot.profile ?: EMPTY_OBJECT).with("displayName", name)
        BotsApi.updateAgent(id, buildJsonObject { put("bot_profile", profile); put("config", bot.config.with("botProfile", profile)) }).orThrow("The bot could not be renamed. Try again.")
        bots.refreshAgents()
    }

    /** Saves the team's rules and puts them into its bots' instructions. */
    fun setRules(bots: BotModeStore, team: String, rules: List<String>) {
        edit { it.setRules(team, rules) }
        val ids = company?.crew(team)?.values?.toList().orEmpty()
        if (ids.isEmpty()) return
        scope.launch {
            for (id in ids) {
                val bot = bots.bot(id) ?: continue
                val prompt = bot.systemPrompt.orEmpty().replaceFirst(RULES, "") + rulesText(rules)
                val r = BotsApi.updateAgent(id, buildJsonObject { put("system_prompt", prompt) })
                if (r is BotsResult.Failed) { problem = "The rule is saved, but ${bot.displayName} could not learn it. ${plainProblem(r.message)}"; break }
            }
            bots.refreshAgents()
        }
    }

    // MARK: Jobs

    private data class Card(val bot: String, val text: String, val id: String, val session: String?)
    private var starting = false
    /** The last job that did not start: trying the same one again uses the card already on the board. */
    private var tried: Card? = null

    /** Gives a bot a job. Returns once it has started; throws when it could not, so the typed text stays. */
    suspend fun giveJob(bots: BotModeStore, backend: ChatBackend, botId: String, text: String) = keepGoing("The job could not start. Try again.") {
        if (starting) throw CompanyProblem("Another job is still starting. Try again in a moment.")
        starting = true
        try {
            val bot = bots.bot(botId) ?: throw CompanyProblem("That bot is not here any more.")
            var card = tried?.takeIf { it.bot == botId && it.text == text }
            if (card == null) {
                val body = buildJsonObject { put("botId", botId); put("title", text.take(60)); put("objective", text); put("kind", "task"); put("createdBy", "user") }
                val t = BotsApi.call("POST", "threads", body, "add the job").orThrow("The job could not be added. Try again.").obj?.child("thread")
                card = Card(botId, text, t.str("id") ?: throw CompanyProblem("The job could not be added. Try again."), t.str("currentSessionId"))
            } else if (card.session == null) {
                val id = card.id
                card = card.copy(session = (BotsApi.listBotThreads(botId) as? BotsResult.Ok)?.value?.firstOrNull { it.id == id }?.currentSessionId)
            }
            tried = card
            bots.refreshThreads()
            start(bot, backend, card.session ?: throw CompanyProblem("The job was added but could not start. Open it to try again."), text)
            tried = null
        } finally { starting = false }
    }

    private fun failure(chat: ChatViewModel): String? =
        chat.transientError
            ?: chat.computeGate?.let { "No computer is ready to do the work. Open Computers, then try again." }
            ?: chat.messages.lastOrNull()?.takeIf { !it.isStreaming }?.error?.let { plainProblem(it.typed?.reason ?: it.message, "It could not finish.") }

    private suspend fun start(bot: BotRecord, backend: ChatBackend, session: String, text: String) {
        val chat = ChatViewModel(backend, app.contentResolver)
        chat.sessionContext = SessionContext(originSurface = "chat", sessionMode = "agent", agentId = bot.id, agentName = bot.displayName)
        var running = false
        try {
            chat.loadSession(session)
            var waited = 0
            while (chat.isLoadingHistory && waited < 15_000) { delay(100); waited += 100 }
            if (chat.isLoadingHistory || chat.transientError != null) throw CompanyProblem("The job is on the board, but its chat could not be opened. Try again.")
            chat.computeGate?.let { throw CompanyProblem(failure(chat).orEmpty()) }
            // An earlier try may have left its failed reply; only what comes after this send counts.
            val before = chat.messages.size
            val (model, effort) = OfficeFeature.selectedModel()
            chat.send(ChatSendRequest(text = text, runtimeModelId = model, effort = effort))
            // The reply can take minutes, so the job counts as started after a moment. A failure after that is still told.
            var busy = false
            waited = 0
            while (waited < 2_500) {
                delay(100); waited += 100
                if (chat.isStreaming || chat.isCreatingSession) busy = true
                if (chat.messages.size > before || chat.transientError != null || chat.computeGate != null) failure(chat)?.let { throw CompanyProblem(it) }
                if (busy && !chat.isStreaming && !chat.isCreatingSession) break
            }
            running = true
        } finally { if (!running) chat.dispose() }
        scope.launch {
            try {
                var still = 0
                // Two quiet seconds in a row: the turn is over, not only between two steps.
                while (still < 2) { delay(1_000); if (chat.isStreaming || chat.isCreatingSession) still = 0 else still++ }
                failure(chat)?.let { problem = "${bot.displayName} could not finish “$text”. $it" }
            } finally { chat.dispose() }
        }
    }

    // MARK: Set up

    /** Creates or updates the company from Set up's draft, then each part, reporting each as it is really ready. Only a press in the app calls it. */
    fun create(bots: BotModeStore) {
        val c = company ?: return
        val list = catalog ?: return
        if (making != null) return
        val d = CompanyDraft(c.section("setup"), list)
        val name = d.name.ifEmpty { c.str("name").orEmpty() }.ifEmpty { "Your company" }
        val teams = d.teamsOn
        val rule = d.decide
        // Bots in a seat with no rule of its own start with the one from Set up.
        val ruled = if (rule == null) emptyList() else c.seats().filter { it.holder?.isBot == true && it.rule.isEmpty() }
        edit { now ->
            val next = now.makeCompany(name, d.business.name, teams.map { it.id }, d.types, d.links)
            if (rule == null) next else ruled.fold(next) { all, seat -> all.changeSeat(seat.id) { it.with("yes", rule) } }
        }
        // Without edits the computer may only become stricter: one answer for all bots never loosens a rule it holds.
        ruled.forEach { syncCap(it.holder?.botId, emptySet()) }
        // The types are in the record now, so they are ready. The rest is checked or made.
        making = d.choices.filter { it.on }.map { MakePart(MakeKind.Type, it.id, it.type.name, MakeState.Ready) } +
            d.files.map { MakePart(MakeKind.File, it.name, it.name, MakeState.Waiting) } +
            teams.map { MakePart(MakeKind.Team, it.id, c.nameOf("team:${it.id}", it.name), MakeState.Waiting) }
        work(bots)
    }

    /** Makes only what is missing: one part, or all that failed. */
    fun retryMaking(bots: BotModeStore, id: String? = null) {
        making = making?.again(id) ?: return
        work(bots)
    }

    /** One part after another, until none waits. A part tried again joins the end of the same line. */
    private fun work(bots: BotModeStore) {
        if (working) return
        working = true
        scope.launch {
            try {
                while (true) {
                    val part = making?.firstOrNull { it.state == MakeState.Waiting } ?: break
                    mark(part.id, MakeState.Making)
                    mark(part.id, try { makePart(bots, part); MakeState.Ready } catch (e: CompanyProblem) { MakeState.Failed(e.message.orEmpty()) })
                }
            } finally { working = false }
        }
    }

    private fun mark(id: String, state: MakeState) { making = making?.map { if (it.id == id) it.copy(state = state) else it } }

    private suspend fun makePart(bots: BotModeStore, part: MakePart) {
        val c = company ?: return
        val d = CompanyDraft(c.section("setup"), catalog ?: return)
        when (part.kind) {
            MakeKind.Type -> Unit
            MakeKind.File -> {
                // The words of a file are kept when it is added. One it could not read never got there.
                val file = d.files.firstOrNull { it.name == part.key } ?: return
                if (!file.app && c.docs().none { it.name == file.from }) throw CompanyProblem("The file could not be read. Add it again.")
            }
            MakeKind.Team -> {
                val team = catalog?.team(part.key) ?: return
                makeTeam(bots, team, d.off.filter { it.startsWith("${team.id}/") }.map { it.substringAfter('/') }.toSet())
            }
        }
    }

    fun doneMaking() { if (making?.busy() != true) making = null }
    /** The finished company's last screen goes when another page is opened. */
    fun leaveFinished() { if (making?.allReady() == true) making = null }

    companion object {
        const val PERSONAL = "personal"
        private const val SAVE_WAIT = 8_000L
        private val RULES = Regex("\\n\\nTEAM RULES:\\n(?:- .*(?:\\n|\\z))*")
        private fun rulesText(rules: List<String>) = if (rules.isEmpty()) "" else "\n\nTEAM RULES:\n${rules.joinToString("\n") { "- ${it.replace(Regex("\\s+"), " ")}" }}\n"

        private val stores = mutableMapOf<String, CompanyStore>()

        /** Main thread. The same store for as long as the app runs and the account stays. */
        fun of(context: Context, user: String, org: String?, you: String): CompanyStore {
            val o = org ?: PERSONAL
            return stores.getOrPut("$user:$o") { CompanyStore(context.applicationContext, user, o, you) }
        }

        /**
         * Before the account goes away: saves the signed-in company's last changes, also ones left from an earlier launch.
         * False when a copy on this phone still has changes the account does not.
         */
        suspend fun saveBeforeLeaving(context: Context): Boolean {
            val app = context.applicationContext
            withContext(Dispatchers.Main) {
                val account = (AllternitAuth.state.value as? AuthState.SignedIn)?.account ?: return@withContext
                val org = account.organizationId ?: PERSONAL
                val store = stores["${account.userId}:$org"]
                    ?: if (withContext(Dispatchers.IO) { CompanyDevice.read(app, account.userId, org) }?.dirty == true) of(app, account.userId, account.organizationId, account.displayName) else null
                // A network that never answers must not hold the person here.
                if (store != null) withTimeoutOrNull(SAVE_WAIT) { store.flush() }
                stores.values.toList().forEach { it.settle() }
            }
            return withContext(Dispatchers.IO) { !CompanyDevice.hasUnsaved(app) }
        }

        /** Sign-out: the last changes are saved, then the copies on this phone go and nothing still running can write one again. */
        suspend fun signOut(context: Context) {
            runCatching { saveBeforeLeaving(context) }
            withContext(Dispatchers.Main) {
                // The 3D office holds a copy too.
                OfficeTower.forget()
                val all = stores.values.toList()
                stores.clear()
                all.forEach { it.close() }
                all.forEach { it.settle() }
            }
            withContext(Dispatchers.IO) { runCatching { CompanyDevice.clear(context) } }
        }
    }
}

/** A catalog picture ("pack/sprite") as the avatar Create bot saves for it. */
internal fun avatarOf(art: String?): JsonObject? {
    val (pack, sprite) = art?.substringBefore('#')?.split('/')?.takeIf { it.size == 2 } ?: return null
    return buildJsonObject {
        put("type", "mascot"); put("mascotTemplate", "pet")
        put("colors", buildJsonObject { put("primary", "#6B7280"); put("secondary", "#ffffff"); put("glow", "#6B7280") })
        put("pet", buildJsonObject { put("spriteUrl", "/avatar-packs/$pack/$sprite-sheet.webp"); put("frameWidth", 192); put("frameHeight", 208); put("columns", 8); put("rows", 9) })
    }
}
