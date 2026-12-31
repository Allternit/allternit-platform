package com.allternit.feature.office.company

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.api.FeatureFlags
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.R as DesignR
import com.allternit.core.design.SlidingSegmented
import com.allternit.feature.artifacts.LibrarySpinner
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotDesktopStore
import com.allternit.feature.bots.BotGroupChat
import com.allternit.feature.bots.BotThread
import com.allternit.feature.bots.GroupNotSaid
import com.allternit.feature.bots.floorEntries
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.office.OfficeNeed
import java.io.ByteArrayOutputStream
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Base64
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** The 3D office in [CompanyStore.path], over the page it was opened from. */
internal const val TOWER_PAGE = "tower"

/** "Pages" or "3D", at the top right of every Office page and of the 3D office itself. */
@Composable
internal fun OfficeSwitch(in3D: Boolean, onChange: (in3D: Boolean) -> Unit) {
    SlidingSegmented(listOf("Pages", "3D"), if (in3D) 1 else 0, { onChange(it == 1) }, Modifier.width(128.dp), itemTag = { if (it == 1) "officeSwitch3D" else "officeSwitchPages" })
}

/** 3D goes on top of the page the person is on, so Pages and Back both return to that page. */
internal fun CompanyStore.showTower(at: OfficePlace) {
    if (at.kind != "setup") leaveFinished()
    OfficeTower.go(at)
    path = path.filter { it.page != TOWER_PAGE } + CompanyPlace(TOWER_PAGE)
}

/** To the page under it. Set up goes on where it was left in 3D, also when it was started from another page. */
internal fun CompanyStore.leaveTower() {
    val toSetup = OfficeTower.settingUp && (canSetUp || making != null)
    back()
    if (toSetup && path.lastOrNull()?.page != "setup") go("setup")
}

/** The switch for a room and a bot's computer, which Bots draws: opened from Office, they are places in 3D too. */
@Composable
internal fun OfficeSwitchRow(kind: String, id: String, toOffice: () -> Unit) {
    val context = LocalContext.current
    if (!FeatureFlags.isOn(context, FeatureFlags.OFFICE_FLOOR)) return
    val account = (AllternitAuth.state.value as? AuthState.SignedIn)?.account ?: return
    Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), contentAlignment = Alignment.CenterEnd) {
        OfficeSwitch(in3D = false) {
            CompanyStore.of(context, account.userId, account.organizationId, account.displayName).showTower(OfficePlace(kind, id))
            toOffice()
        }
    }
}

