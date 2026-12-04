package com.allternit.feature.shell

import android.provider.Settings
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.annotation.DrawableRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import com.allternit.core.design.R as DesignR

/*
 * Mode hub spec: the Android port of the frozen contract
 *   handoffs/composer-cleanup-2026-11-21/CONTRACT.md  (source: allternit-ai feat/mode-hub, src/shell/mode-hub/contract.ts).
 * iOS ports the same file as ModeHubSpec.swift. Changes after the freeze need a main-session OK.
 *
 * A0 inventory (Android, base PR #2793)
 *
 *  Contract section -> existing Android screen it opens ("none" = hidden on Android, no new screen)
 *
 *  | Mode  | Section id     | Opens on Android                                                          |
 *  |-------|----------------|---------------------------------------------------------------------------|
 *  | Home  | recents        | ShellPage.AllChats (All chats)                                            |
 *  | Home  | projects       | rail "projects" (ProjectsListScreen)                                      |
 *  | Home  | artifacts      | rail "artifacts-library" (ArtifactsLibraryScreen)                         |
 *  | Home  | automation     | rail "automation-tasks" (AutomationRoot)                                  |
 *  | Home  | meetings       | rail "meetings" (MeetingsScreen); drawer has it with no flag              |
 *  | Home  | customize      | rail "customize" (CustomizeRoot)                                          |
 *  | Home  | freeweights    | rail "models" (ModelsRoot, Catalog = Freeweights browse)                  |
 *  | Bots  | main-bot       | rail "bots" with BotsLaunch(openMain = true)                              |
 *  | Bots  | bots           | rail "bots" (BotsModeRoot launchpad)                                      |
 *  | Bots  | groups         | rail "bots" with BotsLaunch(route = BotRoute.Groups)                      |
 *  | Bots  | office         | rail "bots" with BotsLaunch(route = BotRoute.Office)                      |
 *  | Bots  | bot-projects   | rail "bots" (launchpad lists bot projects; BotRoute.Project needs a row)  |
 *  | Code  | sessions       | ShellPage.AllChats filtered to Code (the rail list)                       |
 *  | Code  | code-projects  | rail "projects"                                                           |
 *  | Code  | code-artifacts | rail "artifacts-library"                                                  |
 *  | Code  | code-automation| rail "code-automations" (AutomationRoot)                                  |
 *  | ACI   | computers      | rail "computers" (AciRoot, AciTab.Computers)                              |
 *  | ACI   | extensions     | rail "browser-extensions" (AciTab.Extensions)                             |
 *  | ACI   | teach          | rail "site-apis" (AciNav.openTeach)                                       |
 *
 *  No contract section is "none": every row has a screen, so none is hidden. Icon gaps (no Phosphor drawable in
 *  core/design yet): Shapes, Timer, Barbell, Robot. A1 draws the nearest existing glyph (see [HubSection.icon]);
 *  adding the four drawables is a design-asset task, not part of this lane.
 */

/** How a section opens. A2/A3 map these onto ShellPage / BotsLaunch in WorkspaceShell. */
internal sealed interface HubTarget {
    data object AllChats : HubTarget
    data class Rail(val id: String) : HubTarget
    /** Bots mode root with a launch hint. */
    data class Bots(val hint: BotsHint) : HubTarget
}

internal enum class BotsHint { Root, MainBot, Groups, Office }

/** One contract row (CONTRACT.md "Sections per mode"). [more] is the "More" row label. */
internal data class HubSection(
    val id: String,
    val label: String,
    val short: String,
    @DrawableRes val icon: Int,
    val target: HubTarget,
    val more: String,
)

internal object ModeHubSpec {
    /** MODE_BUTTONS order: Home, Bots, Code, ACI (ShellMode declaration order). */
    val modes: List<ShellMode> = ShellMode.entries

    private val clockBack = DesignR.drawable.ph_clock_counter_clockwise
    private val folder = DesignR.drawable.ph_folder
    private val artifactsIcon = DesignR.drawable.ph_file_text // Shapes: no drawable yet
    private val timer = DesignR.drawable.ph_clock // Timer: no drawable yet

