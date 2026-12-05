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

/// Where each ACI view opens on iOS (ShellIA.aciViewTargets). Meetings and
/// Phones are sheets: the caller presents them.
enum ACIViewRoute {
    enum Sheet: String, Identifiable {
        case meetings, phones
        var id: String { rawValue }
    }

    @MainActor
    static func open(_ id: String, store: AppModeStore) -> Sheet? {
        switch id {
        case "meetings": return .meetings
        case "phones": return .phones
        case "browser":
            ACINavStore.shared.open(.agent)
            store.selectBarItem(.aci)
        case "computers", "files": PhonePagesButton.go(.computers, store: store)
        case "projects": PhonePagesButton.go(.projects, store: store)
        case "artifacts": PhonePagesButton.go(.artifacts, store: store)
        case "automation": PhonePagesButton.go(.automation, store: store)
        case "catalog": PhonePagesButton.go(.catalog, store: store)
        case "extensions": PhonePagesButton.go(.extensions, store: store)
        case "teach": PhonePagesButton.go(.teach, store: store)
        case "freeweights": store.selectBarItem(.models)
        default: break
        }
        return nil
    }

    /// The ACI screen on show for a view, to light its drawer row.
    @MainActor
    static func isOnScreen(_ id: String, store: AppModeStore, nav: ACINavStore) -> Bool {
        switch id {
        case "browser": return store.activeTab == .aci && nav.tab == .agent
        case "computers": return store.activeTab == .aci && nav.tab == .computers
        case "extensions": return store.activeTab == .aci && nav.tab == .extensions
        case "projects": return store.activeTab == .projects
        case "artifacts": return store.activeTab == .artifacts
        case "automation": return store.activeTab == .automation
        case "catalog": return store.activeTab == .customize
        case "freeweights": return store.activeTab == .models
        default: return false
        }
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
        case "files": return "Open one in Computers"
        case "teach": return "Record a site in Desktop"
        case "phones": return "Calls and texts"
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
    @State private var editing = false
    @State private var orbOpen = false
    @State private var orbLineId = UUID()


    private var items: [OverviewCardItem] {
        store.visible.map { id in
            let art = ACIViewPreview.hasArt(id)
            return OverviewCardItem(
                id: id,
                title: ACIViewMeta.label(id),
                tone: id == "computers" && live.computers.hasOffline ? .waiting : .idle,
                // List rows and art cards: the live line. Text cards: the blurb, the live line under it.
                preview: art || store.layout == .list ? ACIViewLine.of(id, live: live) : ACIViewMeta.blurb(id),
                footer: art || store.layout == .list ? nil : ACIViewLine.of(id, live: live),
                big: store.isBig(id),
                hasArt: art
            )
        }
    }

    /// The window's top safe-area inset: the page runs edge to edge, so the
    /// docking title's layer starts at the status bar and the header row sits under it.
    private var windowSafeTop: CGFloat {
        (UIApplication.shared.connectedScenes.first as? UIWindowScene)?.keyWindow?.safeAreaInsets.top ?? 0
    }

    var body: some View {
        // No NavigationStack here: the live previews bring their own, and a stack
        // nested in another merges its toolbar into the outer bar.
        // The status line is drawn in the content (ACIHomeStatusLine), not as the
        // title's `description`: that Text stayed on its first value after the
        // docking title's preference cycle (AttributeGraph) on this page.
        DockingTitleScrollView(title: "ACI",
                               chrome: .overlay(barCenter: windowSafeTop + PhoneHeaderMetrics.barHeight / 2,
                                                leading: CodeGlassRoundButton.dockLeading),
                               options: DockPageOptions(showsBackdrop: true)) {
            VStack(alignment: .leading, spacing: 16) {
                // Where the title's description sat: right under the title room.
                ACIHomeStatusLine()
                    .padding(.top, -4)
                    .padding(.bottom, -2)
                if !store.widgets.isEmpty {
                    ACIHomeWidgets(onOpenComputers: { onOpenView("computers") },
                                   onOpenInbox: onOpenInbox,
                                   onOpenAutomation: { onOpenView("automation") })
                        .padding(.horizontal, 2)
                }
                if items.isEmpty {
                    Text("Every view is hidden. Use ✎ Edit to show them again.")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 32)
                } else {
                    OverviewCards(items: items, layout: store.layout) { item in
                        Image(systemName: ACIViewMeta.symbol(item.id))
                            .font(.system(size: store.layout == .list ? 17 : 14))
                            .foregroundColor(Color("TextSecondary"))
                            .frame(width: 24)
                    } art: { item, size in
                        ACIViewCardArt(id: item.id, keyLine: ACIViewLine.of(item.id, live: live), size: size,
                                       large: item.big || store.layout == .deck)
                    } onOpen: { item in
                        Haptics.light()
                        onOpenView(item.id)
                    }
                    // OverviewCards brings its own 16 pt sides; the page adds 14.
                    .padding(.horizontal, -14)
                }
                // Room under the last card for the floating orb and address bar.
                Color.clear.frame(height: 72)
            }
            .padding(.top, 4)
        }
        .safeAreaInset(edge: .top, spacing: 0) { Color.clear.frame(height: PhoneHeaderMetrics.barHeight + 4) }
        .dockTrailingReserve(PhoneHeaderMetrics.capsuleWidth(icons: 2) + 12)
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
        .accessibilityIdentifier("aciHome")
    }

