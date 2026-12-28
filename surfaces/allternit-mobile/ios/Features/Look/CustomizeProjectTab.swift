import SwiftUI

/// What the project tab edits. The page that opens it passes its own pad store.
struct CustomizeProject {
    let title: String
    /// The cover's mode label: chat, code, design or bot.
    let mode: String
    /// `AppearanceClient.projectKey`.
    let key: [String]
    let screen: LookScreen
    let pad: ProjectPadStore
    /// Opened away from its page (Settings), so the pad is read here.
    var readsPad = false

    /// The project behind Settings; `rest` is its look id without `project:`.
    @MainActor
    static func open(_ rest: String, screen: LookScreen) -> CustomizeProject? {
        guard let cut = rest.firstIndex(of: ":") else { return nil }
        let mode = String(rest[..<cut])
        let id = String(rest[rest.index(after: cut)...])
        let shown = mode == "cowork" ? "chat" : mode
        let rows = ProjectsLibraryStore.shared.projects(from: ProjectStore.shared.projects)
        guard let row = rows.first(where: { $0.mode.rawValue == shown && $0.nativeId == id }) else { return nil }
        let pad = ProjectPadStore(scope: ProjectPadStore.scope(mode: mode, id: id), mode: PadMode.of(mode),
                                  legacyLookScopes: mode == "cowork" ? ["project:chat:\(id)"] : [])
        return CustomizeProject(title: row.title, mode: shown, key: AppearanceClient.projectKey(mode: mode, id: id),
                                screen: screen, pad: pad, readsPad: true)
    }
}

extension Notification.Name {
    /// A project's cover changed in Customize; read it with `ProjectCoverModel.cover(in:for:)`.
    static let projectCoverChanged = Notification.Name("com.allternit.projectCoverChanged")
}

extension View {
    /// The project's Customize sheet; the page's folder follows the cover while it is edited.
    func projectCustomize(isPresented: Binding<Bool>, project: CustomizeProject, cover: Binding<Appearance?>) -> some View {
        sheet(isPresented: isPresented) { CustomizePanel(target: .project(project), tab: .this) }
            .onReceive(NotificationCenter.default.publisher(for: .projectCoverChanged)) { note in
                if let next = ProjectCoverModel.cover(in: note, for: project.key) { cover.wrappedValue = next }
            }
    }
}

/// The project's saved cover. A change shows at once and is saved shortly after, one save at a time,
/// onto the newest saved cover. One that fails is taken back, and says so.
@MainActor
final class ProjectCoverModel: ObservableObject {
    enum Phase: Equatable { case loading, ready, failed(String) }

    @Published private(set) var phase = Phase.loading
    @Published private(set) var shown = ProjectCoverModel.plain
    @Published private(set) var error: String?

    /// What a project with nothing saved shows.
    static let plain: Appearance = {
        var next = Appearance()
        next.cover = .classic
        return next.withCoverSync()
    }()

    private let key: [String]
    private let client: AppearanceClient
    private var saved: Appearance?
    /// Not saved yet, oldest first.
    private var edits: [(Appearance) -> Appearance] = []
    private var timer: Task<Void, Never>?
    private var sending = false

    init(key: [String], client: AppearanceClient = AppearanceClient(client: .shared)) {
        self.key = key
        self.client = client
    }

    static func cover(in note: Notification, for key: [String]) -> Appearance? {
        guard note.userInfo?["key"] as? String == AppearanceClient.keyString(key) else { return nil }
        return note.userInfo?["appearance"] as? Appearance
    }

    /// Nothing can be changed before the saved cover is read, so it is never written over unseen.
    func load() async {
        guard phase != .ready else { return }
        phase = .loading
        do {
            saved = try await client.savedAppearance(key: key)
            shown = saved ?? Self.plain
            phase = .ready
        } catch APIError.httpError(let status, _) where status == 503 {
            phase = .failed("Connect a computer to change this cover.")
        } catch APIError.httpError(let status, _) where status == 404 {
            phase = .failed("Update your computer to change covers.")
        } catch {
            phase = .failed("The saved cover could not be read.")
        }
    }

