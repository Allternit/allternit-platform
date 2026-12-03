import SwiftUI

// -----------------------------------------------------------------------------
// SessionRuntimeLook (Runtime views everywhere, steps 14 and 15; plan D1).
//
// ONE host that draws a chat's transcript as its runtime's own screen
// (`RuntimeLookView`) over the real chat, which stays mounted underneath
// (remounting reloads the session and stops a running reply). Bot chats, plain
// chats and Code threads all use it, so the gate and the default live here.
//
// The switch is ONE cycling icon in the header's white capsule
// (`SessionRuntimeSwitchIcons`), like the List · Grid · Deck button: the icon
// shows the view the next tap gives, the label reads "Show as <view>". A second
// cycling icon (Terminal · Desktop) shows only while the Runtime view is on and
// the runtime has both looks. There is no Split on a phone and no rail tab.
//
// How the runtime is found: the session's `metadata.runtime` (AgentSession.runtime),
// else its `sourceRef.harness`; a chat with no session yet uses the runtime the
// composer chip picked; a bot chat passes the runtime of its brain.
//
// Choice order: this screen's tap, the bot's saved view, the runtime-wide choice
// in UserDefaults, then the default (Runtime when the runtime has a look).
// -----------------------------------------------------------------------------

@MainActor
final class SessionRuntimeLookModel: ObservableObject {
    @Published private(set) var runtime: RuntimeEntry?
    @Published private var viewChoice: String?
    @Published private var lookChoice: String?
    private var botView: String?
    private var botLook: String?
    /// A bot saves the choice to its own config as well (its saved view wins).
    var onSave: ((_ view: String, _ look: String) -> Void)?

    // MARK: Finding the runtime

    /// The runtime a chat runs on, from its session metadata, else the picked chip.
    static func runtime(session: AgentSession?, picked: String?, in runtimes: [RuntimeEntry]) -> RuntimeEntry? {
        #if DEBUG
        // `-sample-runtime-look` (DEBUG only): every chat shows Claude Code's screen, for screenshots.
        if launchArgumentEnabled(LaunchArgument.sampleRuntimeLook) { return RuntimeRegistry.get("claude", in: runtimes) }
        #endif
        if let session {
            if let id = session.runtime, let r = RuntimeRegistry.get(id, in: runtimes) { return r }
            if let harness = session.sourceHarness, harness != "gizzi-tui",
               let match = runtimes.first(where: { (r: RuntimeEntry) -> Bool in
                   if r.id == harness { return true }
                   if ChatRuntimeStore.harnessId(r) == harness { return true }
                   let aliases: [String] = r.aliases ?? []
                   let toolAliases: [String] = r.toolAliases ?? []
                   return aliases.contains(harness) || toolAliases.contains(harness)
               }) { return match }
            // A session with no runtime saved yet: only a chat started here passes `picked`.
        }
        guard let picked, picked != "allternit" else { return nil }
        return RuntimeRegistry.get(picked, in: runtimes)
    }

    /// Call whenever the runtime or the bot's saved view changes.
    func configure(runtime: RuntimeEntry?, botView: String? = nil, botLook: String? = nil) {
        if self.runtime?.id != runtime?.id {
            viewChoice = nil
            lookChoice = nil
        }
        if self.runtime != runtime { self.runtime = runtime }
        self.botView = botView
        self.botLook = botLook
    }

    // MARK: State

    var looks: [String] { RuntimeLookTokens.looks(runtime) }
    var hasLook: Bool { !looks.isEmpty }

    private func stored(_ key: String) -> String? {
        guard let id = runtime?.id else { return nil }
        return UserDefaults.standard.string(forKey: "runtimeLook.\(key).\(id)")
    }

    /// "runtime" or "allternit". Split is not offered on a phone: a saved Split shows Runtime.
    var view: String {
        guard hasLook else { return "allternit" }
        let v = viewChoice ?? botView ?? stored("view") ?? "runtime"
        return v == "allternit" ? "allternit" : "runtime"
    }

    var look: String {
        let want = lookChoice ?? botLook ?? stored("look") ?? runtime?.defaultLook ?? "terminal"
        return looks.contains(want) ? want : (looks.first ?? "terminal")
    }

    /// The tokens to draw, only while the Runtime view is on.
    var tokens: RuntimeLookTokens? {
        view == "runtime" ? RuntimeLookTokens.of(runtime, look: look) : nil
    }

    var nextView: String { view == "runtime" ? "allternit" : "runtime" }
    var nextLook: String {
        guard looks.count > 1 else { return look }
        return look == "terminal" ? "desktop" : "terminal"
    }

    // MARK: Changes

    func cycleView() { set(view: nextView, look: look) }
    func cycleLook() { set(view: view, look: nextLook) }