    private val home = listOf(
        HubSection("recents", "Recents", "Recents", clockBack, HubTarget.AllChats, "All chats"),
        HubSection("projects", "Projects", "Projects", folder, HubTarget.Rail("projects"), "All projects"),
        HubSection("artifacts", "Artifacts", "Artifacts", artifactsIcon, HubTarget.Rail("artifacts-library"), "All artifacts"),
        HubSection("automation", "Automation Tasks", "Automations", timer, HubTarget.Rail("automation-tasks"), "All tasks"),
        HubSection("meetings", "Meetings", "Meetings", DesignR.drawable.ph_video_camera, HubTarget.Rail("meetings"), "Open Meetings"),
        HubSection("customize", "Customize", "Customize", DesignR.drawable.ph_sliders_horizontal, HubTarget.Rail("customize"), "Open Customize"),
        HubSection("freeweights", "Freeweights Studio", "Freeweights", DesignR.drawable.ph_cpu /* Barbell: none */, HubTarget.Rail("models"), "Open Freeweights"),
    )
    private val bots = listOf(
        HubSection("main-bot", "Main bot", "Main bot", DesignR.drawable.ph_star, HubTarget.Bots(BotsHint.MainBot), "Open main bot"),
        HubSection("bots", "Bots", "Bots", DesignR.drawable.ph_cpu /* Robot: none */, HubTarget.Bots(BotsHint.Root), "All bots"),
        HubSection("groups", "Group chats", "Groups", DesignR.drawable.ph_users_three, HubTarget.Bots(BotsHint.Groups), "All group chats"),
    )
    private val code = listOf(
        HubSection("sessions", "Sessions", "Sessions", DesignR.drawable.ph_terminal_window, HubTarget.AllChats, "All sessions"),
        HubSection("code-projects", "Projects", "Projects", folder, HubTarget.Rail("projects"), "All projects"),
        HubSection("code-artifacts", "Artifacts", "Artifacts", artifactsIcon, HubTarget.Rail("artifacts-library"), "All artifacts"),
        HubSection("code-automation", "Automation Tasks", "Automations", timer, HubTarget.Rail("code-automations"), "All tasks"),
    )
    private val aci = listOf(
        HubSection("computers", "Computers", "Computers", DesignR.drawable.ph_desktop, HubTarget.Rail("computers"), "All computers"),
        HubSection("extensions", "ACI Extensions", "Extensions", DesignR.drawable.ph_puzzle_piece, HubTarget.Rail("browser-extensions"), "All extensions"),
        HubSection("teach", "Teach", "Teach", DesignR.drawable.ph_record_fill, HubTarget.Rail("site-apis"), "Open Teach"),
    )

    /** The sections shown on Android for [mode]; a section with no native screen would be filtered here (none today). */
    fun sections(mode: ShellMode, projectsNewSeen: Boolean = true): List<HubSection> = when (mode) {
        ShellMode.Home -> home
        ShellMode.Bots -> bots
        ShellMode.Code -> code
        ShellMode.Aci -> aci
    }.map { s ->
        // G6: "New" badge on the Projects entry until Projects is opened once on this device.
        if (s.id == "projects" && !projectsNewSeen) s.copy(short = "Projects \u00b7 New") else s
    }

    /** Set by the Projects screen on first open (SharedPreferences `allternit_projects`); clears the "New" badge. */
    const val PROJECTS_NEW_BADGE_KEY = "projects.newBadge.seen"

    fun projectsNewSeen(context: android.content.Context): Boolean =
        context.getSharedPreferences("allternit_projects", android.content.Context.MODE_PRIVATE).getBoolean(PROJECTS_NEW_BADGE_KEY, false)

    /** New orb main item per mode (CONTRACT.md "New orb"). Same strings as [ShellMode.newLabel]. */
    fun newItem(mode: ShellMode): String = mode.newLabel

    /** Quick task shows in the New pill only when a session is open. */
    const val QUICK_TASK_LABEL = "Quick task"

