package com.allternit.feature.office.company

import android.annotation.SuppressLint
import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Color
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.ViewGroup
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.allternit.feature.bots.GroupNotSaid
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * The 3D office (iOS OfficeTower): one page from 3dfacility.allternit.com, kept while the person goes back and forth between it
 * and the company's pages, and let go after five minutes out of sight (it holds a lot of memory).
 *
 * The 3D page only talks to a page around it, so a small host page (served as ai.allternit.com, an origin it accepts) frames it
 * and passes messages on. Both directions name the frame's own origin. Main thread only.
 */
internal object OfficeTower {
    private const val ORIGIN = "https://3dfacility.allternit.com"
    private const val HOST = "https://ai.allternit.com"
    /** How long it is kept out of sight. */
    private const val KEEP = 5 * 60_000L
    /** A cold 3D load on a slow phone can take a while (web: 25 s). */
    private const val PATIENCE = 25_000L

    /** [Updating]: the 3D page that is live can't show the company yet. */
    enum class State { Off, Loading, Ready, Updating, Failed }

    var state by mutableStateOf(State.Off); private set
    /** The page, while there is one. */
    var web by mutableStateOf<WebView?>(null); private set
    /** Opens the screen 3D asked for. */
    var open: (OfficeWord) -> Unit = {}
    /** Puts words in a room, as the room's own message box does. Null when they are in it. */
    var say: suspend (text: String, room: String) -> GroupNotSaid? = { _, _ -> GroupNotSaid(null, "") }

    /** Does what 3D asked for Set up: a choice, the Create question, or one part again. */
    var setUp: (OfficeWord) -> Unit = {}
    /** Set up is open in 3D: it was entered from that page, or something was chosen there. */
    var settingUp by mutableStateOf(false); private set
    /** This 3D page can show Set up. */
    val showsSetup: Boolean get() = state == State.Ready && "setup" in caps

    private val main = Handler(Looper.getMainLooper())
    private val scope = MainScope()
    private val leave = Runnable { drop() }
    private val giveUp = Runnable { if (state == State.Loading) { drop(); state = State.Failed } }

    private var shown = false
    private var account: String? = null
    private var leftAt: Long? = null
    private var feed: JsonObject? = null
    private var roster: JsonObject? = null
    private var setup: JsonObject? = null
    /** What this 3D page can show, from its ready message. */
    private var caps by mutableStateOf(emptySet<String>())
    /** The words this page asked to send. [talk] changes when it starts over, so a late answer never reaches the next one. */
    private var said = OfficeSayBook()
    private var talk = 0
    /** The bot whose screen it shows, and the looking. */
    private var watched: Pair<String, Job>? = null
    /** What this page was sent last. An id 3D sends back has to be in it. */
    private var sent: JsonObject? = null
    private var sentRoster: JsonObject? = null
    private var sentSetup: JsonObject? = null
    private var version = 0
    private var setups = 0
    private var place = OfficePlace.LOBBY
    private var goes = 0
    private var went = false

    // MARK: On and off the screen

    /** [account]: the person and the organization, so another one never sees this one's 3D. */
    fun show(context: Context, account: String, dark: Boolean) {
        main.removeCallbacks(leave)
        // The phone may have slept through the wait.
        val old = leftAt?.let { SystemClock.elapsedRealtime() - it > KEEP } == true
        if (this.account != null && this.account != account) forget() else if (old) drop()
        this.account = account
        leftAt = null
        shown = true
        val page = web ?: return load(context, dark)
        (page.context as? MutableContextWrapper)?.setBaseContext(context)
        page.onResume()
        post(buildJsonObject { put("type", "company-show"); put("shown", true) })
        flush()
    }

    fun hide() {
        if (!shown) return
        shown = false
        watch(null)
        val page = web ?: return
        // Still loading, or the wrong page: nothing worth keeping.
        if (state != State.Ready) return drop()
        post(buildJsonObject { put("type", "company-show"); put("shown", false) })
        page.onPause()
        // Kept without the screen it was on, which may close.
        (page.context as? MutableContextWrapper)?.let { it.setBaseContext(it.applicationContext) }
        leftAt = SystemClock.elapsedRealtime()
        main.postDelayed(leave, KEEP)
    }

    fun retry(context: Context, dark: Boolean) {
        drop()
        if (shown) load(context, dark)
    }

    /** Lets the page go, with everything it was told. */
    fun drop() {
        main.removeCallbacks(leave)
        main.removeCallbacks(giveUp)
        startOver()
        val page = web
        web = null
        sent = null; sentRoster = null; sentSetup = null; leftAt = null; went = false; caps = emptySet()
        state = State.Off
        if (page != null) {
            (page.parent as? ViewGroup)?.removeView(page)
            page.stopLoading()
            // Not from inside one of its own calls.
            main.post { page.destroy() }
        }
    }

