package com.allternit.feature.shell

import android.content.Context
import android.content.pm.ApplicationInfo
import com.allternit.core.api.ApiClients
import com.allternit.core.auth.Account
import java.time.Instant
import org.json.JSONArray
import org.json.JSONObject

/**
 * Debug-only sample workspace (Android twin of iOS `Core/Sample/SampleWorkspace.swift`): the app runs signed in on the
 * same Harbor Bakery spring-launch story as the web's public preview and iOS `-sample-workspace`, for side-by-side
 * checks and screenshots. Bots, Projects, Artifacts and Automation Tasks all tell the one story.
 *
 * How to turn it on (debug builds only; a release build can never enable it):
 * ```
 * adb shell am start -n com.allternit.app.ondevice/com.allternit.feature.shell.MainActivity --ez sample-workspace true
 * ```
 * `MainActivity.readDebugLaunch` reads the `sample-workspace` intent extra (like every other debug launch extra), calls
 * [activate] and skips sign-in; the shell then gets [account]. [activate] installs [SampleWorkspaceApi] as
 * `ApiClients.debugInterceptor`, so every OkHttp client built by `ApiClients.okHttp` answers the app's own API hosts
 * from this data and never touches the network. Writes are accepted and forgotten.
 *
 * Gate: [isDebuggable] reads the `FLAG_DEBUGGABLE` of the installed app, so the release build ignores the extra.
 */
internal object SampleWorkspace {
    @Volatile var enabled: Boolean = false
        private set

    /** The signed-in account the shell shows while the sample is on (null otherwise). */
    val account: Account? get() = if (enabled) Account(USER_ID, "Harbor", "Harbor Bakery", EMAIL, null) else null