/** The 3D office with the company in it. What it opens goes on top, and Back returns to it. */
@Composable
internal fun TowerPage(ctx: CompanyContext) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val dark = c.bgPrimary.luminance() < 0.5f
    val now by rememberUpdatedState(ctx)
    // The words of waiting mail, so they can be taken out. Null until the inbox was read once.
    var mail by remember(ctx.store) { mutableStateOf<List<String>?>(null) }
    // The Create question, and the step of Set up whose sheet is over 3D.
    var asking by remember(ctx.store) { mutableStateOf(false) }
    var beside by remember(ctx.store) { mutableStateOf<Int?>(null) }

    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(ctx.store, lifecycle, dark) {
        val account = "${ctx.store.user}:${ctx.store.org}"
        OfficeTower.open = { word ->
            when (word) {
                is OfficeWord.OpenBot -> now.kit.openComputer(word.id)
                is OfficeWord.OpenRoom -> now.kit.openGroup(word.id)
                is OfficeWord.OpenPage -> {
                    // While Set up is open in 3D, what has to be typed comes up over it.
                    val step = if (OfficeTower.settingUp && now.store.canSetUp) stepBeside(word.page) else null
                    if (step != null) beside = step
                    else {
                        if (word.page.page != "setup") now.store.leaveFinished()
                        now.go(word.page.page, word.page.item)
                    }
                }
                // These never open anything.
                is OfficeWord.Arrived, is OfficeWord.Watch, is OfficeWord.Say, is OfficeWord.Choose, OfficeWord.AskToCreate, is OfficeWord.MakeAgain -> Unit
            }
        }
        OfficeTower.setUp = { word ->
            // Choices go into the draft and nowhere else. Only a press on Create here makes anything.
            val store = now.store
            if (word is OfficeWord.MakeAgain) { if (store.isMine) store.retryMaking(now.bots, word.id) }
            else if (store.canSetUp) {
                asking = word == OfficeWord.AskToCreate
                if (word is OfficeWord.Choose) store.change { it.apply(word.key, word.value) }
            }
        }
        OfficeTower.say = { text, room -> now.kit.say(text, room) }
        val seen = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_START) OfficeTower.show(context, account, dark) else if (event == Lifecycle.Event.ON_STOP) OfficeTower.hide()
        }
        // An observer added now is told ON_START at once when the app is in front.
        lifecycle.addObserver(seen)
        onDispose {
            lifecycle.removeObserver(seen)
            OfficeTower.open = {}
            OfficeTower.setUp = {}
            OfficeTower.say = { _, _ -> GroupNotSaid(null, "") }
            OfficeTower.hide()
        }
    }
    LaunchedEffect(ctx.store) {
        while (true) {
            now.bots.refreshGroups()
            mail = waitingMail(now) ?: mail.orEmpty()
            delay(15_000)
        }
    }
    val scrub by remember(ctx.store) { derivedStateOf { mail?.let { m -> CompanyScrubber(now.company, m) } } }
    LaunchedEffect(ctx.store) {
        snapshotFlow {
            val s = scrub
            if (s == null) Triple(companyFeed(FeedSource(FeedStatus.Loading, JsonObject(emptyMap()), now.catalog), CompanyScrubber(JsonObject(emptyMap()), emptyList())), towerRoster(now, null), null)
            else Triple(companyFeed(towerSource(now), s), towerRoster(now, s), towerSetup(now, s, asking))
        }.collect { (feed, roster, setup) -> OfficeTower.send(feed, roster, setup) }
    }
    // Made, or another person: there is nothing left to type.
    val canSetUp = ctx.store.canSetUp
    LaunchedEffect(canSetUp) { if (!canSetUp) { asking = false; beside = null } }
    if (asking && canSetUp) CreateCompany(ctx) { asking = false }
    beside?.let { step -> SetupSheet(ctx, step, { beside = it }) { beside = null } }

    Column(Modifier.fillMaxSize()) {
        if (OfficeTower.settingUp && OfficeTower.showsSetup && (canSetUp || ctx.store.making != null)) SetupBar(ctx) { beside = 0 }
        Box(Modifier.weight(1f).fillMaxWidth().background(c.bgPrimary).testTag("officeTower"), contentAlignment = Alignment.Center) {
            val web = OfficeTower.web
            if (web != null) androidx.compose.runtime.key(web) {
                // The page belongs to OfficeTower, so leaving this screen only takes it out of sight.
                AndroidView(
                    modifier = Modifier.fillMaxSize(),
                    factory = { FrameLayout(it).apply { (web.parent as? ViewGroup)?.removeView(web); addView(web, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)) } },
                    onRelease = { it.removeAllViews() },
                )
            }
            when (OfficeTower.state) {
                OfficeTower.State.Off, OfficeTower.State.Loading -> Box(Modifier.clip(RoundedCornerShape(12.dp)).background(c.bgSecondary).padding(16.dp)) { LibrarySpinner("Opening the 3D office") }
                OfficeTower.State.Updating -> FriendlyState(
                    title = "3D office is updating", message = "Your pages work as usual. Try 3D again in a few minutes.",
                    actionTitle = "Back to Pages", onAction = { ctx.store.back() }, gizzi = true,
                )
                OfficeTower.State.Failed -> FriendlyState(
                    FriendlyStyle.Offline, "The 3D office didn’t load", "Check your connection and try again.", actionTitle = "Try again", onAction = { OfficeTower.retry(context, dark) },
                ) { Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary) }
                OfficeTower.State.Ready -> Unit
            }
        }
    }
}

/** Set up's draft for 3D. Null for anyone but the person whose company this is. */
private fun towerSetup(ctx: CompanyContext, scrub: CompanyScrubber, asking: Boolean): JsonObject? {
    val store = ctx.store
    if (!store.isMine) return null
    return setupFor(ctx.draft, scrub, ctx.company.flag("made"), asking && store.canSetUp, store.making) { key, was -> ctx.company.nameOf(key, was) }
}