    /** Sign-out or another person: nothing of this company stays, not even what was waiting to be sent. */
    fun forget() {
        drop()
        feed = null; roster = null; setup = null; settingUp = false; place = OfficePlace.LOBBY; account = null
    }

    /** No picture and no answer goes on to a page that is gone or starts again. */
    private fun startOver() {
        watch(null)
        talk += 1
        said = OfficeSayBook()
    }

    // MARK: To 3D

    /** Where to be in the 3D office. The newest one wins, also while it loads. */
    fun go(place: OfficePlace) {
        this.place = place
        settingUp = place.kind == "setup"
        went = false
        flush()
    }

    /** [setup]: Set up's draft, that none is open, or null while this person has none to show. */
    fun send(feed: JsonObject, roster: JsonObject, setup: JsonObject?) {
        this.feed = feed
        this.roster = roster
        this.setup = setup
        flush()
    }

    /** Sends what changed: the company, then its set up, then the place in it. */
    private fun flush() {
        if (!shown || state != State.Ready) return
        roster?.takeIf { it != sentRoster }?.let { sentRoster = it; post(it) }
        val feed = feed?.fitted(caps) ?: return
        if (feed != sent) {
            version += 1
            sent = feed
            post(buildJsonObject { put("type", "company"); put("version", version); feed.forEach { (k, v) -> put(k, v) } })
            watched?.let { (bot, _) -> if (feed.items("bots").none { (it as? JsonObject)?.get("id").textOrNull() == bot }) watch(null) }
        }
        setup?.takeIf { it != sentSetup && "setup" in caps }?.let { next ->
            setups += 1
            sentSetup = next
            post(buildJsonObject { put("type", "company-setup"); put("n", setups); next.forEach { (k, v) -> put(k, v) } })
        }
        // Whether 3D may hear of a thing is known only once the company is.
        if (!went && (place.kind != "thing" || feed["status"].textOrNull() != FeedStatus.Loading.id)) {
            went = true
            goes += 1
            post(buildJsonObject { put("type", "company-go"); put("n", goes); put("place", place.within(sent).json()) })
        }
    }

    private fun post(message: JsonObject) {
        if (state != State.Ready) return
        // Two characters JSON allows and older JavaScript does not.
        web?.evaluateJavascript("window.feed(${message.toString().replace("\u2028", "\\u2028").replace("\u2029", "\\u2029")})", null)
    }

    /** Sends pictures of one bot's screen, or stops. Each one is handed over and forgotten. */
    private fun watch(bot: String?) {
        if (bot == watched?.first) return
        watched?.second?.cancel()
        watched = bot?.let {
            it to scope.launch { watchBotScreen(it) { image -> post(buildJsonObject { put("type", "company-screen"); put("botId", it); put("image", image) }) } }
        }
    }

    /** Words for a room, always answered. Never sent twice, and one at a time. */
    private fun hear(word: OfficeWord.Say) {
        when (val turn = said.take(word.n)) {
            OfficeSayBook.Turn.Wait -> return
            is OfficeSayBook.Turn.Answer -> return post(turn.said.json())
            OfficeSayBook.Turn.Send -> Unit
        }
        val mine = talk
        fun end(answer: OfficeSaid) {
            if (talk != mine) return
            said.done(answer)
            post(answer.json())
        }
        if (word.wrong != null) return end(OfficeSaid(word.n, reason = word.wrong))
        scope.launch {
            val refused = say(word.text, word.room)
            end(OfficeSaid(word.n, ok = refused == null, reason = refused?.reason))
        }
    }

    // MARK: The page

    private fun prefs(page: WebView) = page.context.applicationContext.getSharedPreferences("allternit_office", Context.MODE_PRIVATE)
    /** The same key as the earlier 3D floor, so the person keeps their character. */
    private val visitorKey get() = "allternit.facility.visitor.${account?.substringBefore(':') ?: "local"}"

