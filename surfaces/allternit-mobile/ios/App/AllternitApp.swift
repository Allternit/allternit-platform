import SwiftUI
import CoreSpotlight
import ClerkKit
import ClerkKitUI

@main
struct AllternitApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var authManager = AuthManager.shared
    /// Platform mode state (chat/cowork/code/browser) + composer agent
    /// state, available environment-wide so every surface reads the same
    /// mode accent and agent pill context.
    @StateObject private var modeStore = AppModeStore()
    @StateObject private var agentModeStore = AgentModeStore()
    /// First-launch onboarding gate (Phase 10) — `isComplete` flips drive
    /// the root swap from OnboardingView to the workspace.
    @StateObject private var onboardingStore = OnboardingStore.shared
    @Environment(\.scenePhase) private var scenePhase
    @State private var openedDocumentURL: URL?
    /// DEBUG-only manual bypass from the login gate so the app can be opened
    /// without signing in (addresses the "open app without auth" gap).
    @State private var skipAuthRequested = false

    init() {
        AuthManager.shared.configure(publishableKey: AppConfig.clerkPublishableKey)
        // In-App Purchase: listen for transactions (renewals, Ask to Buy,
        // refunds) from launch and post any left unfinished (StoreKit 2).
        StorePurchaseManager.shared.start()
        // Must register before this initializer returns — BGTaskScheduler
        // requires the handler in place before app launch completes.
        BackgroundRefreshManager.register()
        // Registers the scene observer that applies the saved Light/Dark/System
        // choice as soon as the first window activates.
        _ = AppearanceStore.shared
        // Native Bridge: the send shortcut (I3) drains the send executor's
        // queue of approved texts (I5).
        SendExecutor.installShortcutQueue()
        #if DEBUG
        // `-reset-onboarding` (DEBUG only): also clears the Phase-10
        // onboarding gate (the ChatView site clears the dictation/priming
        // flags). Clearing here means THIS launch lands on page 1.
        PhoneSurfacesGallery.installIfRequested()
        CloudCreditsGallery.installIfRequested()
        MessagesBridgeGallery.installIfRequested()
        ComputersGallery.installIfRequested()
        if launchArgumentEnabled("reset-onboarding") {
            OnboardingStore.shared.reset()
        }
        #endif
    }

    @ViewBuilder
    private var rootContent: some View {
        if authManager.isClerkConfigured || shouldSkipAuth {
            // Only inject Clerk.shared when the SDK was actually
            // configured; otherwise `Clerk.shared` traps on access.
            if authManager.isClerkConfigured {
                gatedContent
                    // ClerkKitUI views (AuthView) read Clerk from the environment.
                    .environment(Clerk.shared)
            } else {
                gatedContent
            }
        } else {
            // Publishable key placeholder not filled in — LoginGateView
            // shows the setup hint instead of crashing on Clerk.shared.
            // DEBUG: still expose the skip-auth affordance so the app can
            // be opened without a configured Clerk app.
            LoginGateView(onSkipAuth: {
                skipAuthRequested = true
            })
        }
    }

    var body: some Scene {
        WindowGroup {
            Group {
                #if DEBUG
                if let name = McpWatchFixtureRender.outputName {
                    Color.white.task { McpWatchFixtureRender.renderAndExit(name) }
                } else if RuntimeCardGallery.isEnabled {
                    // -RuntimeCardFixture / -TasksFixture: vendor cards without a signed-in session.
                    RuntimeCardGalleryView()
                } else if CalmGallery.isEnabled {
                    // -calm-gallery: glass, haptics and motion presets (phone calm I1).
                    CalmGalleryView()
                } else {
                    rootContent
                }
                #else
                rootContent
                #endif
            }
            .environmentObject(authManager)
            .modifier(InterpretPresentation())
            // Settings → App → Open links in: one openURL handler for the whole app.
            .openLinksHandler()
            .reviewPrompt()
            .sheet(isPresented: $authManager.isPresentingAuth, onDismiss: {
                authManager.refreshAuthState()
            }) {
                // The sheet is only presented after Clerk is configured, but
                // SwiftUI may evaluate the content view eagerly. Avoid touching
                // Clerk.shared unless the SDK is actually configured.
                if authManager.isClerkConfigured {
                    clerkAuthSheet
                        .environment(Clerk.shared)
                        // Skip Clerk's Create organization step (AuthManager).
                        .task(id: Clerk.shared.session?.status) {
                            await authManager.finishOrganizationTaskIfNeeded()
                        }
                } else {
                    EmptyView()
                }
            }
            // D2-13f app lock: locked at launch when on; signed out drops it.
            .onAppear { AppLockStore.shared.appeared() }
            .onChange(of: isKnownSignedOut, initial: true) { _, signedOut in
                if signedOut {
                    AppLockStore.shared.signedOut()
                    InterpretStore.shared.resetAccount()
                }
            }
            .task { await AgentAskStore.shared.refreshAll() }
            .onChange(of: scenePhase) { _, newPhase in
                AppLockStore.shared.sceneChanged(newPhase)
                if newPhase == .active {
                    authManager.refreshAuthState()
                    PushNotificationManager.shared.clearBadge()
                    // Voice keys saved to the account: newer copy wins (no-op while off).
                    Task { await VoiceKeySync.shared.sync() }
                    // Pending asks (incl. async ones that arrived while closed).
                    Task { await AgentAskStore.shared.refreshAll() }
                    ProductActivity.track("app.opened")
                } else if newPhase == .background {
                    BackgroundRefreshManager.scheduleNextRefresh()
                    ProductActivity.flush()
                }
            }
            .onOpenURL { url in
                if InterpretEntry.handle(url) { return }
                // A shortcut a bot ran finished (x-callback,
                // allternit://shortcut-result): answer that run, open nothing.
                if ShortcutBridge.shared.handle(url: url) { return }
                // Universal Links (ai./m.allternit.com) and allternit:// open
                // in the workspace; anything else is a document to view.
                if DeepLinkRouter.shared.open(url: url) { return }
                openedDocumentURL = url
            }
            .onContinueUserActivity(CSSearchableItemActionType) { activity in
                if let url = SpotlightIndexer.url(from: activity) { DeepLinkRouter.shared.open(url: url) }
            }
            .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
                if let url = activity.webpageURL {
                    if InterpretEntry.handle(url) { return }
                    DeepLinkRouter.shared.open(url: url)
                }
            }
            .sheet(isPresented: Binding(
                get: { openedDocumentURL != nil },
                set: { if !$0 { openedDocumentURL = nil } }
            )) {
                if let url = openedDocumentURL {
                    LocalDocumentView(fileURL: url)
                }
            }
        }
    }

    /// Clerk's sheet; after "Switch account" (I14b) it opens with that
    /// account's email filled in (`AuthView.initialIdentifier`).
    @ViewBuilder
    private var clerkAuthSheet: some View {
        let view = AuthView(mode: authManager.authEntryMode == .signUp ? .signUp : .signIn)
        if authManager.authEntryMode == .signIn, let email = authManager.pendingSignInEmail {
            view.initialIdentifier(email)
        } else {
            view
        }
    }

    @ViewBuilder
    private var gatedContent: some View {
        if authManager.isSignedIn || shouldSkipAuth {
            // Phase 10: first-launch onboarding runs BEFORE the workspace
            // (root swap — it never covers LoginGateView). Completing or
            // skipping flips `isComplete` and swaps in the workspace.
            if (!onboardingStore.isComplete && !shouldBypassOnboarding)
                || Self.forceOnboardingForTesting {
                OnboardingView()
            } else {
                MainWorkspaceView()
                    // iPhone link: screen-sharing banner, share prompt,
                    // control socket lifecycle (Features/Phones).
                    .appPhoneOverlays()
                    .environmentObject(modeStore)
                    .environmentObject(agentModeStore)
                    // Workspace with no session (skip sign-in, DEBUG/review
                    // builds): start from Home, never the saved Bots/Code
                    // tab, which is a sign-in dead end. Signed-in launches
                    // keep the saved mode.
                    .onAppear {
                        if !authManager.isSignedIn, modeStore.shellMode != .home {
                            modeStore.setShellMode(.home)
                        }
                    }
            }
        } else {
            LoginGateView(onSkipAuth: {
                skipAuthRequested = true
            })
        }
    }

    /// True only when the app knows nobody is signed in (Clerk has loaded and
    /// has no session, or Clerk is not set up). While Clerk is still loading
    /// it is false, so a signed-in launch never loses its lock to a race.
    private var isKnownSignedOut: Bool {
        if shouldSkipAuth || authManager.isSignedIn || SampleWorkspace.isEnabled { return false }
        guard authManager.isClerkConfigured else { return true }
        return Clerk.shared.isLoaded && Clerk.shared.session == nil
    }

    /// DEBUG-only: true when the `-skip-auth` launch argument is present or
    /// the user tapped the login gate's skip button.
    private var shouldSkipAuth: Bool {
        #if DEBUG
        Self.skipAuthForTesting || skipAuthRequested
        #else
        false
        #endif
    }

    /// DEBUG-only: bypass onboarding when skipping auth so the workspace is
    /// reachable immediately.
    private var shouldBypassOnboarding: Bool {
        #if DEBUG
        Self.bypassOnboardingForTesting || skipAuthRequested
        #else
        false
        #endif
    }

    /// `-skip-auth` (DEBUG builds only): bypasses the Clerk gate to exercise
    /// the workspace UI without an account. API calls go out without a
    /// Bearer token, so backend-fed views show their error/empty states.
    private static var skipAuthForTesting: Bool {
        #if DEBUG
        launchArgumentEnabled("skip-auth")
        #else
        false
        #endif
    }

    /// `-open-onboarding` (DEBUG builds only): force-show the Phase-10
    /// onboarding flow regardless of the complete flag, for screenshots.
    private static var forceOnboardingForTesting: Bool {
        #if DEBUG
        launchArgumentEnabled("open-onboarding")
        #else
        false
        #endif
    }

    /// Workspace-targeting DEBUG args imply "past onboarding" — simctl has
    /// no tap injection, so without this the Phase-10 gate would swallow
    /// the regression args (`-autosend`, `-open-settings`, …) on a fresh
    /// install before they ever reach the workspace.
    private static var bypassOnboardingForTesting: Bool {
        #if DEBUG
        launchArgumentEnabled("autosend")
            || launchArgumentEnabled("open-settings")
            || launchArgumentEnabled("open-settings-memory")
            || launchArgumentEnabled("open-settings-privacy")
            || launchArgumentEnabled("open-settings-connections")
            || launchArgumentEnabled("open-settings-platform")
            || launchArgumentEnabled("open-settings-data")
            || launchArgumentEnabled("open-settings-brain-spike")
            || launchArgumentEnabled(LaunchArgument.calmSettings)
            || launchArgumentEnabled(LaunchArgument.calmSettingsAdvanced)
            || launchArgumentEnabled(LaunchArgument.calmSettingsInfo)
            || launchArgumentEnabled(LaunchArgument.calmUsage)
            || launchArgumentEnabled("open-usage")
            || launchArgumentEnabled("open-plus-sheet")
            || launchArgumentEnabled("open-plus-permission")
            || launchArgumentEnabled("open-plus-computer")
            || launchArgumentEnabled("open-chat-menu")
            || launchArgumentEnabled("calm-drawer-open")
            || launchArgumentEnabled("calm-gallery")
            || launchArgumentEnabled("calm-chip")
            || launchArgumentEnabled("calm-deck-open")
            || launchArgumentEnabled("calm-swipe-tip")
            || launchArgumentEnabled("calm-fan")
            || launchArgumentEnabled("calm-shelf")
            || launchArgumentEnabled("calm-recents-select")
            || launchArgumentEnabled("calm-overview-menu")
            || launchArgumentEnabled("calm-search")
            || launchArgumentEnabled("calm-jump-button")
            || launchArgumentEnabled("calm-code-sessions")
            || launchArgumentValue("calm-code-filter") != nil
            || launchArgumentEnabled("calm-code-scheduled")
            || launchArgumentEnabled("calm-code-start")
            || launchArgumentEnabled("calm-code-device")
            || launchArgumentEnabled("calm-code-connect")
            || launchArgumentEnabled("calm-projects-pill")
            || launchArgumentEnabled("calm-projects-explainer")
            || launchArgumentEnabled("calm-new-project")
            || launchArgumentValue("calm-artifacts-filter") != nil
            || launchArgumentEnabled("calm-artifacts-list")
            || CalmArtifactLaunch.isActive
            || launchArgumentEnabled("open-mode-dial")
            || launchArgumentEnabled("open-incognito")
            || launchArgumentEnabled("enable-agent-mode")
            || launchArgumentEnabled("open-agent-sheet")
            || launchArgumentEnabled("open-agent-hub")
            || launchArgumentEnabled("open-agent-detail")
            || launchArgumentEnabled("open-avatar-editor")
            || launchArgumentEnabled("open-new-workspace-file")
            || launchArgumentEnabled("open-workspace-file")
            || launchArgumentEnabled("open-voice-mode")
            || launchArgumentEnabled("open-voice-settings")
            || launchArgumentEnabled("open-code-thread")
            || launchArgumentEnabled("open-code-thread-id")
            || launchArgumentEnabled("open-code-filter")
            || launchArgumentEnabled("open-projects")
            || launchArgumentEnabled("open-project-detail")
            || launchArgumentEnabled("open-new-project")
            || launchArgumentEnabled("open-artifacts")
            || launchArgumentEnabled("open-browser-chat")
            || launchArgumentEnabled("open-connectors")
            || launchArgumentEnabled("open-automation")
            || launchArgumentEnabled("open-models")
            || launchArgumentEnabled("open-aci")
            || launchArgumentEnabled("open-customize")
            || launchArgumentEnabled("customize-mcp-apps")
            || launchArgumentEnabled("open-mcp-maker")
            || launchArgumentEnabled("mcp-sample-apps")
            || launchArgumentValue("open-mcp-app") != nil
            || launchArgumentValue("customize-tab") != nil
            || launchArgumentEnabled("brain-spike-auto")
            || launchArgumentEnabled("chat")
            || launchArgumentEnabled("code")
            || launchArgumentEnabled("browser")
        #else
        false
        #endif
    }
}