    /// ☰ and the capsule [List·Grid·Deck, ✎ Edit]. No bar fill: the docked
    /// title is drawn behind this row.
    private var header: some View {
        HStack(spacing: 8) {
            PhoneMenuButton(round: true, onOpen: onMenu)
            Spacer(minLength: 0)
            PhoneHeaderCapsule {
                OverviewLayoutSwitch(value: Binding(get: { store.layout }, set: { store.setLayout($0) }))
                    .frame(width: PhoneHeaderMetrics.capsuleIcon)
                PhoneCapsuleIcon(systemName: "pencil", label: "Edit ACI home") { editing = true }
                    .accessibilityIdentifier("aciHomeEdit")
            }
        }
        .padding(.horizontal, 12)
        .frame(height: PhoneHeaderMetrics.barHeight)
    }

    /// The app's own bottom bar: the mode orb (bottom left) and an address bar
    /// that opens the browser. No shortcut dock.
    private var bottomBar: some View {
        HStack(spacing: 8) {
            ShellModeOrb(onOpenChange: { open in withAnimation(.easeOut(duration: 0.16)) { orbOpen = open } })
                .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midY } action: {
                    ShellOrbLineTracker.shared.report(orbLineId, centerY: $0)
                }
            if !orbOpen {
                Button {
                    Haptics.light()
                    onOpenView("browser")
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "magnifyingglass")
                            .font(.system(size: 15))
                        Text("Search or enter URL")
                            .font(.system(size: 15))
                            .lineLimit(1)
                        Spacer(minLength: 0)
                    }
                    .foregroundColor(Color("TextTertiary"))
                    .padding(.horizontal, 14)
                    .frame(height: ModeHubSpec.orbSize)
                    .background(Capsule().fill(Color("BgPanel")))
                    .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                    .shadow(color: .black.opacity(0.08), radius: 9, y: 4)
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .transition(.opacity)
                .accessibilityLabel("Search or enter URL")
                .accessibilityHint("Opens the browser")
                .accessibilityIdentifier("aciHomeAddress")
            }
        }
        .padding(.horizontal, ShellOrbLineMetrics.horizontal)
        .padding(.bottom, ShellOrbLineMetrics.bottom)
        .onDisappear { ShellOrbLineTracker.shared.report(orbLineId, centerY: nil) }
    }
}

/// The grey line under the ACI title: "2 of 3 computers online · 17 need you
/// · 12 views". It observes the live data itself (the widgets' source), so it
/// moves off "Checking your computers…" as soon as the console answers.
struct ACIHomeStatusLine: View {
    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var inbox = InboxStore.shared

    static func text(computers: String, needsYou: Int, views: Int) -> String {
        var parts = [computers]
        if needsYou > 0 { parts.append("\(needsYou) need\(needsYou == 1 ? "s" : "") you") }
        parts.append("\(views) view\(views == 1 ? "" : "s")")
        return parts.joined(separator: " · ")
    }

    var body: some View {
        Text(Self.text(computers: live.computersPhrase, needsYou: inbox.items.count, views: store.visible.count))
            .font(.system(size: 12.5))
            .foregroundStyle(Color("TextSecondary"))
            .lineSpacing(3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("aciHomeStatusLine")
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

    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var inbox = InboxStore.shared

    var body: some View {
        let comp = store.showsWidget("computers")
        let needs = store.showsWidget("needs-you")
        let next = store.showsWidget("next-task")
        HStack(alignment: .top, spacing: 12) {
            if comp { computersTile.frame(maxWidth: .infinity, maxHeight: .infinity) }
            if needs || next {
                VStack(spacing: 12) {
                    if needs { needsTile.frame(maxHeight: .infinity) }
                    if next { nextTile.frame(maxHeight: .infinity) }
                }
                .frame(maxWidth: .infinity)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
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
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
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
                    onOpen(id)
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: ACIViewMeta.symbol(id))
                            .font(.system(size: 15))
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
    }

    private func lit(_ id: String) -> Bool { ACIViewRoute.isOnScreen(id, store: modeStore, nav: nav) }

    private func bigCard(_ id: String) -> some View {
        Button {
            Haptics.light()
            onOpen(id)
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                Image(systemName: ACIViewMeta.symbol(id))
                    .font(.system(size: 16))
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
