package com.allternit.feature.shell

import com.allternit.feature.shell.interpret.setup.GuestInvite
import com.allternit.feature.shell.interpret.setup.GuestJoin
import com.allternit.feature.shell.interpret.setup.parseGuestInvite
import android.content.Intent
import android.provider.Settings
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import android.view.WindowManager
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AppLock
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.ThemeMode
import com.allternit.feature.onboarding.SignInScreen
import androidx.compose.runtime.CompositionLocalProvider
import com.allternit.feature.shell.firstrun.FirstRunGate
import com.allternit.feature.shell.firstrun.FirstRunStore
import com.allternit.feature.shell.firstrun.LocalSetupHandoff
import com.allternit.feature.shell.firstrun.SetupHandoffHost
import com.allternit.feature.shell.firstrun.SetupHandoffOverlay
import com.allternit.feature.shell.firstrun.SetupHandoffSpec
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * The native app's only activity (PLAN.md section 2: single MainActivity). Launcher of the
 * `nativeapp` flavor; the play and phonelink builds keep the TWA launcher.
 *
 * Signed out → [SignInScreen]. Signed in → the first-run setup ([FirstRunGate], iOS OnboardingView)
 * until it is done on this phone, then [WorkspaceShell]: home, drawer and mode fan. Like iOS, the
 * setup is a root swap after sign-in and never covers the sign-in screen; the debug "Continue
 * without signing in" path skips it.
 *
 * Debug builds only: `adb shell am start -n com.allternit.app.ondevice/com.allternit.feature.shell.MainActivity
 * --es ticket <sign_in_token>` signs in with a Clerk sign-in token (Maestro, emulator checks).
 * The iOS launch arguments work as extras too ([readDebugLaunch]): `skip-auth`, `open-tab <id>`,
 * `sidebar`, `shell-mode <home|bots|code|aci>`, `open-inbox`, `open-quick-task`,
 * `open-continue-cli`. Release builds compile the checks out (BuildConfig.DEBUG is a constant).
 */
class MainActivity : ComponentActivity() {
    private var guestInvite by mutableStateOf<GuestInvite?>(null)

    private fun consumeGuest(intent: Intent): Boolean {
        val uri = intent.data ?: return false
        if (intent.action != Intent.ACTION_VIEW || uri.scheme != "https" ||
            uri.host !in setOf("ai.allternit.com", "m.allternit.com") || uri.path != "/interpret/guest") return false
        intent.data = null
        guestInvite = parseGuestInvite(uri)
        if (guestInvite == null) android.widget.Toast.makeText(this, "Invalid guest link. Ask for a new one.", android.widget.Toast.LENGTH_LONG).show()
        return true
    }

    /** Debug "Continue without signing in" (iOS skipAuth): the home without a session. */
    private var deliveryLink by mutableStateOf<com.allternit.feature.delivery.DeliveryOpenTarget?>(null)
    private var skippedAuth by mutableStateOf(false)
    /** A document opened with Allternit from another app (iOS onOpenURL, LocalDocumentView). */
    private var openedDocument by mutableStateOf<android.net.Uri?>(null)

    /** Debug launch extras for the workspace (iOS `-open-tab`, `-sidebar`, …); default in release. */
    private var shellLaunch by mutableStateOf(ShellLaunch())

    /** A gift-email link read before sign-in finished: (`template` or `connect`, ids). Sent as deeplink.opened once signed in. */
    private var pendingDeeplink by mutableStateOf<Pair<String, String>?>(null)

    /** A Settings section a setup checklist fix asked for, opened once the workspace is up. */
    private var openSettingsOnStart by mutableStateOf(false)

    /** The branded setup hand-off, drawn above everything so it outlives the swap to the workspace. */
    private var handoff by mutableStateOf<SetupHandoffSpec?>(null)
    private val handoffHost = SetupHandoffHost { sources, name, finish ->
        if (handoff != null) false else { handoff = SetupHandoffSpec(sources, name, finish); true }
    }