/// Native sign-in with the approved offline wordmark/Gizzi/cast loop above
/// real Apple, Google, GitHub and Clerk email authentication. The illustration
/// never receives credentials. Small phones scroll; authentication is usable
/// immediately, including when the animation has not loaded.
struct LoginGateView: View {
    @EnvironmentObject var auth: AuthManager
    @Environment(\.colorScheme) private var colorScheme

    var onSkipAuth: (() -> Void)? = nil

    @State private var email = ""
    @State private var showEmail = false
    /// Clerk's own sheet for the email steps (password or code), started from the Email field.
    @State private var emailAuth: EmailAuth?
    @FocusState private var emailFocused: Bool

    private struct EmailAuth: Identifiable {
        let id = UUID()
        let identifier: String
    }

    private var palette: SignInPalette { SignInPalette(.dark) }

    private var arrivalTheme: ClerkTheme {
        var theme = ClerkTheme.default
        theme.colors.background = Color(hex: "#141413")
        theme.colors.input = Color(hex: "#20201D")
        theme.colors.foreground = Color(hex: "#F0EEE6")
        theme.colors.mutedForeground = Color(hex: "#AAA9A1")
        theme.colors.primary = Color(hex: "#F0EEE6")
        theme.colors.primaryForeground = Color(hex: "#141413")
        theme.colors.inputForeground = Color(hex: "#F0EEE6")
        theme.colors.secondaryButtonBackground = Color(hex: "#20201D")
        theme.colors.secondaryButtonForeground = Color(hex: "#F0EEE6")
        theme.colors.border = Color(hex: "#4B4A43")
        return theme
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                LoginArrivalView(paused: emailAuth != nil || emailFocused || showEmail || auth.signingInWith != nil || auth.isSigningInWithApple)
                Text("Your bots.\nYour workspace.")
                    .font(.system(size: 29, weight: .semibold))
                    .tracking(-1)
                    .multilineTextAlignment(.center)
                    .foregroundStyle(palette.ink)
                    .frame(maxWidth: .infinity)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("loginHeadline")
                Text("Chat, build and work together.\nAll in one place.")
                    .font(.system(size: 13))
                    .multilineTextAlignment(.center)
                    .foregroundStyle(palette.sub)
                    .frame(maxWidth: .infinity)
                    .padding(.bottom, 16)
                rail
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)
            .padding(.bottom, 24)
            .frame(maxWidth: 480)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .scrollDismissesKeyboard(.interactively)
        .background(Color(hex: "#141413").ignoresSafeArea())
        .environment(\.colorScheme, .dark)
        // "Switch account" (I14b): the email form opens with that account's
        // email filled in; Continue hands it to Clerk (`initialIdentifier`).
        .onAppear(perform: applyPendingEmail)
        .onChange(of: auth.pendingSignInEmail) { _, _ in applyPendingEmail() }
        .sheet(item: $emailAuth, onDismiss: { auth.refreshAuthState() }) { start in
            if auth.isClerkConfigured {
                emailAuthView(start.identifier)
                    .environment(Clerk.shared)
                    .environment(\.clerkTheme, arrivalTheme)
                    .preferredColorScheme(.dark)
                    .presentationBackground(Color(hex: "#141413"))
                    .task(id: Clerk.shared.session?.status) {
                        await auth.finishOrganizationTaskIfNeeded()
                    }
            }
        }
    }

    @ViewBuilder
    private func emailAuthView(_ identifier: String) -> some View {
        if identifier.isEmpty {
            AuthView(mode: .signInOrUp)
        } else {
            AuthView(mode: .signInOrUp).initialIdentifier(identifier)
        }
    }

    /// The compact sign-in rail (web .ast-rail-compact + the stage Clerk form).
    private var rail: some View {
        VStack(alignment: .leading, spacing: 0) {

            if !auth.isClerkConfigured {
                Text("Set CLERK_PUBLISHABLE_KEY in Info.plist to enable sign-in.")
                    .font(.caption)
                    .foregroundStyle(palette.sub)
                    .padding(.bottom, 10)
            }

            VStack(alignment: .leading, spacing: 16) {
                VStack(spacing: 10) {
                    SignInWithAppleRow()
                    ForEach(AuthManager.SocialProvider.allCases.sorted { $0 == .google && $1 != .google }) { provider in
                        SignInSocialButton(provider: provider)
                    }

                    if let error = auth.socialSignInError {
                        Text(error)
                            .font(.system(size: 12.5))
                            .foregroundStyle(colorScheme == .dark ? Color(hex: "#F08A7C") : Color(hex: "#B42318"))
                            .multilineTextAlignment(.center)
                    }
                }

                if showEmail {
                    emailForm
                    Button("All sign-in options") { showEmail = false; emailFocused = false }
                        .font(.system(size: 12))
                        .foregroundStyle(palette.sub)
                } else {
                    Button("Continue with email") { showEmail = true; emailFocused = true }
                        .buttonStyle(SignInButtonStyle(kind: .outline))
                        .accessibilityIdentifier("loginContinueEmail")
                }
            }
            .disabled(!auth.isClerkConfigured)
            .opacity(auth.isClerkConfigured ? 1 : 0.5)

            securedBy
                .frame(maxWidth: .infinity)
                .padding(.top, 20)

            #if DEBUG
            if let onSkipAuth {
                Button(action: {
                    Haptics.light()
                    onSkipAuth()
                }) {
                    Text("Continue without signing in")
                        .font(.subheadline)
                        .fontWeight(.medium)
                        .foregroundStyle(palette.sub)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 12)
                }
                .padding(.top, 4)
                .accessibilityIdentifier("loginSkipAuth")
            }
            #endif

            Text("By continuing you confirm you are 18 or older and agree to the [Terms](https://allternit.com/terms) and [Privacy Policy](https://allternit.com/privacy).")
                .font(.system(size: 11.5))
                .lineSpacing(2)
                .foregroundStyle(palette.mut)
                .tint(palette.ink)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
                .padding(.top, 18)
        }
    }

    /// Clerk's identifier step, styled like the web stage form: "Email"
    /// label, a 44 pt field and the ink Continue button.
    private var emailForm: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Email")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(palette.ink)
                TextField("", text: $email, prompt: Text("you@company.com").foregroundStyle(palette.mut))
                    .font(.system(size: 14))
                    .foregroundStyle(palette.ink)
                    .textContentType(.emailAddress)
                    .keyboardType(.emailAddress)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.continue)
                    .focused($emailFocused)
                    .onSubmit(continueWithEmail)
                    .padding(.horizontal, 14)
                    .frame(height: 44)
                    .background(RoundedRectangle(cornerRadius: 11, style: .continuous).fill(palette.raise))
                    .overlay(
                        RoundedRectangle(cornerRadius: 11, style: .continuous)
                            .strokeBorder(emailFocused ? palette.ink : palette.line, lineWidth: emailFocused ? 2 : 1)
                    )
                    .accessibilityLabel("Email")
            }

            Button(action: continueWithEmail) {
                Text("Continue")
            }
            .buttonStyle(SignInButtonStyle(kind: .ink))
        }
    }

    private func applyPendingEmail() {
        guard let pending = auth.pendingSignInEmail, !pending.isEmpty else { return }
        email = pending
        showEmail = true
    }

    private func continueWithEmail() {
        guard auth.isClerkConfigured else { return }
        emailFocused = false
        emailAuth = EmailAuth(identifier: email.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// "Secured by Clerk" under the form (Clerk's footer on the web).
    private var securedBy: some View {
        HStack(spacing: 4) {
            Text("Secured by")
                .foregroundStyle(palette.sub)
            Text("clerk")
                .fontWeight(.bold)
                .foregroundStyle(palette.sub)
        }
        .font(.system(size: 13))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Secured by Clerk")
    }

    /// "—— or ——" between the social buttons and email.
    private var orDivider: some View {
        HStack(spacing: 12) {
            Rectangle().fill(palette.line).frame(height: 1)
            Text("or")
                .font(.system(size: 11.5))
                .foregroundStyle(palette.mut)
            Rectangle().fill(palette.line).frame(height: 1)
        }
        .accessibilityHidden(true)
    }
}

/// The sign-in buttons' look (web .ast-btn): 44 pt, 11 pt corners, 14 pt
/// semibold. `outline` is the raised white button, `ink` the black one.
struct SignInButtonStyle: ButtonStyle {
    enum Kind { case outline, ink }
    let kind: Kind

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let palette = SignInPalette(colorScheme)
        let pressed = configuration.isPressed
        let background: Color = switch kind {
        case .outline: pressed ? palette.fill : palette.raise
        case .ink: pressed ? palette.ink.opacity(0.88) : palette.ink
        }
        return configuration.label
            .font(.system(size: 14, weight: .semibold))
            .foregroundStyle(kind == .ink ? palette.page : palette.ink)
            .frame(maxWidth: .infinity)
            .frame(height: 44)
            .background(RoundedRectangle(cornerRadius: 11, style: .continuous).fill(background))
            .overlay(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .strokeBorder(kind == .ink ? palette.ink : palette.line, lineWidth: 1)
            )
            .scaleEffect(pressed ? 0.985 : 1)
            .contentShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
    }
}

