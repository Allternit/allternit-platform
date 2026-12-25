import SwiftUI

// MARK: - One screen's look

/// The sections of one screen's own look, inside every third tab (web ScreenLook.tsx): the app's
/// wallpaper or its own, then its glass and logo in a closed fold.
struct CustomizeScreenLook: View {
    /// `scope` is where the look is saved.
    let screen: LookScreen
    @ObservedObject var session: CustomizeSession

    @ObservedObject private var store = LookStore.shared
    @ObservedObject private var bots = BotLookStore.shared
    @ObservedObject private var hub = AgentHubStore.shared
    /// Looking is not choosing: with Look off, "Its own" only opens the choices.
    @State private var browsing = false
    @State private var foldOpen = false
    @State private var logo = false

    /// Whether the wallpaper this screen shows is its own: its entry, the bot's, then the old device setting.
    private func hasOwnWallpaper(_ scope: LookScope, _ bot: AgentRecord?) -> Bool {
        let saved = store.doc.screen(scope)?["wallpaper"]?.jObject
        if let saved, !saved.isEmpty { return true }
        if let variant = bot.flatMap({ bots.stage(for: $0) })?.variant, StageBackdrops.isVariant(variant) { return true }
        if saved != nil { return false }
        let old = store.oldLook(scope)
        return old.color != nil || old.variant.map { StageBackdrops.isVariant($0) } ?? false
    }

    /// Back to what every screen has.
    static func reset(_ screen: LookScreen, _ session: CustomizeSession) {
        guard let scope = screen.scope else { return }
        session.undo = nil
        if scope.isBot, let bot = AgentHubStore.shared.agent(withId: String(scope.raw.dropFirst("bot:".count))) {
            session.saver.reset(bot)
        } else {
            LookStore.shared.resetScreen(scope)
        }
    }