    private fun applySystemBars(darkContent: Boolean) {
        val style = if (darkContent) {
            SystemBarStyle.dark(Color.TRANSPARENT)
        } else {
            SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
        }
        enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) window.isNavigationBarContrastEnforced = false
    }

    @OptIn(ExperimentalComposeUiApi::class)
    override fun onCreate(savedInstanceState: Bundle?) {
        AllternitAuth.start(applicationContext)
        // Gap run GS-B: the Files drive (DocumentsProvider, Share > Save to computer, Files key) signs in with this
        // session instead of its own Custom Tab hand-off. Every Files route accepts the Clerk session.
        com.allternit.core.files.FilesSession.bearer = {
            if (AllternitAuth.state.value is AuthState.SignedIn) AllternitAuth.tokenProvider.bearerToken() else null
        }
        // Wave I1: notification channels, push registration after each sign-in, token removal at sign-out.
        com.allternit.feature.push.AllternitPush.start(applicationContext)
        // Sign-out clears the person's Files key material, Files drive and voice keys (iOS clearsPersonData).
        com.allternit.feature.settings.SettingsPersonData.start(applicationContext)
        // Product activity: flush the queue while the leaving account's token still works, then clear it.
        AllternitAuth.addSignOutHook { com.allternit.core.api.ActivityClient.detach() }
        // The Office's company: its last changes are saved while the token still works, then its copy on this phone goes with the account.
        AllternitAuth.addSaveBeforeLeaving { com.allternit.feature.office.OfficeFeature.saveBeforeLeaving(applicationContext) }
        AllternitAuth.addSignOutHook { com.allternit.feature.office.OfficeFeature.signOut(applicationContext) }
        AllternitAuth.addSignOutHook {
            com.allternit.feature.delivery.DeliverySender.signOut(applicationContext)
            com.allternit.feature.delivery.DeliveryTracking.stop(applicationContext)
            com.allternit.feature.delivery.DeliverySession.workspace = null
        }
        // D2-13g app lock: locked at launch when it is on (once per process, not on rotation).
        AppLock.start(applicationContext)
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        consumeGuest(intent)
        setContent {
            val state by AllternitAuth.state.collectAsState()
            val signedIn = state is AuthState.SignedIn || skippedAuth
            // App lock privacy: no app content in the recents thumbnail or screenshots while the lock is on or shown.
            val lockActive by AppLock.active.collectAsState()
            val lockShown by AppLock.locked.collectAsState()
            LaunchedEffect(signedIn, lockActive, lockShown) {
                applyLockPrivacy(active = signedIn && lockActive, locked = signedIn && lockShown)
            }
            LaunchedEffect(state is AuthState.SignedOut) { if (state is AuthState.SignedOut) AppLock.signedOut() }
            // Wave H1 (iOS StorePurchaseManager.start at launch): load the store catalog and post every open Play purchase,
            // again after each sign-in. Nothing is bought here.
            LaunchedEffect(state is AuthState.SignedIn) {
                if (state is AuthState.SignedIn) com.allternit.feature.billing.PlayPurchases.start(applicationContext)
            }
            // Product activity (signed in only): start collecting after sign-in; "signed_in" when this process saw the sign-in happen.
            var sawSignedOut by remember { mutableStateOf(false) }
            LaunchedEffect(state) { if (state is AuthState.SignedOut) sawSignedOut = true }
            LaunchedEffect(state is AuthState.SignedIn) {
                if (state is AuthState.SignedIn) {
                    val version = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull().orEmpty()
                    com.allternit.core.api.ActivityClient.attach(application, ShellApi.okHttp, com.allternit.core.api.ApiConfig().cloudBaseUrl, version)
                    if (sawSignedOut) { sawSignedOut = false; com.allternit.core.api.ActivityClient.track("signed_in") }
                }
            }
            LaunchedEffect(state is AuthState.SignedIn, pendingDeeplink) {
                val link = pendingDeeplink
                if (state is AuthState.SignedIn && link != null) {
                    pendingDeeplink = null
                    com.allternit.core.api.ActivityClient.track("deeplink.opened", "link" to link.first, "target_id" to link.second)
                }
            }
            val firstRun = remember { FirstRunStore(applicationContext) }
            LaunchedEffect(firstRun) { firstRun.load() }
            // Sign-in is always dark, like iOS LoginGateView; the workspace is light by default.
            // System bar icons follow the screen: light icons on the dark sign-in, dark icons on
            // the light workspace. Bars stay transparent (no grey 3-button nav scrim).
            val appearance = com.allternit.feature.settings.AppearancePrefs.mode
            DisposableEffect(signedIn, appearance) {
                applySystemBars(darkContent = !signedIn || appearance == ThemeMode.Dark)
                onDispose {}
            }
            // Settings > Appearance picks the workspace theme (light by default); sign-in is always dark.
            LaunchedEffect(Unit) { com.allternit.feature.settings.AppearancePrefs.load(applicationContext) }
            AllternitTheme(themeMode = if (signedIn) com.allternit.feature.settings.AppearancePrefs.mode else ThemeMode.Dark) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(AllternitTheme.colors.bgPrimary)
                        // Maestro selects Modifier.testTag ids as resource ids (maestro/ids.md).
                        .semantics { testTagsAsResourceId = true },
                    contentAlignment = Alignment.Center,
                ) {
                    CompositionLocalProvider(LocalSetupHandoff provides handoffHost) {
                    val guest = guestInvite
                    if (guest != null) {
                        if (!signedIn || !lockShown) androidx.compose.runtime.key(guest) {
                            androidx.activity.compose.BackHandler { guestInvite = null }
                            GuestJoin(guest, java.util.Locale.getDefault().language) { guestInvite = null }
                        }
                    } else when (val s = state) {
                        is AuthState.SignedIn -> when {
                            !firstRun.loaded -> Unit
                            !firstRun.isComplete -> FirstRunGate(firstRun, s.account.firstName, onDone = ::openSetupFix)
                            else -> WorkspaceShell(account = s.account, openSettingsOnStart = openSettingsOnStart, launch = shellLaunch)
                        }
                        else -> if (skippedAuth) {
                            WorkspaceShell(account = SampleWorkspace.account, launch = shellLaunch)
                        } else {
                            when (s) {
                                AuthState.Starting, AuthState.Finishing -> CircularProgressIndicator(
                                    modifier = Modifier.size(28.dp),
                                    strokeWidth = 2.5.dp,
                                    color = AllternitTheme.colors.textSecondary,
                                )
                                is AuthState.Unavailable -> FriendlyState(
                                    style = FriendlyStyle.Offline,
                                    title = "Can't reach sign-in",
                                    message = s.message,
                                    actionTitle = "Try again",
                                    onAction = AllternitAuth::retry,
                                ) {
                                    Icon(
                                        painter = painterResource(com.allternit.core.design.R.drawable.ph_globe),
                                        contentDescription = null,
                                        tint = AllternitTheme.colors.textSecondary,
                                    )
                                }
                                else -> SignInScreen(
                                    onSkipAuth = if (BuildConfig.DEBUG) ({ skippedAuth = true }) else null,
                                )
                            }
                        }
                    }
                    }
                    if (state is AuthState.SignedIn) deliveryLink?.let { uri ->
                        com.allternit.feature.chat.DeliveryAppScreen(uri.intake, uri.workspace) { deliveryLink = null }
                    }
                    openedDocument?.let { uri ->
                        com.allternit.feature.office.LocalDocumentScreen(uri, onClose = { openedDocument = null })
                    }
                    // Over setup and then over the freshly mounted workspace (iOS runs it in its own window).
                    handoff?.let { spec ->
                        SetupHandoffOverlay(spec, dark = !signedIn, onDone = { handoff = null })
                    }
                    // D2-13g app lock (iOS twin D2-13f): last, above everything, in its own secure window.
                    if (signedIn) AppLockScreen()
                }
            }
        }
        if (BuildConfig.DEBUG) readDebugLaunch(intent)
        handleDebugTicket(intent)
        readOpenedDocument(intent)
        readPushTap(intent)
        readSystemLink(intent)
    }

    /** Foreground: refresh the status snapshot and redraw the widget, tiles, shortcuts and the ongoing run notification. */
    override fun onStart() {
        super.onStart()
        // App lock: locks again when the app was in the background for AppLock.GRACE_MS or longer.
        AppLock.onForeground(this)
        lifecycleScope.launch {
            val snap = runCatching { com.allternit.feature.system.StatusSync.refresh(applicationContext) }.getOrNull()
            com.allternit.feature.push.LiveRunNotification.update(applicationContext, snap)
        }
    }

    override fun onStop() {
        super.onStop()
        AppLock.onBackground()
    }

    /**
     * Hides app content while the lock is on. Android 13+ turns off the recents thumbnail only, so screenshots keep
     * working; older versions have no such switch, so the window is FLAG_SECURE while the lock is on. Shown, the lock
     * screen's own window is FLAG_SECURE too ([AppLockScreen]).
     */
    private fun applyLockPrivacy(active: Boolean, locked: Boolean) {
        if (Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(!active)
        val secure = locked || (active && Build.VERSION.SDK_INT < 33)
        if (secure) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }

    /**
     * An `allternit://` link from the widget, a Quick Settings tile or a shortcut (iOS DeepLinkRouter): `inbox`,
     * `inbox/<id>`, `bot/<id>/chat`, `bot/main/chat`, `call/main`, `handoff`, `routines`, `billing`. The workspace applies it
     * through [ShellLaunch.nonce] like a notification tap.
     */
    private fun readSystemLink(intent: Intent) {
        val uri = intent.data ?: return
        if (intent.action == Intent.ACTION_VIEW) com.allternit.feature.delivery.DeliveryLinks.parse(uri.toString())?.let {
            deliveryLink = it
            intent.data = null
            return
        }
        if (readGiftLink(intent, uri)) return
        if (intent.action != Intent.ACTION_VIEW || uri.scheme != com.allternit.feature.system.SystemLinks.SCHEME) return
        val segments = listOfNotNull(uri.host) + uri.pathSegments
        // Island bar (lane 36): allternit://bar?app=&tool=&v.<key>= opens the translucent bar over the app.
        // With `bar.island` off the link falls through to Home like any unknown link.
        if (segments.firstOrNull() == com.allternit.feature.bar.BarDeepLink.HOST && com.allternit.feature.bar.BarFlag.isOn(this)) {
            startActivity(com.allternit.feature.bar.BarDeepLink.intent(this, com.allternit.feature.bar.BarDeepLink.parse(uri) ?: com.allternit.feature.bar.BarLinkRequest()))
            intent.data = null
            return
        }
        val nonce = System.nanoTime()
        shellLaunch = when (segments.firstOrNull()) {
            "account-app" -> ShellLaunch(accountApp = segments.getOrNull(1)?.takeIf { it.matches(Regex("[a-zA-Z0-9_-]{1,128}")) }, nonce = nonce)
            "inbox" -> KernelApprovalLink.parse(segments)
                ?.let { ShellLaunch(sheet = "inbox", kernelApproval = it, nonce = nonce) }
                ?: ShellLaunch(sheet = "inbox", inboxItem = segments.getOrNull(1), nonce = nonce)
            // Shell IA 12-04: Bots is a rail, not a mode. Links that opened Bots mode open Home with the Bots rail.
            // The Bots rail opens the bot's chat; "main" is the first bot of the roster (BotsLaunch.openBotId null opens the launchpad).
            "bot" -> ShellLaunch(mode = ShellMode.Home, botsRail = true, botId = segments.getOrNull(1)?.takeIf { it != "main" }, nonce = nonce)
            // iOS DeepLinkHost .callMain: the main bot's chat in the Bots rail (its voice button starts the call).
            "call" -> ShellLaunch(mode = ShellMode.Home, botsRail = true, openMain = true, nonce = nonce)
            "handoff" -> ShellLaunch(mode = ShellMode.Home, botsRail = true, nonce = nonce)
            "routines", "routine" -> ShellLaunch(tab = "automation-tasks", nonce = nonce)
            // The renewals widget: Settings > Billing.
            "billing" -> ShellLaunch(tab = "settings", settingsPage = "billing", nonce = nonce)
            // iOS DeepLink.computerConsole: allternit://computers/<id> opens that computer's console detail.
            "computers" -> ShellLaunch(mode = ShellMode.Aci, tab = "computers", computerId = segments.getOrNull(1), nonce = nonce)
            else -> ShellLaunch(mode = ShellMode.Home, nonce = nonce)
        }
        intent.data = null
    }

    /**
     * Gift-email app links (CONTRACT section 5): `https://ai.allternit.com/?allternit_template=<ids>` opens the bot
     * templates (the first known id is picked, an unknown id leaves the gallery open) and
     * `?allternit_connect=<id>` opens Apps & Extensions. Signed out, the sign-in screen shows first and the link
     * is applied once the workspace is up (the launch is held in [shellLaunch]). Each open sends `deeplink.opened`.
     */
    private fun readGiftLink(intent: Intent, uri: android.net.Uri): Boolean {
        if (intent.action != Intent.ACTION_VIEW || uri.scheme != "https" || uri.host != "ai.allternit.com") return false
        val template = uri.getQueryParameter("allternit_template")
        val connect = uri.getQueryParameter("allternit_connect")
        if (template == null && connect == null) return false
        val ok = Regex("^[a-z0-9._:-]{1,64}$")
        val nonce = System.nanoTime()
        if (template != null) {
            val ids = template.lowercase().split(',').map { it.trim() }.filter { ok.matches(it) }.take(8)
            shellLaunch = ShellLaunch(mode = ShellMode.Bots, templateIds = ids, nonce = nonce)
            pendingDeeplink = "template" to (ids.firstOrNull() ?: "unknown")
        } else {
            val id = connect.orEmpty().lowercase().takeIf { ok.matches(it) } ?: "unknown"
            shellLaunch = ShellLaunch(tab = "connectors", nonce = nonce)
            pendingDeeplink = "connect" to id
        }
        intent.data = null
        return true
    }

    /**
     * Opens a computer's terminal or Factory row (`/terminal/<id>`, `/factory/sessions/<address>`) in Code, the
     * same way a blocked pane's push does: used by the drawer's and the Sessions overview's "On <computer>" rows.
     */
    internal fun openLiveUrl(url: String) {
        if (com.allternit.feature.code.OnYourComputer.pushTarget(url) == null) return
        shellLaunch = ShellLaunch(mode = ShellMode.Code, liveUrl = url, nonce = System.nanoTime())
    }

    /** Android 8-9 screen-lock confirmation for agent approvals and the app lock (DeviceAuth). Newer versions use BiometricPrompt. */
    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (com.allternit.core.auth.DeviceAuth.onActivityResult(requestCode, resultCode)) return
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
    }

    /**
     * A tapped notification (or its Open / Review button) opens what it points at (iOS
     * PushNotificationManager.handleTap → DeepLinkRouter): the inbox item, Decisions for an approval, Settings, or
     * Bots for a bot's message. The workspace applies it when it is already up ([ShellLaunch.nonce]).
     */
    private fun readPushTap(intent: Intent) {
        val tap = com.allternit.feature.push.AllternitPush.readTap(intent) ?: return
        val nonce = System.nanoTime()
        val url = tap.url.orEmpty()
        val mcpThread = tap.mcpThread
        shellLaunch = when {
            // AllternitOS kernel approval (KERNEL_APPROVAL): its row in Needs you, never answered from the notification.
            tap.kernelApproval != null -> ShellLaunch(sheet = "inbox", kernelApproval = tap.kernelApproval, nonce = nonce)
            // A blocked Factory pane's push (data.openUrl): its terminal, or its row in Code.
            com.allternit.feature.code.OnYourComputer.pushTarget(url) != null -> ShellLaunch(mode = ShellMode.Code, liveUrl = url, nonce = nonce)
            // A computer_alert push (or a /computers/<id> url): that computer's console detail.
            // An aci.attention push (`/computers/<id>?run=<run_id>`): that run's screen, not the console.
            tap.computer != null && tap.run != null -> ShellLaunch(mode = ShellMode.Aci, computerId = tap.computer, runId = tap.run, nonce = nonce)
            tap.computer != null -> ShellLaunch(mode = ShellMode.Aci, tab = "computers", computerId = tap.computer, nonce = nonce)
            tap.inboxItem != null -> ShellLaunch(sheet = "inbox", inboxItem = tap.inboxItem, nonce = nonce)
            // MCP event pushes (#3661): the chat thread they name, or the Needs-you inbox when the runtime sent none.
            mcpThread != null -> ShellLaunch(mode = ShellMode.Bots, botId = mcpThread.first, sessionId = mcpThread.second, nonce = nonce)
            tap.mcpInbox -> ShellLaunch(sheet = "inbox", nonce = nonce)
            tap.event == "approval.requested" -> ShellLaunch(sheet = "inbox", nonce = nonce)
            url.contains("settings") -> ShellLaunch(tab = "settings", nonce = nonce)
            // A bot's message: Home with the Bots rail (Shell IA 12-04, Bots is not a mode).
            tap.botId != null -> ShellLaunch(mode = ShellMode.Home, botsRail = true, botId = tap.botId, sessionId = tap.sessionId, nonce = nonce)
            tap.sessionId != null -> ShellLaunch(mode = ShellMode.Home, botsRail = true, nonce = nonce)
            else -> ShellLaunch(mode = ShellMode.Home, nonce = nonce)
        }
    }

    /** An ACTION_VIEW on a content or file Uri (a PDF, text, Word or Excel file) opens in the local document viewer. */
    private fun readOpenedDocument(intent: Intent) {
        if (com.allternit.feature.shell.interpret.InterpretInbox.accept(intent)) return
        val uri = intent.data
        if (intent.action == Intent.ACTION_VIEW && uri != null && (uri.scheme == "content" || uri.scheme == "file")) openedDocument = uri
    }

    /**
     * iOS opens the fix's Settings page through DeepLinkRouter once the workspace is up. The
     * notifications fix opens Android's own notification settings for the app; every other
     * section opens the workspace's Settings page.
     */
    private fun openSetupFix(fix: String?) {
        when (fix) {
            null -> Unit
            "notifications" -> runCatching {
                startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName))
            }
            else -> openSettingsOnStart = true
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (consumeGuest(intent)) return
        handleDebugTicket(intent)
        readOpenedDocument(intent)
        readPushTap(intent)
        readSystemLink(intent)
    }

    /**
     * iOS LaunchArguments for Maestro and screenshots, as intent extras. Maestro sends
     * `launchApp: arguments:` as extras; keys may carry leading dashes and values may be
     * strings or booleans, so both are read loosely (iOS launchArgumentEnabled / Value).
     */
    private fun readDebugLaunch(intent: Intent) {
        if (!BuildConfig.DEBUG) return
        val extras = intent.extras ?: return
        val values = extras.keySet().associate { key ->
            @Suppress("DEPRECATION")
            key.trimStart('-') to extras.get(key)?.toString()
        }
        fun enabled(key: String) = values.containsKey(key) && values[key]?.lowercase() != "false"
        fun value(key: String) = values[key]?.takeIf { it.isNotBlank() && it != "true" }
        if (enabled("skip-auth")) skippedAuth = true
        // Debug sample workspace (Harbor Bakery, like iOS -sample-workspace): signed in on canned data, no network. See SampleWorkspace.
        if (enabled("sample-workspace")) { SampleWorkspace.activate(applicationContext); if (SampleWorkspace.enabled) skippedAuth = true }
        // `-shell-mode <home|code|aci>`; a legacy `bots` (and `-bots` / `-open-bots`) opens Home with the Bots rail
        // (Shell IA 12-04 decision 2), like iOS AppModeStore.
        val picked = value("shell-mode")?.let { ShellMode.fromRaw(it) } ?: when {
            enabled("chat") -> ShellMode.Home
            enabled("code") -> ShellMode.Code
            enabled("browser") || enabled("open-aci") -> ShellMode.Aci
            enabled("bots") || enabled("open-bots") -> ShellMode.Bots
            else -> null
        }
        val botsRail = picked == ShellMode.Bots
        val mode = if (botsRail) ShellMode.Home else picked
        val tab = value("open-tab") ?: when {
            enabled("open-settings") || enabled("calm-settings") -> "settings"
            enabled("calm-search") -> "search"
            enabled("open-projects") -> "projects"
            enabled("open-artifacts") -> "artifacts-library"
            enabled("open-automation") -> "automation-tasks"
            enabled("open-customize") -> "customize"
            enabled("open-models") -> "models"
            else -> null
        }
        val sheet = when {
            enabled("open-inbox") -> "inbox"
            enabled("open-quick-task") -> "quick-task"
            enabled("open-continue-cli") -> "continue-cli"
            else -> null
        }
        shellLaunch = ShellLaunch(
            tab = tab,
            sidebar = enabled("sidebar") || enabled("calm-drawer-open"),
            mode = mode,
            botsRail = botsRail,
            sheet = sheet,
            inboxItem = value("inbox-item"),
        )
    }

    private fun handleDebugTicket(intent: Intent) {
        if (!BuildConfig.DEBUG) return
        val ticket = intent.getStringExtra(EXTRA_TICKET)?.takeIf { it.isNotBlank() } ?: return
        intent.removeExtra(EXTRA_TICKET)
        lifecycleScope.launch {
            val ready = AllternitAuth.state.first { it !is AuthState.Starting }
            if (ready !is AuthState.SignedOut) {
                Log.i(TAG, "ticket ignored: already $ready")
                return@launch
            }
            val result = AllternitAuth.signInWithTicket(ticket)
            Log.i(TAG, "ticket sign-in: ${result.error ?: "ok"}")
        }
    }

    private companion object {
        const val TAG = "AllternitMain"
        const val EXTRA_TICKET = "ticket"
    }
}