    /** Incognito opens a private thread with the main bot (web INCOGNITO_LABEL); only in Chat and Bots, only with a main bot. */
    const val INCOGNITO_LABEL = "Incognito"
    fun showsIncognito(mode: ShellMode): Boolean = mode == ShellMode.Home || mode == ShellMode.Bots

    // Timings (CONTRACT.md "Timings and motion").
    const val HOLD_MILLIS = 450L
    /** Orb press swell. Liquid lens 2026-11-26 (Eoj OK): 0.94 -> 1.1; the orb now swells instead of shrinking. */
    const val PRESS_SCALE = 1.1f
    /** Liquid lens (Option B, 2026-11-26): slide starts the drag past this travel. */
    const val SLIDE_START_DP = 6f
    /** Rest orb 41dp (was 44); open pill 46dp tall = items 38dp + 4dp padding each side. Solid fill. */
    const val ORB_DP = 41
    const val PILL_DP = 46
    const val PILL_ITEM_DP = PILL_DP - 8
    const val LENS_PRESS_SCALE = 1.22f
    const val LENS_MAGNIFY_SCALE = 1.16f
    const val LENS_OVERSHOOT_DP = 8f
    const val LENS_STRETCH_VELOCITY = 2400f // dp per second per full stretch step
    const val LENS_STRETCH_MAX = 0.3f
    const val LENS_STRETCH_SQUASH = 0.5f
    /** Fold the pill this long after a pick so the snap and jelly are seen (0 in reduced motion). */
    const val PICK_SETTLE_MILLIS = 260L
    const val OPEN_ITEMS = 4 // Frozen contract: up to four rows, then More.
    const val ROW_HEIGHT_DP = 42
    const val CARD_WIDTH_DP = 128
    const val CARD_HEIGHT_DP = 66

    // Spring (stiffness, damping) -> Compose (stiffness / mass, ratio = damping / (2 sqrt(stiffness * mass))).
    const val ORB_STIFFNESS = 380f; const val ORB_DAMPING_RATIO = 0.77f
    const val LENS_STIFFNESS = 743f; const val LENS_DAMPING_RATIO = 0.68f
    // Lens springs (web 1400/70, 620/24, 430/13 mass 0.8, 700/32; Kotlin = k/m, d / 2 sqrt(k m)).
    const val FOLLOW_STIFFNESS = 1400f; const val FOLLOW_DAMPING_RATIO = 0.94f
    const val SWELL_STIFFNESS = 620f; const val SWELL_DAMPING_RATIO = 0.48f
    const val JELLY_STIFFNESS = 538f; const val JELLY_DAMPING_RATIO = 0.35f
    const val STRETCH_STIFFNESS = 700f; const val STRETCH_DAMPING_RATIO = 0.60f
    const val SHEET_STIFFNESS = 467f; const val SHEET_DAMPING_RATIO = 0.98f

    // Events (web names; Android hosts call these through the shell, not a broadcast).
    const val EVENT_OPEN_HUB = "allternit:open-mode-hub"
    const val EVENT_MODE_ARRIVE = "allternit:mode-arrive"
}

/** Hub haptics (CONTRACT.md "Haptics"). */
internal enum class HubHaptic {
    /** Hold completes, open an item, New pick. */
    Medium,
    /** Lens moves. */
    Selection,
    /** Orb tap, card pick. */
    Light;

    fun play(view: View) {
        view.performHapticFeedback(
            when (this) {
                Medium -> HapticFeedbackConstants.LONG_PRESS
                Selection -> HapticFeedbackConstants.CLOCK_TICK
                Light -> HapticFeedbackConstants.VIRTUAL_KEY
            },
        )
    }
}

/** System reduce motion (animator duration scale 0): no springs or slides, states change at once. */
@Composable
internal fun rememberHubReducedMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        runCatching {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        }.getOrDefault(false)
    }
}