    func change(_ edit: @escaping (Appearance) -> Appearance) {
        guard phase == .ready else { return }
        error = nil
        edits.append(edit)
        shown = edit(shown)
        announce()
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            self?.flush()
        }
    }

    func flush() {
        timer?.cancel()
        timer = nil
        guard !edits.isEmpty, !sending else { return }
        // Not the timer's task: a newer change cancels that one.
        Task { await send() }
    }

    private func send() async {
        guard !sending else { return }
        sending = true
        defer { sending = false }
        while !edits.isEmpty {
            let count = edits.count
            do {
                let newest = try await client.savedAppearance(key: key) ?? Self.plain
                let next = edits.prefix(count).reduce(newest) { cover, edit in edit(cover) }
                try await client.save(key: key, appearance: next)
                saved = next.withCoverSync()
            } catch {
                self.error = Self.message(error) + " The cover is back to how it was."
                Haptics.error()
            }
            edits.removeFirst(count)
            shown = edits.reduce(saved ?? Self.plain) { cover, edit in edit(cover) }
            announce()
        }
    }

    private static func message(_ error: Error) -> String {
        if case APIError.httpError(let status, _) = error {
            if status == 503 { return "No computer is connected, so that did not save." }
            if status == 404 { return "Your computer needs an update to save covers." }
        }
        return "That did not save."
    }

    private func announce() {
        NotificationCenter.default.post(name: .projectCoverChanged, object: nil,
                                        userInfo: ["key": AppearanceClient.keyString(key), "appearance": shown])
    }
}

/// One project (web ProjectTab.tsx): its cover, its dashboard and its wallpaper.
struct CustomizeProjectTab: View {
    let project: CustomizeProject
    @ObservedObject var session: CustomizeSession

    private enum Part: Hashable { case cover, dashboard, wallpaper }

    @StateObject private var cover: ProjectCoverModel
    @ObservedObject private var auth = AuthManager.shared
    @State private var part = Part.cover
    /// The template that waits for a yes.
    @State private var pending: PendingPad?

    init(project: CustomizeProject, session: CustomizeSession) {
        self.project = project
        _session = ObservedObject(wrappedValue: session)
        _cover = StateObject(wrappedValue: ProjectCoverModel(key: project.key))
    }

    private var signedIn: Bool { auth.isSignedIn || auth.isSkippingAuth }

    var body: some View {
        List {
            Group {
                Section {
                    LookSegments(label: "Project settings", value: part,
                                 options: [(Part.cover, "Cover"), (.dashboard, "Dashboard"), (.wallpaper, "Wallpaper")]) { part = $0 }
                    if !signedIn { Text("Sign in to change this project.").foregroundColor(Color("TextSecondary")) }
                }
                Group {
                    switch part {
                    case .cover: CustomizeCoverSections(title: project.title, mode: project.mode, model: cover)
                    case .dashboard: CustomizeDashboardSections(store: project.pad, pending: $pending)
                    case .wallpaper: CustomizeScreenLook(screen: project.screen, session: session)
                    }
                }
                .disabled(!signedIn)
            }
            .customizeRows()
        }
        .customizeList()
        .scrollDismissesKeyboard(.interactively)
        .task(id: signedIn) {
            if signedIn { await cover.load() }
        }
        .onAppear {
            session.reset = { reset() }
            if project.readsPad { project.pad.load() }
        }
        .onDisappear {
            cover.flush()
            Task { await project.pad.flush() }
        }
        .confirmationDialog(pending?.title ?? "", isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
                            titleVisibility: .visible, presenting: pending) { next in
            Button("Replace tiles") { project.pad.save(next.change) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("This replaces the tiles. Your notes, links and checklist stay.")
        }
    }

    private func reset() {
        guard signedIn else { return }
        switch part {
        case .cover:
            cover.change { _ in ProjectCoverModel.plain }
        case .dashboard:
            let templates = PadTemplatesStore.shared
            let start = templates.loaded ? templates.defaultTemplate(for: project.pad.mode) : nil
            let plain = ProjectPad.defaultPad(mode: project.pad.mode, template: start)
            pending = PendingPad(title: "Back to the first dashboard?") { pad in
                pad.layout = plain.layout
                pad.colors = plain.colors
                pad.hidden = plain.hidden
                pad.template = plain.template
                pad.tiles = plain.tiles
            }
        case .wallpaper:
            CustomizeScreenLook.reset(project.screen, session)
        }
    }
}

/// A dashboard change that replaces the tiles, held until the person says yes.
struct PendingPad {
    let title: String
    let change: (inout ProjectPad) -> Void
}

/// A colour well that only reports a colour the person picked.
struct CustomizeColourRow: View {
    let label: String
    let hex: String
    let set: (String) -> Void

    var body: some View {
        ColorPicker(label, selection: Binding(get: { Color(hex: hex) }, set: { next in
            let picked = BotAccentPalette.hex(next)
            // The well writes its starting colour back; that is no choice.
            if picked.lowercased() != hex.lowercased() { set(picked) }
        }), supportsOpacity: false)
        .frame(minHeight: 44)
    }
}
