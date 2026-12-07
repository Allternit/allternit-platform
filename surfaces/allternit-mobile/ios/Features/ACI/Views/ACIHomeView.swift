import SwiftUI

// Shell IA 2026-12-04 (I5; DECISIONS "ACI = More", "ACI home cards = live
// view previews"): ACI home, the default screen of ACI. Header: ☰, the
// dot-word ACI title that docks on scroll with the status line under it, and
// [List·Grid·Deck, ✎ Edit] (no +; Computers has its own). Then the console
// widgets (Computers online, Needs you, Next task) and every view in the
// user's order, drawn by the app's own OverviewCards (Big spans both Grid
// columns). Bottom: the floating mode orb and an address bar that opens the
// browser. Web reference: allternit-ai src/views/aci/AciHomeView.tsx.

// MARK: - Opening a view

/// Where each ACI view opens on iOS (ShellIA.aciViewTargets). One table (`dest`)
/// feeds both `open` and `isOnScreen`, so a view's drawer row lights exactly
/// while you are on it. Meetings, Phones and Files are sheets that ACI home and
/// the drawer list present themselves (`ACIViewSheetHost`), so the sheet on
/// show is known and its row stays lit.
enum ACIViewRoute {
    /// Kept for ACITabView's own sheet; ACI home now presents sheets itself.
    enum Sheet: String, Identifiable {
        case meetings, phones
        var id: String { rawValue }
    }

    /// A view that opens as a sheet over whatever is on screen.
    enum LocalSheet: String, Identifiable {
        case files, meetings, phones
        var id: String { rawValue }
    }

    enum Dest {
        case aci(ACITab)
        case page(PhonePage)
        case models
        case sheet(LocalSheet)
        case mode(ShellMode)
    }

    /// id -> destination. The one table.
    static func dest(_ id: String) -> Dest? {
        switch id {
        case "browser": return .aci(.agent)
        case "computers": return .aci(.computers)
        case "extensions": return .aci(.extensions)
        case "projects": return .page(.projects)
        case "artifacts": return .page(.artifacts)
        case "automation": return .page(.automation)
        case "catalog": return .page(.catalog)
        case "teach": return .page(.teach)
        case "freeweights": return .models
        case "files": return .sheet(.files)
        case "meetings": return .sheet(.meetings)
        case "phones": return .sheet(.phones)
        default:
            if let mode = ACIViewMeta.mode(id) { return .mode(mode) }
            return nil
        }
    }

    /// The sheet a view opens as, if it is one.
    static func localSheet(for id: String) -> LocalSheet? {
        if case .sheet(let sheet)? = dest(id) { return sheet }
        return nil
    }

    @MainActor
    @discardableResult
    static func open(_ id: String, store: AppModeStore) -> Sheet? {
        switch dest(id) {
        case .aci(let tab):
            ACINavStore.shared.open(tab)
            store.selectBarItem(.aci)
        case .page(let page): PhonePagesButton.go(page, store: store)
        case .models: store.selectBarItem(.models)
        case .mode(let mode):
            if mode == .bots { store.openBotsRail() } else { store.setShellMode(mode) }
        case .sheet(let sheet):
            // Presented by the caller's ACIViewSheetHost; ACITabView's own sheet covers the old two.
            switch sheet {
            case .meetings: return .meetings
            case .phones: return .phones
            case .files: return nil
            }
        case nil: break
        }
        return nil
    }

    /// The screen on show for a view, to light its drawer row.
    @MainActor
    static func isOnScreen(_ id: String, store: AppModeStore, nav: ACINavStore) -> Bool {
        switch dest(id) {
        case .aci(let tab): return store.activeTab == .aci && nav.tab == tab && !nav.isTeachOpen
        case .page(.teach): return nav.isTeachOpen
        case .page(.projects): return store.activeTab == .projects
        case .page(.artifacts): return store.activeTab == .artifacts
        case .page(.automation): return store.activeTab == .automation
        case .page(.catalog): return store.activeTab == .customize
        case .page: return false
        case .models: return store.activeTab == .models
        case .sheet(let sheet): return ACIViewSheetTracker.shared.shown == sheet
        case .mode(let mode): return store.shellMode == mode
        case nil: return false
        }
    }
}