    private func set(view: String, look: String) {
        guard let id = runtime?.id else { return }
        Haptics.selection()
        viewChoice = view
        lookChoice = look
        UserDefaults.standard.set(view, forKey: "runtimeLook.view.\(id)")
        UserDefaults.standard.set(look, forKey: "runtimeLook.look.\(id)")
        onSave?(view, look)
    }
}

/// The switch icons for a header capsule: View (Runtime · Allternit) and, while
/// the Runtime view is on and the runtime has two looks, Look (Terminal · Desktop).
struct SessionRuntimeSwitchIcons: View {
    @ObservedObject var model: SessionRuntimeLookModel
    var tint: Color = Color("TextPrimary")

    /// Number of icons this draws now (for capsule width math).
    var count: Int { model.hasLook ? (model.view == "runtime" && model.looks.count > 1 ? 2 : 1) : 0 }

    private static func name(_ view: String) -> String { view == "runtime" ? "Runtime" : "Allternit" }

    var body: some View {
        if model.hasLook {
            let next = model.nextView
            PhoneCapsuleIcon(systemName: next == "runtime" ? "terminal" : "bubble.left",
                             label: "Show as \(Self.name(next))", tint: tint) { model.cycleView() }
                .accessibilityValue(Self.name(model.view))
                .accessibilityIdentifier("runtimeViewButton")
            if model.view == "runtime", model.looks.count > 1 {
                let nextLook = model.nextLook
                PhoneCapsuleIcon(systemName: nextLook == "desktop" ? "macwindow" : "terminal",
                                 label: "Show as \(nextLook == "desktop" ? "Desktop" : "Terminal")", tint: tint) { model.cycleLook() }
                    .accessibilityValue(model.look == "desktop" ? "Desktop" : "Terminal")
                    .accessibilityIdentifier("runtimeLookButton")
            }
        }
    }
}

/// What the chat's transcript draws while the Runtime view is on.
struct RuntimeScreenInfo {
    let runtime: RuntimeEntry
    let tokens: RuntimeLookTokens
    func background(_ scheme: ColorScheme) -> Color {
        Color(hex: scheme == .dark ? tokens.dark.bg : tokens.light.bg)
    }
}

private struct RuntimeScreenKey: EnvironmentKey { static let defaultValue: RuntimeScreenInfo? = nil }

extension EnvironmentValues {
    /// Set by `SessionRuntimeLook` while the Runtime view is on. `ChatContentView`
    /// draws the runtime's screen in place of its transcript and keeps its own
    /// composer (the same one the Allternit view uses) pinned under it.
    var runtimeScreen: RuntimeScreenInfo? {
        get { self[RuntimeScreenKey.self] }
        set { self[RuntimeScreenKey.self] = newValue }
    }
}

/// Hosts the chat. While the Runtime view is on, the chat's transcript is drawn
/// as the runtime's screen (via `\.runtimeScreen`) and the chat's own composer
/// stays at the bottom, sending into the same session. The chat stays mounted.
struct SessionRuntimeLook<Content: View>: View {
    @ObservedObject var model: SessionRuntimeLookModel
    @ObservedObject var viewModel: ChatViewModel
    /// Off (e.g. Code's own terminal look): the chat alone.
    var enabled: Bool = true
    @ViewBuilder var content: () -> Content

    var body: some View {
        let info: RuntimeScreenInfo? = {
            guard enabled, let runtime = model.runtime, let tokens = model.tokens else { return nil }
            return RuntimeScreenInfo(runtime: runtime, tokens: tokens)
        }()
        content().environment(\.runtimeScreen, info)
    }
}

// MARK: - One background for the header and the runtime screen

private struct PhoneHeaderFillKey: EnvironmentKey { static let defaultValue: Color? = nil }

extension EnvironmentValues {
    /// Set while a runtime's screen fills the page: the phone header paints this
    /// colour instead of the app's, so the header and the page are one surface
    /// (no line, no colour step between them).
    var phoneHeaderFill: Color? {
        get { self[PhoneHeaderFillKey.self] }
        set { self[PhoneHeaderFillKey.self] = newValue }
    }
}

extension SessionRuntimeLookModel {
    /// The runtime screen's page colour, or nil while the Allternit view is on.
    func pageFill(_ scheme: ColorScheme) -> Color? {
        tokens.map { Color(hex: scheme == .dark ? $0.dark.bg : $0.light.bg) }
    }
}

/// The runtime screen's page colour while the Runtime view is on, else `fallback`.
struct RuntimeLookFill<Fallback: View>: View {
    @ObservedObject var model: SessionRuntimeLookModel
    var enabled: Bool = true
    @ViewBuilder var fallback: () -> Fallback
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if enabled, let fill = model.pageFill(scheme) { fill } else { fallback() }
    }
}

/// Gives the phone header the runtime screen's page colour while it shows.
struct RuntimeHeaderFill: ViewModifier {
    @ObservedObject var model: SessionRuntimeLookModel
    var enabled: Bool = true
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content.environment(\.phoneHeaderFill, enabled ? model.pageFill(scheme) : nil)
    }
}