/** The words of every mail and draft in the inbox. Null when it could not be read. */
private suspend fun waitingMail(ctx: CompanyContext): List<String>? {
    val r = ctx.kit.backend.runtimeJson("GET", "/api/v1/inbox?scope=needs_you") as? RuntimeCall.Ok ?: return null
    return r.body.obj.list("needsYou").filter { i ->
        val from = i.child("provenance")
        i.str("kind") in setOf("email_draft", "held_send") || listOf(from.str("source"), from.str("sourceKind")).any { it?.contains("mail", ignoreCase = true) == true }
    }.mapNotNull { i -> i.str("text") }
}

/** The bots as the 3D page's own character list reads them: a name and a look, nothing about their work. Nobody before the first feed. */
private fun towerRoster(ctx: CompanyContext, scrub: CompanyScrubber?): JsonObject = buildJsonObject {
    put("type", "allternit:workspace")
    put("bots", JsonArray(if (scrub == null) emptyList() else ctx.bots.floorEntries().map { b ->
        buildJsonObject {
            put("id", b.id); put("name", scrub(b.name, 40, "Bot")); put("color", b.colorHex); put("status", "idle"); put("task", ""); put("chief", b.chief)
            b.avatarSheet?.let { sheet -> put("avatar", buildJsonObject { put("sheet", sheet); if (b.avatarStill) put("layout", "still") }) }
        }
    }))
}

private fun lineOf(t: BotThread) = t.statusLine?.takeIf { it.isNotBlank() } ?: t.displayTitle
private fun labelOf(t: BotThread) = when { t.waitingOnYou -> "Waiting for you"; t.group == "working" -> "Working on it"; t.group == "resolved" -> "Finished"; else -> "Not started" }
private fun timeOf(text: String): Instant? = runCatching { Instant.parse(text) }.getOrNull() ?: runCatching { OffsetDateTime.parse(text).toInstant() }.getOrNull()

/** The company as Office's pages show it now, before anything private is taken out. */
private fun towerSource(ctx: CompanyContext): FeedSource {
    val threads = ctx.bots.threads
    val quiet = threads.filter { it.incognito }
    // What Today lists: the bots' questions, then finished work that waits for a yes. Each with the thread it is about.
    val asked = ctx.needs.items.map { need ->
        val name = ctx.bots.bot(need.botId)?.displayName ?: "A bot"
        val session = need.session
        val title = when (need) {
            is OfficeNeed.Approval -> "$name wants to ${need.ask.permission}"
            is OfficeNeed.Question -> need.ask.questions.firstOrNull()?.question.orEmpty()
            is OfficeNeed.Suggestion -> "$name suggests: ${need.thread.displayTitle}"
        }
        val thread = (need as? OfficeNeed.Suggestion)?.thread ?: threads.firstOrNull { session != null && it.currentSessionId == session }
        FeedNeed(need.id, need.botId, title, quiet = thread?.incognito == true || quiet.any { session != null && it.currentSessionId == session }) to thread?.id
    }
    val askers = asked.map { it.first.bot }.toSet()
    val review = threads.filter { !it.incognito && it.waitingOnYou && it.botId !in askers && ctx.bots.bot(it.botId) != null }.map { FeedNeed("w:${it.id}", it.botId, lineOf(it)) to it.id }
    val needs = asked + review

    val today = LocalDate.now()
    val zone = ZoneId.systemDefault()
    val looks = ctx.bots.floorEntries().associateBy { it.id }
    val bots = ctx.bots.bots.map { b ->
        // The words of an incognito thread stay in the app, so its bot is only "Working".
        val own = threads.filter { it.botId == b.id }
        val state = when { own.any { it.waitingOnYou } -> "waiting"; own.any { it.group == "working" } -> "working"; else -> "idle" }
        val task = own.firstOrNull { it.group == "working" && !it.incognito }?.let(::lineOf) ?: if (state == "idle") "Nothing right now" else "Working"
        val steps = own.filter { !it.incognito }.mapNotNull { t -> timeOf(t.lastActivityAt)?.takeIf { it.atZone(zone).toLocalDate() == today }?.let { it to labelOf(t) } }.sortedBy { it.first }.takeLast(8)
        val look = looks[b.id]
        FeedBot(b.id, b.displayName, if (look?.chief == true) "brand/orb" else artOf(look?.avatarSheet), state, task, steps.map { (at, label) -> Duration.between(steps.first().first, at).toMinutes().toInt() to label })
    }
    val cards = threads.filter { !it.incognito && it.kind == "task" }.sortedByDescending { it.lastActivityAt }.take(200).map { t ->
        val col = when { t.waitingOnYou -> 2; t.group == "working" -> 1; t.group == "resolved" -> 3; else -> 0 }
        val percent = if (t.progress.size > 1 && t.progress[1] > 0) t.progress[0] * 100 / t.progress[1] else 0
        FeedCard(t.id, t.botId, col, t.displayTitle, t.statusLine?.takeIf { it.isNotBlank() } ?: labelOf(t), percent, needs.firstOrNull { it.second == t.id }?.first?.id)
    }
    // A team of your own that is only written down makes no company yet.
    val status = if (ctx.company.flag("made") || ctx.company.joined().isNotEmpty() || ctx.company.section("crew").isNotEmpty()) FeedStatus.Ready else FeedStatus.None
    return FeedSource(status, ctx.company, ctx.catalog, bots, cards, needs.map { it.first }, ctx.bots.groups.map { roomOf(it, zone, today, ctx.kit.inSession(it.id)) })
}