    var body: some View {
        if let scope = screen.scope {
            let editor = LookEditor.reading(screen, colors: screen.colors, saver: session.saver) { session.offer($0) }
            let saved = hasOwnWallpaper(scope, editor.bot)
            let own = browsing || saved
            Section {
                LookSegments(label: "Wallpaper", value: own, options: [(false, "Same as the app"), (true, "Its own")]) { choose($0, editor, scope) }
                if !editor.showing {
                    if store.doc.all["on"]?.jBool == true {
                        HStack(spacing: 10) {
                            Text("Look is off on this screen.")
                                .foregroundColor(Color("TextSecondary"))
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Button("Turn on") { turn(true, scope) }.buttonStyle(.bordered)
                        }
                        .frame(minHeight: 44)
                    } else if own {
                        Text("Pick anything to turn Look on here.")
                            .font(.footnote)
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
            } header: {
                CustomizeHeader("Wallpaper")
            }
            .onChange(of: saved) { _, now in if now { browsing = false } }
            if own { LookWallpaperSections(editor: editor).id(scope.raw) }
            CustomizeFold(title: "Glass and logo for this screen", note: editor.showing ? "On" : "Off", open: $foldOpen) {
                Toggle("Look on this screen", isOn: Binding(get: { editor.showing }, set: { turn($0, scope) }))
                LookSegments(label: "Glass or logo", value: logo, options: [(false, "Glass"), (true, "Logo")]) { logo = $0 }
            }
            if foldOpen {
                if logo { LookLogoSections(editor: editor) } else { LookGlassSections(editor: editor) }
            }
            CustomizeLookStatus(saver: session.saver)
        }
    }

    private func turn(_ on: Bool, _ scope: LookScope) {
        session.undo = nil
        store.setScreenOn(scope, on)
    }

    private func choose(_ own: Bool, _ editor: LookEditor, _ scope: LookScope) {
        browsing = own && !editor.showing
        guard own else {
            session.undo = nil
            if let bot = editor.bot { session.saver.reset(bot, onlyWallpaper: true) }
            store.setScreen(scope, .followWallpaper)
            // With Look off everywhere else, following the others means off here too.
            if store.doc.all["on"]?.jBool != true { store.setScreenOn(scope, false) }
            return
        }
        // It starts as a copy of what shows, so a later change for every screen leaves it alone.
        guard editor.showing else { return }
        if let photo = editor.photo { editor.pickPhoto(photo.id) } else { editor.pickDrawn(editor.look.wallpaper.variant) }
    }
}

// MARK: - Home, Code, groups and other screens

struct CustomizeScreenTab: View {
    @ObservedObject var session: CustomizeSession
    let screen: LookScreen

    @ObservedObject private var store = LookStore.shared
    /// Applied when typing is finished, so the first letter does not turn Look on.
    @State private var draft: String?
    @FocusState private var typing: Bool

    private var isHome: Bool { screen.scope == LookScreen.home.scope }
    private var greeting: String { Look(json: store.doc.all).greeting }

    var body: some View {
        List {
            Group {
                CustomizeScreenLook(screen: screen, session: session)
                if isHome {
                    Section {
                        TextField("Changes with the day", text: Binding(
                            get: { draft ?? greeting },
                            set: { if $0 != (draft ?? greeting) { draft = String($0.prefix(LookLimits.greeting)) } }
                        ))
                        .frame(minHeight: 44)
                        .focused($typing)
                        .submitLabel(.done)
                        .onSubmit { applyGreeting() }
                        .onChange(of: typing) { _, now in if !now { applyGreeting() } }
                        .accessibilityLabel("Greeting")
                    } header: {
                        CustomizeHeader("Greeting")
                    } footer: {
                        Text("Leave it empty and it changes with the day.")
                    }
                }
            }
            .customizeRows()
        }
        .customizeList()
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
            session.reset = {
                CustomizeScreenLook.reset(screen, session)
                guard isHome else { return }
                draft = nil
                store.setAll(.greeting(""))
            }
        }
        .onDisappear { applyGreeting() }
    }

    private func applyGreeting() {
        guard let next = draft else { return }
        draft = nil
        guard next != greeting else { return }
        let on = store.doc.all["on"]?.jBool == true || store.resolved(screen.scope, surface: screen.surface).show
        // Clearing it never turns anything on.
        guard !next.isEmpty, !on else { return store.setAll(.greeting(next)) }
        session.offer(LookUndo(key: "all", restore: store.snapshot(nil), bot: nil, stage: nil))
        var change = LookPatch.greeting(next)
        change.json["on"] = .bool(true)
        store.setAll(change)
    }
}

// MARK: - ACI

/// ACI home's widgets and dock (web AciTab.tsx). ACI is always solid on iPhone, so it has no wallpaper here.
struct CustomizeAciTab: View {
    @ObservedObject var session: CustomizeSession
    @ObservedObject private var store = ACIHomeStore.shared

    private static func name(_ widget: String) -> String {
        switch widget {
        case "computers": return "Computers"
        case "needs-you": return "Needs you"
        case "usage": return "Usage"
        case "next-task": return "Next task"
        default: return widget.capitalized
        }
    }

    var body: some View {
        List {
            Group {
                Section {
                    ForEach(ACIHomeStore.widgetIds, id: \.self) { id in
                        Toggle(Self.name(id), isOn: Binding(get: { store.showsWidget(id) },
                                                            set: { if $0 != store.showsWidget(id) { store.toggleWidget(id) } }))
                    }
                } header: {
                    CustomizeHeader("On ACI home")
                } footer: {
                    Text("The iPhone shows the first two that are on.")
                }
                Section {
                    ForEach(store.visible.filter(ShellIA.aciViewIds.contains), id: \.self) { id in
                        Toggle(isOn: Binding(get: { store.dock.contains(id) },
                                             set: { if $0 != store.dock.contains(id) { store.toggleDock(id) } })) {
                            HStack(spacing: 12) {
                                ACIViewIcon(id: id).frame(width: 24)
                                Text(ACIViewMeta.label(id)).foregroundColor(Color("TextPrimary"))
                            }
                        }
                        .accessibilityLabel("\(ACIViewMeta.label(id)) in the dock")
                    }
                } header: {
                    CustomizeHeader("Dock")
                } footer: {
                    Text("The dock follows the order of your ACI tabs.")
                }
            }
            .customizeRows()
        }
        .customizeList()
        .onAppear { session.reset = { ACIHomeStore.shared.resetHome() } }
    }
}