    fun isDebuggable(context: Context): Boolean =
        (context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0

    /** Turns the sample on for this process. Does nothing in a release build. */
    fun activate(context: Context) {
        if (!isDebuggable(context)) return
        enabled = true
        ApiClients.debugInterceptor = SampleWorkspaceApi
    }

    const val USER_ID = "preview"
    const val EMAIL = "you@harborbakery.example"
    const val WORKSPACE_ID = "preview-workspace"
    const val PROJECT_ID = "preview-project-spring-launch"
    const val CATERING_ID = "preview-project-catering"
    const val RUNTIME_ID = "preview-computer"
    const val LAUNCH_PAGE_SESSION = "preview-session-launch-page"
    const val RIMRAF_SESSION = "preview-session-rimraf-main"
    private const val PROJECT_BRIEF = "Launch the spring menu: a price check, a launch page, then the email and posts."

    // JSON helpers: every value in a sample row goes through here.
    fun o(vararg p: Pair<String, Any?>): JSONObject = JSONObject().also { j -> p.forEach { (k, v) -> j.put(k, v ?: JSONObject.NULL) } }
    fun a(items: Iterable<Any?>): JSONArray = JSONArray().also { j -> items.forEach { j.put(it ?: JSONObject.NULL) } }
    fun a(vararg items: Any?): JSONArray = a(items.asList())
    private fun ago(minutes: Double): String = Instant.now().minusSeconds((minutes * 60).toLong()).toString()
    private fun ago(minutes: Int): String = ago(minutes.toDouble())

    private class Bot(val id: String, val name: String, val title: String, val tagline: String, val look: String?, val primary: Boolean, val category: String)

    private val bots = listOf(
        Bot("preview-bot-a", "A://", "Main bot", "Your first stop. Splits work into threads and hands it to the team.", null, true, "ops"),
        Bot("preview-bot-researcher", "Goldie", "Researcher", "Finds sources, checks numbers and writes the short version.", "goldie", false, "research"),
        Bot("preview-bot-designer", "Rimraf", "Designer", "Pages, decks and launch graphics.", "rimraf", false, "design"),
        Bot("preview-bot-writer", "Yessir", "Writer", "Emails, posts and the copy on the site.", "yessir", false, "writing"),
    )

    /** `GET /api/v1/agents` rows (agent_routes.rs AgentRecord shape: snake_case columns, bot profile in `config`). */
    fun agents(): JSONArray = a(bots.mapIndexed { i, b ->
        val profile = o("displayName" to b.name, "title" to b.title, "tagline" to b.tagline, "botCategory" to b.category, "groupChatEnabled" to true)
            .also { if (b.primary) it.put("chiefOfStaff", true) }
        val config = o("isBot" to true, "botProfile" to profile).also {
            if (b.primary) it.put("templateId", "primary-a")
            b.look?.let { l ->
                it.put("avatar", o("type" to "mascot", "mascotTemplate" to "pet", "look" to l, "pet" to o("spriteUrl" to "/avatar-packs/gizzi-youtube/$l-sheet.webp")))
            }
        }
        o(
            "id" to b.id, "name" to b.name, "description" to b.tagline, "type" to "bot", "model" to "kimi-k3", "provider" to "allternit",
            "status" to "idle", "workspace_id" to WORKSPACE_ID, "trust_tier" to "standard", "enabled_modes" to a("chat", "cowork", "code", "browser"),
            "category" to b.category, "mode" to "primary", "is_primary" to b.primary, "created_at" to ago(60 * 24 * 9 - i),
            "updated_at" to ago(30 + i * 7), "config" to config, "bot_profile" to profile,
        )
    })

    private class Thread(
        val bot: String, val title: String, val status: String, val group: String, val line: String,
        val todo: List<Pair<String, String>>, val minutes: Double, val session: String? = null, val mainChat: Boolean = false,
    )

    private val threadSeeds = listOf(
        Thread("preview-bot-researcher", "Price check: spring menu vs. three nearby bakeries", "working", "working", "Comparing 14 items; two shops still to read",
            listOf("Collect menus" to "done", "Match items by size" to "active", "Write the summary table" to "pending"), 3.0),
        Thread("preview-bot-designer", "Launch page for the spring menu", "review", "waiting", "Draft ready. Two hero options for you to pick",
            listOf("Layout" to "done", "Photos and captions" to "done", "Pick a hero" to "active"), 18.0, LAUNCH_PAGE_SESSION),
        Thread("preview-bot-writer", "Announcement email and three posts", "queued", "queued", "Starts when the launch page is approved",
            listOf("Email" to "pending", "Posts" to "pending"), 25.0),
        Thread("preview-bot-a", "Spring launch plan", "working", "working", "Tracking 3 threads; next check-in at 4 pm",
            listOf("Split the work" to "done", "Research and page" to "active", "Email and posts" to "pending"), 1.0),
        Thread("preview-bot-designer", "Main chat", "working", "working", "Building the menu cards",
            listOf("Pick the hero photo" to "done", "Build the menu cards" to "active", "Export for print" to "pending"), 2.0, RIMRAF_SESSION, true),
    )

    /** `GET /api/v1/threads` rows (lib/bots/threads.ts Thread, camelCase). */
    fun threads(): List<JSONObject> = threadSeeds.mapIndexed { i, t ->
        val done = t.todo.count { it.second == "done" }
        o(
            "id" to "preview-thread-${i + 1}", "botId" to t.bot, "projectId" to if (t.mainChat) null else PROJECT_ID,
            "parentThreadId" to if (t.bot == "preview-bot-a" || t.mainChat) null else "preview-thread-4",
            "kind" to if (t.mainChat) "standing" else "task", "incognito" to false, "title" to t.title, "objective" to t.title,
            "successCriteria" to null, "status" to t.status, "group" to t.group, "statusLine" to t.line,
            "todo" to a(t.todo.map { o("text" to it.first, "state" to it.second) }), "progress" to a(done, t.todo.size),
            "summary" to null, "checkpoint" to null, "currentSessionId" to t.session, "generation" to 1,
            "contextUsed" to 0.2 + i * 0.1, "dependsOn" to if (t.status == "queued") a("preview-thread-2") else a(),
            "createdBy" to if (t.mainChat) "import" else USER_ID, "lastActivityAt" to ago(t.minutes), "resolvedAt" to null, "createdAt" to ago(60 * 5 + i),
        )
    }

    private class Project(val id: String, val title: String, val description: String, val botIds: List<String>, val counts: JSONObject, val minutes: Double, val favorite: Boolean)

    private val projectSeeds = listOf(
        Project(PROJECT_ID, "Harbor Bakery spring launch", "New spring menu: research, launch page, email and posts.", bots.map { it.id },
            o("waiting" to 1, "working" to 2, "queued" to 1, "idle" to 0, "resolved" to 3), 1.0, true),
        Project(CATERING_ID, "Catering price sheet", "One page of catering prices for offices.", listOf("preview-bot-researcher", "preview-bot-writer"),
            o("waiting" to 0, "working" to 0, "queued" to 0, "idle" to 1, "resolved" to 2), 60.0 * 26, false),
    )

    /** `GET /api/v1/bot-projects` rows (BotProjectSummary, with botIds). */
    fun botProjects(): JSONArray = a(projectSeeds.map {
        o("id" to it.id, "title" to it.title, "description" to it.description, "botIds" to a(it.botIds), "counts" to it.counts,
            "lastActivityAt" to ago(it.minutes), "archived" to false, "favorite" to it.favorite)
    })

    /** The same projects as `GET /api/v1/cowork/projects` rows (ProjectRow, snake_case). */
    fun coworkProjects(): List<JSONObject> = projectSeeds.map {
        o("id" to it.id, "user_id" to USER_ID, "title" to it.title, "description" to it.description, "instructions" to null,
            "git_remote" to null, "default_branch" to null, "created_at" to ago(it.minutes + 60 * 24 * 3), "updated_at" to ago(it.minutes))
    }

    private class Art(val title: String, val type: String, val summary: String, val tags: List<String>, val minutes: Double, val body: String)

    private val artSeeds = listOf(
        Art("Spring menu price check", "research", "14 items compared with three nearby bakeries.", listOf("research", "pricing"), 40.0,
            "Our croissant is 40 cents under the area average. Sourdough is level. Two seasonal tarts have no local match."),
        Art("Launch page draft", "design", "Spring menu page with two hero options.", listOf("site"), 18.0,
            "Hero A: the full spring table. Hero B: one tart, close up. Menu below, with prices and the pre-order link."),
        Art("Spring launch plan", "plan", "Who does what, and in which order.", listOf("plan"), 300.0,
            "1. Price check (Goldie). 2. Launch page (Rimraf). 3. Email and posts after the page is approved (Yessir)."),
        Art("Catering price sheet", "document", "Office catering prices, one page.", listOf("catering"), 60.0 * 26,
            "Breakfast box, lunch tray and pastry platter, each for 10, 20 and 40 people."),
    )

    private const val LAUNCH_HTML = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Spring at Harbor Bakery</title>" +
        "<style>body{margin:0;font:16px/1.5 Georgia,serif;color:#2b2420;background:#fbf7f1}header{padding:56px 24px;text-align:center;background:#f3e6d4}" +
        "h1{margin:0;font-size:40px}main{max-width:640px;margin:0 auto;padding:32px 24px}li{display:flex;justify-content:space-between;border-bottom:1px solid #e8dccb;padding:10px 0}a{color:#b5532f}</style></head>" +
        "<body><header><h1>Spring at Harbor Bakery</h1><p>New tarts and breads, from Friday.</p></header><main><ul style=\"list-style:none;padding:0\">" +
        "<li><span>Rhubarb custard tart</span><span>\$6.50</span></li><li><span>Lemon poppy loaf</span><span>\$9.00</span></li>" +
        "<li><span>Strawberry croissant</span><span>\$4.75</span></li><li><span>Spring onion focaccia</span><span>\$7.25</span></li></ul>" +
        "<p><a href=\"#\">Pre-order for Friday pickup</a></p></main></body></html>"

    /** `GET /api/v1/artifacts` rows (ArtifactDto). */
    fun artifacts(): JSONArray = a(artSeeds.mapIndexed { i, s ->
        val id = "preview-artifact-${i + 1}"
        val at = ago(s.minutes)
        o("id" to id, "workspaceId" to WORKSPACE_ID, "title" to s.title, "type" to s.type, "status" to if (i == 1) "draft" else "active",
            "summary" to s.summary, "tags" to a(s.tags), "createdAt" to at, "updatedAt" to at,
            "sections" to a(o("id" to "$id-s1", "artifactId" to id, "heading" to s.title, "kind" to "text", "body" to s.body, "position" to 0, "createdAt" to at, "updatedAt" to at)),
            "revisions" to a(), "visibility" to "private", "is_owner" to true, "can_edit" to false)
    })

    /** The same artifacts as the Artifacts library (v2) opens them (artifacts_v2.rs `artifact_json`); [withBody] false = list summary. */
    fun artifactsV2(withBody: Boolean): List<JSONObject> = artSeeds.mapIndexed { i, s ->
        val at = ago(s.minutes)
        val design = s.type == "design"
        o("id" to "preview-artifact-${i + 1}", "kind" to if (design) "design" else "doc", "title" to s.title, "owner" to o("id" to USER_ID, "name" to "You"),
            "updated_at" to at, "visibility" to "private", "my_access" to "view",
            "origin" to if (design) o("surface" to "bot", "session_id" to LAUNCH_PAGE_SESSION) else o("surface" to "bot"), "runtime_version" to 1)
            .also {
                if (withBody) {
                    it.put("created_at", at); it.put("current_version", 1); it.put("shared_version", JSONObject.NULL); it.put("capabilities", JSONObject())
                    it.put("version", o("version" to 1, "body" to if (design) LAUNCH_HTML else "# ${s.title}\n\n${s.summary}\n\n${s.body}\n",
                        "body_format" to if (design) "text/html" else "text/markdown", "meta" to JSONObject(), "author_id" to USER_ID, "created_at" to at))
                }
            }
    }

    fun goals(): JSONArray = a(o("id" to "preview-goal-1", "user_id" to USER_ID, "workspace_id" to WORKSPACE_ID, "agent_id" to "preview-bot-a",
        "title" to "Launch the spring menu by Friday", "description" to "Page live, email sent, three posts scheduled.", "status" to "active",
        "priority" to "high", "progress" to 45, "created_at" to ago(300), "updated_at" to ago(1)))

    private class Routine(val id: String, val bot: String, val name: String, val description: String, val cron: String, val created: Double, val updated: Double, val next: Double, val last: Double)

    private val routineSeeds = listOf(
        Routine("preview-routine-1", "preview-bot-researcher", "Morning sales summary", "Yesterday\u2019s sales by item, in one short message.", "0 7 * * *", 60.0 * 24 * 9, 60.0 * 24, 60.0 * 9, 60.0 * 15),
        Routine("preview-routine-2", "preview-bot-writer", "Weekly reviews digest", "New reviews from the week, with suggested replies.", "0 9 * * 1", 60.0 * 24 * 9, 60.0 * 24 * 3, 60.0 * 50, 60.0 * 24 * 6),
    )

    fun routines(): JSONArray = a(routineSeeds.map { r ->
        o("id" to r.id, "user_id" to USER_ID, "workspace_id" to WORKSPACE_ID, "agent_id" to r.bot, "name" to r.name, "description" to r.description,
            "status" to "active", "schedule_type" to "cron", "schedule_expression" to r.cron, "timezone" to "America/Chicago", "execution_domain" to "cloud",
            "config" to JSONObject(), "created_at" to ago(r.created), "updated_at" to ago(r.updated),
            "next_run_at" to Instant.now().plusSeconds((r.next * 60).toLong()).toString(), "last_run_at" to ago(r.last),
            "recentRuns" to a(o("id" to "${r.id}-run-1", "status" to "succeeded", "startedAt" to ago(r.last), "finishedAt" to ago(r.last - 1), "durationMs" to 48000)))
    })

    fun loops(): JSONArray = a(o("id" to "preview-loop-1", "user_id" to USER_ID, "workspace_id" to WORKSPACE_ID, "agent_id" to "preview-bot-a",
        "name" to "Watch the launch threads", "description" to "Checks the spring launch threads every hour and pings you when one needs you.",
        "status" to "active", "schedule_type" to "interval", "schedule_expression" to "1h", "execution_domain" to "cloud",
        "config" to JSONObject(), "created_at" to ago(300), "updated_at" to ago(1)))

    /** `GET /api/v1/projects/:id/messages`: the brief and the coordinator's fan-out (null = unknown project). */
    fun projectMessages(id: String): JSONArray? {
        if (id != PROJECT_ID) return if (id == CATERING_ID) a() else null
        val fan = threads().filter { it.getString("botId") != "preview-bot-a" && it.getString("kind") == "task" }
            .map { o("id" to it.get("id"), "title" to it.get("title"), "botId" to it.get("botId"), "status" to it.get("status")) }
        return a(
            o("id" to "preview-msg-1", "role" to "user", "text" to PROJECT_BRIEF, "payload" to null, "createdAt" to ago(60 * 5 + 2)),
            o("id" to "preview-msg-2", "role" to "coordinator",
                "text" to "Started three threads: Goldie checks prices, Rimraf builds the launch page, and Yessir writes the email and posts once the page is approved.",
                "payload" to o("kind" to "fanout", "threads" to a(fan)), "createdAt" to ago(60 * 5)),
        )
    }

    fun me(): JSONObject = o("id" to USER_ID, "clerk_id" to null, "email" to EMAIL, "name" to "You", "avatar_url" to null, "role" to "owner",
        "status" to "active", "created_at" to ago(60 * 24 * 9), "organization_id" to null, "organization_role" to null)

    fun workspaces(): JSONArray = a(o("id" to WORKSPACE_ID, "name" to "Harbor Bakery", "slug" to "harbor-bakery", "owner_id" to USER_ID,
        "description" to "A small studio running a bakery\u2019s spring launch.", "created_at" to ago(60 * 24 * 9), "updated_at" to ago(1)))

    /** `GET {cloud}/api/v1/runtime-devices`: one preview computer, online, so no "Connect a computer" state shows. */
    fun runtimeDevices(): JSONArray = a(o("id" to RUNTIME_ID, "name" to "Harbor Bakery Mac", "runtimeType" to "desktop", "hostname" to "harbor-bakery-mac",
        "platform" to "darwin", "status" to "online", "lastSeenAt" to ago(0), "preferred" to true,
        "relayConnections" to a(o("client" to "desktop", "capabilities" to a("http")))))

    fun connectors(): JSONArray = a(listOf(
        listOf("gmail", "Gmail", "communication", "Read, draft and send email."),
        listOf("google-calendar", "Google Calendar", "productivity", "See and schedule events."),
        listOf("google-drive", "Google Drive", "productivity", "Find and read files in Drive."),
        listOf("slack", "Slack", "communication", "Read channels and post messages."),
        listOf("notion", "Notion", "productivity", "Search and update pages."),
        listOf("stripe", "Stripe", "finance", "Look up payments, customers and invoices."),
    ).map { (id, name, cat, desc) ->
        o("id" to id, "name" to name, "category" to cat, "description" to desc, "connectable" to true, "executable" to true, "auth_type" to "oauth",
            "connection" to o("status" to "disconnected", "account" to null))
    })

    fun models(): JSONArray = a(o("id" to "allternit/kimi-k3", "name" to "Kimi K3", "provider" to "allternit", "tier" to "flagship", "supports_effort" to true))

    /** `GET /api/v1/bot-groups`: the launch room with three of the team and a short log (members and log ride as JSON strings). */
    fun launchRoom(): JSONObject {
        val members = a(bots.drop(1).map { o("botId" to it.id, "displayName" to it.name, "handle" to it.name.lowercase(), "source" to "allternit") })
        val log = a(
            o("id" to "preview-room-1", "from" to "user", "displayName" to "You", "text" to "Monday is the pricing page launch. Who has what?", "timestamp" to ago(42)),
            o("id" to "preview-room-2", "from" to "bot", "botId" to "preview-bot-researcher", "displayName" to "Goldie", "text" to "I have the competitor prices. Lambda is still 8% above us on H100s.", "timestamp" to ago(40)),
            o("id" to "preview-room-3", "from" to "bot", "botId" to "preview-bot-designer", "displayName" to "Rimraf", "text" to "Hero and the comparison table are drafted. Need the final numbers by Friday.", "timestamp" to ago(38)),
        )
        return o("id" to "preview-room-launch", "name" to "launch", "image" to null, "members_json" to members.toString(), "log_json" to log.toString(),
            "created_at" to ago(60 * 24), "updated_at" to ago(38))
    }
}