/// Which view sheet is on show now (Files, Meetings, Phones), for the drawer highlight.
@MainActor
final class ACIViewSheetTracker: ObservableObject {
    static let shared = ACIViewSheetTracker()
    @Published var shown: ACIViewRoute.LocalSheet?
}

/// Presents the sheet views of ACI (Files, Meetings, Phones) from ACI home and
/// the ACI drawer list, and tells the tracker which one is up.
private struct ACIViewSheetHost: ViewModifier {
    @Binding var sheet: ACIViewRoute.LocalSheet?
    @EnvironmentObject private var modeStore: AppModeStore

    func body(content: Content) -> some View {
        content.sheet(item: $sheet) { which in
            Group {
                switch which {
                case .files:
                    // Files across every computer: sharing, devices and audit (per-computer
                    // browsing lives in each computer's Files tab under Computers).
                    NavigationStack {
                        FilesDashboardView()
                            .navigationTitle("Files")
                            .navigationBarTitleDisplayMode(.inline)
                            .toolbar {
                                ToolbarItem(placement: .confirmationAction) {
                                    Button("Done") { sheet = nil }
                                }
                            }
                    }
                case .meetings:
                    MeetingsView()
                case .phones:
                    PhonesSheet { botId in
                        sheet = nil
                        BotModeStore.shared.pendingOpenPhoneBotId = botId
                        modeStore.openBotsRail()
                    }
                }
            }
            .onAppear { ACIViewSheetTracker.shared.shown = which }
            .onDisappear { if ACIViewSheetTracker.shared.shown == which { ACIViewSheetTracker.shared.shown = nil } }
        }
    }
}

private extension View {
    func aciViewSheets(_ sheet: Binding<ACIViewRoute.LocalSheet?>) -> some View {
        modifier(ACIViewSheetHost(sheet: sheet))
    }
}

// MARK: - Live lines

/// One live line per view: the front layer's key line, a List row's status
/// line and the drawer's Big cards (web aciKeyLine / AciRailViews).
@MainActor
enum ACIViewLine {
    static func of(_ id: String, live: ACIHomeLive) -> String {
        switch id {
        case "browser":
            let n = ACIShortcutsStore.shared.items.count
            return n == 0 ? "Start page" : "Start page · \(n) shortcut\(n == 1 ? "" : "s")"
        case "computers":
            switch live.computers {
            case .loading: return "Loading…"
            case .signedOut: return "Sign in to see them"
            case .unavailable: return "Unavailable"
            case .ready(let rows):
                if rows.isEmpty { return "No computers yet" }
                return "\(rows.filter(ACIHomeLive.isOnline).count) of \(rows.count) online"
            }
        case "automation":
            switch live.tasks {
            case .loading: return "Loading…"
            case .failed(let signedOut): return signedOut ? "Sign in to see tasks" : "Couldn’t load tasks"
            case .ready(let tasks):
                guard let next = tasks.first else { return "Nothing scheduled" }
                return "Next: \(ACIHomeLive.formatRunTime(next.at))"
            }
        case "projects":
            let store = ProjectStore.shared
            if store.projects.isEmpty { return store.isLoading ? "Loading…" : "No projects yet" }
            return "\(store.projects.count) project\(store.projects.count == 1 ? "" : "s")"
        case "artifacts":
            let store = ArtifactLibraryStore.shared
            let n = store.counts?.total ?? store.artifacts.count
            return n == 0 ? "Nothing made yet" : "\(n) artifact\(n == 1 ? "" : "s")"
        case "catalog": return "Skills · apps · connectors"
        case "freeweights": return "Open models"
        case "extensions":
            let n = ACIExtensionsStore.shared.extensions.filter(\.enabled).count
            return n == 0 ? "None on" : "\(n) on"
        case "meetings":
            let store = MeetingsStore.shared
            if !store.live.isEmpty { return "Live now" }
            if !store.upcoming.isEmpty { return "\(store.upcoming.count) upcoming" }
            if case .disabled = store.phase { return "Off for your account" }
            return store.phase == .loaded ? "No meetings yet" : "Your bots join meetings"
        case "files": return "Sharing, devices and audit"
        case "teach": return "Record a site in Desktop"
        case "phones": return "Calls and texts"
        case "mode.home": return "Chats and projects"
        case "mode.bots": return "Your bots"
        case "mode.code": return "Code sessions"
        default: return ""
        }
    }
}