/// "Continue with GitHub" / "Continue with Google" through Clerk OAuth
/// (`AuthManager.signIn(with:)`).
private struct SignInSocialButton: View {
    let provider: AuthManager.SocialProvider
    @EnvironmentObject private var auth: AuthManager
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Button {
            auth.signIn(with: provider)
        } label: {
            HStack(spacing: 10) {
                if auth.signingInWith == provider {
                    ProgressView()
                        .controlSize(.small)
                } else {
                    logo
                }
                Text("Continue with \(provider.title)")
            }
        }
        .buttonStyle(SignInButtonStyle(kind: .outline))
        .disabled(auth.signingInWith != nil)
        .accessibilityLabel("Continue with \(provider.title)")
    }

    @ViewBuilder
    private var logo: some View {
        switch provider {
        case .github:
            Image("LogoGitHub")
                .renderingMode(.template)
                .resizable()
                .scaledToFit()
                .frame(width: 18, height: 18)
                .foregroundStyle(SignInPalette(colorScheme).ink)
        case .google:
            Image("LogoGoogle")
                .resizable()
                .scaledToFit()
                .frame(width: 18, height: 18)
        }
    }
}

/// "Continue with Apple" on the sign-in screen (App Store 4.8: the web offers
/// Google, so Apple sits beside it, under GitHub and Google like a third
/// social button). Apple's HIG look: black in light mode, white in dark,
/// Apple logo + "Continue with Apple" (one of HIG's allowed titles). Clerk
/// does the exchange (`AuthManager.signInWithApple`).
private struct SignInWithAppleRow: View {
    @EnvironmentObject private var auth: AuthManager
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        VStack(spacing: 6) {
            Button(action: auth.signInWithApple) {
                HStack(spacing: 8) {
                    if auth.isSigningInWithApple {
                        ProgressView()
                            .tint(colorScheme == .dark ? .black : .white)
                    } else {
                        Image(systemName: "apple.logo")
                            .font(.system(size: 16, weight: .semibold))
                    }
                    Text("Continue with Apple")
                        .font(.system(size: 14, weight: .semibold))
                }
                .foregroundColor(colorScheme == .dark ? .black : .white)
                .frame(maxWidth: .infinity)
                .frame(height: 44)
                .background(colorScheme == .dark ? Color.white : Color.black)
                .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
            }
            .accessibilityLabel("Continue with Apple")

            if let error = auth.appleSignInError {
                Text(error)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .multilineTextAlignment(.center)
            }
        }
    }
}