private fun roomOf(g: BotGroupChat, zone: ZoneId, today: LocalDate, inSession: Boolean): FeedRoom = FeedRoom(
    g.id, g.name, g.memberIds,
    g.room?.log.orEmpty().takeLast(12).map { m ->
        val at = timeOf(m.timestamp)?.atZone(zone)
        val day = at?.toLocalDate()
        val time = when { at == null -> ""; day == today -> at.format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)); else -> at.format(DateTimeFormatter.ofPattern("MMM d", Locale.US)) }
        Triple(if (m.from == "user") "you" else m.botId ?: "bot", m.text, time)
    },
    inSession,
)

// MARK: A bot's screen

/** The account's computers answer 30 requests a minute together. */
private const val LOOK_EVERY = 3_000L
private const val LOOK_SLOWEST = 60_000L
/** 3D reads no picture bigger than this. */
private const val BIGGEST_PICTURE = 2_000_000
private const val PICTURE_SIDE = 1920

/**
 * One bot's own computer screen, again and again, while the person looks at it in 3D, until the caller is cancelled
 * (web bot-screen.ts). [show] gets null when there is no live picture. A picture is handed over and forgotten: it is never
 * written down, logged or kept. The server says whether this person may see it.
 */
internal suspend fun watchBotScreen(bot: String, show: (String?) -> Unit) {
    var computer: String? = null
    var misses = 0
    var dark = false
    while (true) {
        val at = computer ?: BotDesktopStore.running(bot)
        val image = at?.let { BotDesktopStore.picture(bot, it) }?.let { smallJpeg(it) }
        if (image != null) {
            computer = at; misses = 0; dark = false
            show(image)
            delay(LOOK_EVERY)
        } else {
            misses += 1
            // One lost picture keeps the last one up; two in a row, or no computer, is not live any more.
            if ((at == null || misses > 1) && !dark) { dark = true; show(null) }
            computer = null
            delay(minOf(LOOK_EVERY shl minOf(misses, 5), LOOK_SLOWEST))
        }
    }
}

/** At most [PICTURE_SIDE] on its long side, as a small JPEG. */
private suspend fun smallJpeg(png: ByteArray): String? = withContext(Dispatchers.Default) {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(png, 0, png.size, size)
    val side = maxOf(size.outWidth, size.outHeight)
    var step = 1
    while (side / (step * 2) >= PICTURE_SIDE) step *= 2
    val full = BitmapFactory.decodeByteArray(png, 0, png.size, BitmapFactory.Options().apply { inSampleSize = step }) ?: return@withContext null
    val scale = PICTURE_SIDE.toFloat() / maxOf(full.width, full.height)
    val small = if (scale >= 1f) full else Bitmap.createScaledBitmap(full, (full.width * scale).toInt().coerceAtLeast(1), (full.height * scale).toInt().coerceAtLeast(1), true)
    val out = ByteArrayOutputStream()
    small.compress(Bitmap.CompressFormat.JPEG, 80, out)
    if (small !== full) small.recycle()
    full.recycle()
    "data:image/jpeg;base64,${Base64.getEncoder().encodeToString(out.toByteArray())}".takeIf { it.length < BIGGEST_PICTURE }
}