// MARK: - ACI home

struct ACIHomeView: View {
    var onMenu: () -> Void
    /// Opens a view (ACIViewRoute; the caller presents Meetings and Phones).
    var onOpenView: (String) -> Void
    var onOpenInbox: () -> Void

    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var inbox = InboxStore.shared
    // Key lines read these stores; observing them redraws the cards when they load.
    @ObservedObject private var projects = ProjectStore.shared
    @ObservedObject private var artifacts = ArtifactLibraryStore.shared
    @ObservedObject private var meetings = MeetingsStore.shared
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var editing = false
    @State private var viewSheet: ACIViewRoute.LocalSheet?
    @State private var orbOpen = false
    @State private var orbLineId = UUID()


    var body: some View {
        // No NavigationStack here: the live previews bring their own, and a stack
        // nested in another merges its toolbar into the outer bar.
        DockingTitleScrollView(title: "ACI",
                               description: ACIHomeStatusLine.text(computers: live.computersPhrase,
                                                                   needsYou: inbox.items.count,
                                                                   views: store.visible.count),
                               // The page runs edge to edge: the title's layer starts at the status
                               // bar and the header row sits right under it.
                               chrome: .overlayBelowStatusBar(barOffset: PhoneHeaderMetrics.barHeight / 2,
                                                              leading: CodeGlassRoundButton.dockLeading),
                               options: DockPageOptions(showsBackdrop: true)) {
            VStack(alignment: .leading, spacing: 16) {
                if !store.homeWidgets.isEmpty {
                    ACIHomeWidgets(onOpenComputers: { openView("computers") },
                                   onOpenInbox: onOpenInbox,
                                   onOpenAutomation: { openView("automation") })
                        .padding(.horizontal, 2)
                }
                if store.visible.isEmpty {
                    Text("Every view is hidden. Use ✎ Edit to show them again.")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 32)
                } else {
                    ACIHomeIconGrid(onOpen: openView)
                }
                // Room under the last card for the floating orb and address bar.
                Color.clear.frame(height: 72)
            }
            .padding(.top, 4)
        }
        .safeAreaInset(edge: .top, spacing: 0) { Color.clear.frame(height: PhoneHeaderMetrics.barHeight + 4) }
        .dockTrailingReserve(PhoneHeaderMetrics.capsuleWidth(icons: 1) + 12)
        .background {
            // The ACI browser view's own background (Eoj 12-04): page colour and its dot grid.
            ZStack {
                Color("BgPrimary")
                ACIDotGrid()
            }
            .ignoresSafeArea()
        }
        .overlay(alignment: .top) { header }
        .overlay(alignment: .bottom) { bottomBar }
        .task { await live.refresh() }
        .sheet(isPresented: $editing) {
            ACIHomeEditSheet()
                .presentationDetents([.large])
        }
        .aciViewSheets($viewSheet)
        .accessibilityIdentifier("aciHome")
    }

    /// Sheet views open here (so the one on show is known); the rest go to the caller.
    private func openView(_ id: String) {
        if let sheet = ACIViewRoute.localSheet(for: id) { viewSheet = sheet } else { onOpenView(id) }
    }

    /// ☰ and the capsule [List·Grid·Deck, ✎ Edit]. No bar fill: the docked
    /// title is drawn behind this row.
    private var header: some View {
        HStack(spacing: 8) {
            PhoneMenuButton(round: true, onOpen: onMenu)
            Spacer(minLength: 0)
            PhoneHeaderCapsule {
                PhoneCapsuleIcon(systemName: "pencil", label: "Edit ACI home") { editing = true }
                    .accessibilityIdentifier("aciHomeEdit")
            }
        }
        .padding(.horizontal, 12)
        .frame(height: PhoneHeaderMetrics.barHeight)
    }

    /// The app's own bottom bar: the mode orb (bottom left) and the glass dock of
    /// pinned views beside it (the browser is pinned by default).
    private var bottomBar: some View {
        HStack(spacing: 8) {
            ShellModeOrb(onOpenChange: { open in withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { orbOpen = open } })
                .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midY } action: {
                    ShellOrbLineTracker.shared.report(orbLineId, centerY: $0)
                }
            if !orbOpen {
                ACIHomeDock(onOpen: openView)
                    .transition(.opacity)
            }
        }
        .padding(.horizontal, ShellOrbLineMetrics.horizontal)
        .padding(.bottom, ShellOrbLineMetrics.bottom)
        .onDisappear { ShellOrbLineTracker.shared.report(orbLineId, centerY: nil) }
    }
}