// ---------------------------------------------------------------------------
// Shell IA 2026-12-04 (additive; ModeHubSpec keeps Bots until step A1).
// Mirrors CONTRACT.md "2026-12-04 Shell IA" and allternit-ai
// src/shell/mode-hub/contract.ts (#1644). Same ids, order and strings on every surface.
// Storage keys are the SharedPreferences key names.
// ---------------------------------------------------------------------------

internal object ShellIA {
    enum class ShellMode(val id: String, val label: String) {
        Home("home", "Home"),
        Code("code", "Code"),
        Aci("aci", "ACI"),
    }

    /** The 12 ACI views in the default order O5. */
    val aciViewIds: List<String> = listOf(
        "browser", "computers", "projects", "artifacts", "automation", "catalog",
        "files", "freeweights", "extensions", "teach", "meetings", "phones",
    )

    /** Android route / screen per ACI view (CONTRACT.md "View target table"). Files has no standalone route. */
    val aciViewTargets: Map<String, String> = mapOf(
        "browser" to "AciWebBrowser",
        "computers" to "AciComputers",
        "projects" to "ProjectsListScreen",
        "artifacts" to "artifacts-library",
        "automation" to "AutomationRoot",
        "catalog" to "customize",
        "files" to "AciFiles (inside the computers pane)",
        "freeweights" to "ModelsRoot",
        "extensions" to "AciExtensions",
        "teach" to "AciTeachScreen",
        "meetings" to "MeetingsScreens",
        "phones" to "PhonesSheet",
    )

    enum class AciLayout(val id: String) { List("list"), Grid("grid"), Deck("deck") }

    val aciDefaultBig: List<String> = listOf("browser", "computers")
    val aciDefaultHidden: List<String> = emptyList()
    val aciDefaultLayout: AciLayout = AciLayout.Grid
    val aciDefaultWidgets: List<String> = listOf("computers", "needs-you", "next-task")

    val recentsOptions: List<Int> = listOf(3, 5, 10)
    const val RECENTS_DEFAULT: Int = 10

    data class NewMenuItem(val id: String, val label: String)

    val newMenuItems: List<NewMenuItem> = listOf(
        NewMenuItem("new-chat", "New chat"),
        NewMenuItem("new-code-session", "New Code session"),
        NewMenuItem("new-automation-task", "New automation task"),
        NewMenuItem("new-project", "New project"),
        NewMenuItem("new-section", "New section"),
    )

    /** SharedPreferences keys (the same strings as web SHELL_KEYS). Existing keys stay unchanged. */
    object Keys {
        const val BOTS_OPEN = "allternit:rail:bots-open"
        const val SECTIONS = "allternit:rail:sections"
        const val RECENTS_COUNT = "allternit:rail:recents-count"
        const val ACI_VIEWS = "allternit:aci:views"
        const val ACI_LAYOUT = "allternit:aci:layout"
        const val ACI_WIDGETS = "allternit:aci:widgets"
        const val PINNED = "allternit:rail:pinned"
    }

    data class ParsedHost(val user: String, val host: String, val port: Int)

    /** user@host:port. Host may be a bracketed IPv6. Defaults: user root, port 22. */
    val hostParseRegex = Regex("""^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:\s]+)(?::(\d+))?$""")

    fun parseHost(input: String): ParsedHost? {
        val m = hostParseRegex.matchEntire(input.trim()) ?: return null
        val port = m.groups[3]?.value?.let { it.toIntOrNull() ?: return null } ?: 22
        if (port < 1 || port > 65535) return null
        return ParsedHost(m.groups[1]?.value ?: "root", m.groups[2]!!.value, port)
    }

    val hostParseVectors: List<Pair<String, ParsedHost?>> = listOf(
        "example.com" to ParsedHost("root", "example.com", 22),
        "eoj@10.0.0.5" to ParsedHost("eoj", "10.0.0.5", 22),
        "build.local:2222" to ParsedHost("root", "build.local", 2222),
        "deploy@box.example.com:2200" to ParsedHost("deploy", "box.example.com", 2200),
        "ops@[fe80::1]:2222" to ParsedHost("ops", "[fe80::1]", 2222),
        "not a host" to null,
    )
}