    @SuppressLint("SetJavaScriptEnabled")
    private fun load(context: Context, dark: Boolean) {
        drop()
        val page = WebView(MutableContextWrapper(context))
        page.settings.javaScriptEnabled = true
        page.settings.domStorageEnabled = true
        page.settings.allowFileAccess = false
        page.settings.allowContentAccess = false
        page.settings.mediaPlaybackRequiresUserGesture = false
        page.settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        page.setBackgroundColor(Color.TRANSPARENT)
        page.webViewClient = object : WebViewClient() {
            /** The host page never goes anywhere else, and its frame stays on our own 3D page. */
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
                request.isForMainFrame || !request.url.toString().startsWith("$ORIGIN/")

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (view === web) { drop(); if (shown) state = State.Failed }
                return true
            }
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(page, "office", setOf(HOST)) { view, msg: WebMessageCompat, _, isMainFrame, _ ->
                // Only the host page of the page we have now, which checked that the words came from our own 3D frame.
                if (!isMainFrame || view !== web) return@addWebMessageListener
                val body = parse(msg.data) ?: return@addWebMessageListener
                when (body["type"].textOrNull()) {
                    "ready" -> ready(view, body.items("caps").mapNotNull { it.textOrNull() })
                    "visitor" -> (body["visitor"] as? JsonObject)?.let { keepVisitor(view, it) }
                    "said" -> body["text"].textOrNull()?.let(::parse)?.let(::heard)
                }
            }
        }
        // This app opens chats itself, so the page leaves hire and share off.
        page.loadDataWithBaseURL("$HOST/office-host", hostPage("$ORIGIN/?embed=facility&look=next&actions=chat${if (dark) "&theme=dark" else ""}"), "text/html", "utf-8", null)
        web = page
        state = State.Loading
        main.postDelayed(giveUp, PATIENCE)
    }

    private fun parse(text: String?): JsonObject? = text?.let { runCatching { Json.parseToJsonElement(it) as? JsonObject }.getOrNull() }

    private fun ready(page: WebView, caps: List<String>) {
        main.removeCallbacks(giveUp)
        // Without these it could only show a sample company, so there is no page at all.
        if ("company" !in caps || "places" !in caps) { drop(); state = State.Updating; return }
        // A new ready message starts over: it was told nothing yet.
        startOver()
        sent = null; sentRoster = null; sentSetup = null; went = false; this.caps = caps.toSet()
        state = State.Ready
        // Who walks around is kept by the app, never by the frame's own storage.
        val visitor = parse(prefs(page).getString(visitorKey, null))
        post(buildJsonObject { put("type", "allternit:facility:init"); put("version", 1); put("visitor", visitor ?: JsonNull) })
        if (!shown) post(buildJsonObject { put("type", "company-show"); put("shown", false) })
        flush()
    }

    private fun heard(d: JsonObject) {
        if (state != State.Ready || !shown) return
        when (val word = OfficeWord.read(d, sent, caps, sentSetup)) {
            null -> Unit
            // A place that isn't there: a reload opens in the lobby, not on the same missing place again.
            is OfficeWord.Arrived -> if (word.n == goes && !word.ok) place = OfficePlace.LOBBY
            is OfficeWord.Watch -> watch(word.bot)
            is OfficeWord.Say -> hear(word)
            is OfficeWord.OpenBot, is OfficeWord.OpenRoom, is OfficeWord.OpenPage -> open(word)
            is OfficeWord.Choose, OfficeWord.AskToCreate, is OfficeWord.MakeAgain -> { settingUp = true; setUp(word) }
        }
    }

    private fun keepVisitor(page: WebView, visitor: JsonObject) {
        if (state != State.Ready || (visitor["config"] as? JsonObject)?.get("name") !is JsonPrimitive) return
        val text = visitor.toString()
        if (text.length < 3_200_000) prefs(page).edit().putString(visitorKey, text).apply()
    }

    private fun hostPage(src: String) = """
<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
<style>html,body{margin:0;height:100%;background:transparent}iframe{border:0;width:100%;height:100%;display:block}</style></head>
<body><iframe id="f" src="$src" allow="autoplay"></iframe><script>
const f = document.getElementById('f'), O = '$ORIGIN', app = (m) => office.postMessage(JSON.stringify(m));
window.feed = (m) => f.contentWindow && f.contentWindow.postMessage(m, O);
addEventListener('message', (e) => {
  if (e.origin !== O || e.source !== f.contentWindow || !e.data) return;
  const d = e.data;
  if ((d.type === 'allternit:facility:ready' && d.version === 1) || d.type === 'allternit:workspace:ready') app({ type: 'ready', caps: Array.isArray(d.caps) ? d.caps.filter((c) => typeof c === 'string').slice(0, 32) : [] });
  else if (d.type === 'allternit:facility:visitor' && d.version === 1) app({ type: 'visitor', visitor: d.visitor });
  else if (d.type === 'allternit:workspace:action' && typeof d.botId === 'string') app({ type: 'said', text: JSON.stringify({ type: 'company-action', action: 'open-bot', botId: d.botId }) });
  else if (d.type === 'say') app({ type: 'said', text: JSON.stringify({ type: 'say', n: d.n, roomId: typeof d.roomId === 'string' ? d.roomId.slice(0, 500) : null, text: typeof d.text !== 'string' ? '' : d.text.trim().length > ${OfficeWord.LONGEST} ? '-'.repeat(${OfficeWord.LONGEST + 1}) : d.text.trim() }) });
  else if (d.type === 'company-action' || d.type === 'company-at' || d.type === 'watch-screen' || d.type === 'setup-set' || d.type === 'setup-ask-create' || d.type === 'setup-retry') app({ type: 'said', text: JSON.stringify(d).slice(0, 20000) });
});
</script></body></html>
""".trimIndent()
}