/// The grey line under the ACI title (the docking title's `description`):
/// "2 of 3 computers online · 17 need you · 12 views". ACIHomeView observes
/// the live data, so the line moves off "Checking your computers…" as soon
/// as the console answers.
enum ACIHomeStatusLine {
    static func text(computers: String, needsYou: Int, views: Int) -> String {
        var parts = [computers]
        if needsYou > 0 { parts.append("\(needsYou) need\(needsYou == 1 ? "s" : "") you") }
        parts.append("\(views) view\(views == 1 ? "" : "s")")
        return parts.joined(separator: " · ")
    }
}

private extension ACIHomeLive.Computers {
    var hasOffline: Bool {
        if case .ready(let rows) = self { return rows.contains { !ACIHomeLive.isOnline($0) } }
        return false
    }
}

// MARK: - Widgets

/// The console widgets (web AciWidgets): Computers x/y online with a dot per
/// computer, Needs you count + top item, Next task.
struct ACIHomeWidgets: View {
    var onOpenComputers: () -> Void
    var onOpenInbox: () -> Void
    var onOpenAutomation: () -> Void
    @State private var showUsage = false

    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var inbox = InboxStore.shared

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ForEach(store.homeWidgets, id: \.self) { id in
                Group {
                    switch id {
                    case "computers": computersTile
                    case "needs-you": needsTile
                    case "usage": usageTile
                    default: nextTile
                    }
                }
                .aspectRatio(1, contentMode: .fit)
                .frame(maxWidth: .infinity)
            }
            // One widget on: keep it a 2x2 square, not a full-width bar.
            if store.homeWidgets.count == 1 { Color.clear.frame(maxWidth: .infinity) }
        }
        .sheet(isPresented: $showUsage) {
            NavigationStack {
                List {
                    UsageHybridSheetContent()
                        .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 4, trailing: 16))
                        .listRowBackground(Color.clear)
                }
                .navigationTitle("Usage")
                .navigationBarTitleDisplayMode(.inline)
            }
            .presentationDetents([.medium, .large])
        }
        .task(id: store.homeWidgets.contains("usage")) {
            if store.homeWidgets.contains("usage") { await live.refreshUsage() }
        }
    }

    private var computersTile: some View {
        tile(label: "Computers", action: onOpenComputers) {
            switch live.computers {
            case .loading:
                pulse(width: 70, height: 30)
                pulse(width: 110, height: 10)
            case .ready(let rows):
                let online = rows.filter(ACIHomeLive.isOnline).count
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text("\(online)").font(.system(size: 28).monospacedDigit()).foregroundColor(Color("TextPrimary"))
                    Text("/\(rows.count)").font(.system(size: 15).monospacedDigit()).foregroundColor(Color("TextSecondary"))
                    Text("ONLINE").font(.system(size: 10, design: .monospaced)).tracking(0.8).foregroundColor(Color("TextTertiary"))
                }
                if rows.isEmpty {
                    sub("No computers yet. Add one in Computers.", lines: 3)
                } else {
                    // One dot per computer, online first.
                    let sorted = rows.sorted { ACIHomeLive.isOnline($0) && !ACIHomeLive.isOnline($1) }
                    HStack(spacing: 5) {
                        ForEach(sorted.prefix(10)) { c in
                            Circle()
                                .fill(ACIHomeLive.isOnline(c) ? Theme.statusSuccess : Color("BorderStrong"))
                                .frame(width: 8, height: 8)
                        }
                    }
                    .padding(.top, 4)
                    .accessibilityHidden(true)
                    if let first = sorted.first {
                        sub("\(first.name) · \(ACIHomeLive.isOnline(first) ? "Online" : first.status.capitalized)", lines: 2)
                            .padding(.top, 2)
                    }
                }
            case .signedOut:
                sub("Sign in to see your computers.", lines: 3)
            case .unavailable(let message):
                sub(message, lines: 3)
            }
        }
    }

    private var needsTile: some View {
        tile(label: "Needs you", action: onOpenInbox) {
            if !live.inboxSettled && !inbox.hasLoaded {
                pulse(width: 36, height: 26)
            } else if !inbox.isAvailable {
                sub("Not on this runtime yet.", lines: 2)
            } else {
                Text("\(inbox.items.count)").font(.system(size: 28).monospacedDigit()).foregroundColor(Color("TextPrimary"))
                sub(inbox.items.first?.summary ?? "Nothing needs you", lines: 1)
            }
        }
    }

    /// Usage: 7 bars = requests per day; headline = week cost, or the request
    /// count when the week cost is 0 (web UsageHybridCard rows).
    private var usageTile: some View {
        tile(label: "Usage", action: { showUsage = true }) {
            switch live.usage {
            case .loading:
                pulse(width: 70, height: 26)
                pulse(width: 110, height: 24)
            case .ready(let week):
                let showCost = week.costUsd > 0
                Text(showCost ? week.costUsd.formatted(.currency(code: "USD")) : "\(week.requests)")
                    .font(.system(size: 28).monospacedDigit())
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                if week.requests == 0 {
                    sub("No requests in the last 7 days.", lines: 2)
                } else {
                    sub(showCost ? "Last 7 days" : "request\(week.requests == 1 ? "" : "s") in 7 days", lines: 1)
                    let peak = max(week.days.map(\.requests).max() ?? 1, 1)
                    HStack(alignment: .bottom, spacing: 4) {
                        ForEach(week.days) { day in
                            RoundedRectangle(cornerRadius: 2, style: .continuous)
                                .fill(day.requests > 0 ? Color("TextSecondary") : Color("FillNeutral"))
                                .frame(maxWidth: .infinity)
                                .frame(height: max(3, 34 * CGFloat(day.requests) / CGFloat(peak)))
                        }
                    }
                    .frame(height: 34, alignment: .bottom)
                    .padding(.top, 4)
                    .accessibilityHidden(true)
                }
            case .signedOut:
                sub("Sign in to see your usage.", lines: 3)
            case .unavailable(let message):
                sub(message, lines: 3)
            }
        }
    }

    private var nextTile: some View {
        tile(label: "Next task", action: onOpenAutomation) {
            switch live.tasks {
            case .loading:
                pulse(width: 60, height: 26)
            case .ready(let tasks):
                if let next = tasks.first {
                    Text(ACIHomeLive.formatRunTime(next.at))
                        .font(.system(size: 22).monospacedDigit())
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                    sub(next.name, lines: 1)
                } else {
                    sub("No tasks scheduled", lines: 1)
                }
            case .failed(let signedOut):
                sub(signedOut ? "Sign in to see your tasks." : "Couldn’t load tasks.", lines: 2)
            }
        }
    }

    private func tile<Content: View>(label: String, action: @escaping () -> Void, @ViewBuilder content: () -> Content) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            VStack(alignment: .leading, spacing: 4) {
                Text(label.uppercased())
                    .font(.system(size: 10, design: .monospaced))
                    .tracking(0.8)
                    .foregroundColor(Color("TextTertiary"))
                content()
                Spacer(minLength: 0)
            }
            .padding(16)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .glassSurface(cornerRadius: 22)
            .contentShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
    }

    private func sub(_ text: String, lines: Int) -> some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundColor(Color("TextSecondary"))
            .lineLimit(lines)
            .multilineTextAlignment(.leading)
    }

    private func pulse(width: CGFloat, height: CGFloat) -> some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous)
            .fill(Color("FillNeutral"))
            .frame(width: width, height: height)
            .padding(.top, 4)
            .accessibilityLabel("Loading")
    }
}

// MARK: - ACI drawer list

/// The ACI drawer's list (web AciRailViews): "Views ⋯", the Big views as cards
/// on top (two per row), then every other view in the user's order, the one
/// on screen lit. ⋯ opens the same edit sheet as ACI home, on the same store.
/// One List row, so the drawer's List keeps its own rows around it.
struct ACIDrawerViewList: View {
    var onOpen: (String) -> Void
    var onEdit: () -> Void

    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var nav = ACINavStore.shared
    @ObservedObject private var sheetTracker = ACIViewSheetTracker.shared
    @State private var viewSheet: ACIViewRoute.LocalSheet?

    /// Sheet views open here; modes switch here; the rest go to the drawer's own opener.
    private func open(_ id: String) {
        if let sheet = ACIViewRoute.localSheet(for: id) {
            viewSheet = sheet
        } else if ACIViewMeta.mode(id) != nil {
            ACIViewRoute.open(id, store: modeStore)
            onOpen(id)
        } else {
            onOpen(id)
        }
    }

    var body: some View {
        let bigIds = store.visibleBig
        let rest = store.visible.filter { !bigIds.contains($0) }
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 0) {
                Text("Views")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextTertiary"))
                Spacer(minLength: 0)
                Button {
                    Haptics.light()
                    onEdit()
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(Color("TextTertiary"))
                        .frame(width: 44, height: 32)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Edit views")
                .accessibilityHint("Hide, show, mark Big and reorder ACI views")
                .accessibilityIdentifier("aciDrawerEditViews")
            }
            .padding(.leading, 12)
            .padding(.top, 10)

            // Big views: cards, two to a row.
            ForEach(Array(stride(from: 0, to: bigIds.count, by: 2)), id: \.self) { i in
                HStack(spacing: 8) {
                    bigCard(bigIds[i])
                    if i + 1 < bigIds.count { bigCard(bigIds[i + 1]) } else { Color.clear.frame(maxWidth: .infinity) }
                }
                .padding(.bottom, 4)
            }

            ForEach(rest, id: \.self) { id in
                Button {
                    Haptics.light()
                    open(id)
                } label: {
                    HStack(spacing: 10) {
                        ACIViewIcon(id: id)
                            .frame(width: 24)
                        Text(ACIViewMeta.label(id))
                            .font(.system(size: 16))
                            .lineLimit(1)
                        Spacer(minLength: 0)
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .fill(lit(id) ? Color("FillNeutral") : Color.clear)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(DrawerRowPressStyle())
                .accessibilityAddTraits(lit(id) ? .isSelected : [])
                .accessibilityIdentifier("aciDrawerView\(id)")
            }
        }
        // The Big cards' live lines: load once if ACI home has not yet.
        .task { if live.computers == .loading { await live.refresh() } }
        .aciViewSheets($viewSheet)
    }

    private func lit(_ id: String) -> Bool { ACIViewRoute.isOnScreen(id, store: modeStore, nav: nav) }

    private func bigCard(_ id: String) -> some View {
        Button {
            Haptics.light()
            open(id)
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                if ACIViewMeta.mode(id) != nil {
                    ACIModeCardHero(id: id)
                } else {
                    ACICardPreview(id: id)
                }
                ACIViewIcon(id: id, size: 16)
                    .foregroundColor(Color("TextPrimary"))
                Text(ACIViewMeta.label(id))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(ACIViewLine.of(id, live: live))
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(lit(id) ? Color("FillNeutral") : Color("BgPanel"))
            )
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(lit(id) ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("aciDrawerBig\(id)")
    }
}

/// The Big card's picture for a mode item: the mode has no preview video, so its glyph on a still.
struct ACIModeCardHero: View {
    let id: String

    var body: some View {
        Color("FillNeutral")
            .aspectRatio(ACICardPreviewAsset.aspect, contentMode: .fit)
            .overlay {
                if let mode = ACIViewMeta.mode(id) {
                    ModeGlyphView(kind: mode.glyph, size: 56, weight: .light)
                        .foregroundColor(Color("TextPrimary"))
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .accessibilityHidden(true)
    }
}
