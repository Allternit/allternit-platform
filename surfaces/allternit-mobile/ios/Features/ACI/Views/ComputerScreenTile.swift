import SwiftUI
import UIKit

/// One computer as a screen (Shell IA D2-9a, same as the web `ComputerScreenTile`, PR #1691).
/// Online computers show a real still from `GET /computers/:id/screenshot`, refreshed slowly
/// (30 s) and only while the tile is on screen and the app is active. No still: the wallpaper
/// plus the status line (paired and SSH computers answer 409, so the tile stops asking).
/// Stopped: a Start button that uses the existing start call, then the in-tile boot (D2-12d,
/// same as web D2-12c and Android D2-12e): `ComputerBootView` inside the tile. `bootSlot` can
/// still replace it.
struct ComputerScreenTile: View {
    typealias Computer = ACIComputersClient.ConsoleComputer

    static let refreshSeconds: UInt64 = 30

    let computer: Computer
    var onOpen: (Computer) -> Void = { _ in }
    /// Start finished: the list should be read again.
    var onStarted: () -> Void = {}
    /// Replaces the boot view while a stopped computer starts. nil = `ComputerBootView`.
    var bootSlot: ((Computer) -> AnyView)? = nil

    private enum StillState: Equatable { case idle, loading, ready, none(String), error(String) }

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.isViewPreview) private var isViewPreview
    @State private var visible = false
    @State private var still: StillState = .idle
    @State private var image: UIImage? = nil
    @State private var starting = false
    @State private var boot = ComputerBootState()
    @State private var bootTask: Task<Void, Never>? = nil

    /// Running or ready. The console's status words: running / online / ready.
    static func isRunning(_ c: Computer) -> Bool {
        ["running", "online", "ready"].contains(c.status.lowercased())
    }

    private var running: Bool { Self.isRunning(computer) }
    private var stopped: Bool { computer.status.lowercased() == "stopped" }
    private var failed: Bool { ["error", "offline"].contains(computer.status.lowercased()) }
    /// Paired computers are seen live over the mesh (the route answers 409); saved SSH servers have no screen.
    private var eligible: Bool { running && computer.kind != "paired" && !isViewPreview }
    private var watching: Bool { eligible && visible && scenePhase == .active }
    /// A stopped saved SSH server has no Allternit runtime to start.
    private var canStart: Bool { stopped && !ACISavedServers.isSaved(computer) }

    private var statusWord: String {
        switch computer.status.lowercased() {
        case "running", "online", "ready": return "Online"
        case "asleep": return "Asleep"
        case "stopped": return "Stopped"
        case "starting", "creating": return "Starting"
        case "error": return "Error"
        case "offline": return "Offline"
        default: return computer.status.capitalized
        }
    }

    private var line: String {
        guard running else { return statusWord }
        switch still {
        case .none(let message): return message
        case .error: return "Couldn't load the picture"
        default: return statusWord
        }
    }

    private var detail: String {
        [computer.os, computer.address ?? computer.provider].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private var dot: Color {
        if running { return Theme.statusSuccess }
        if failed { return Theme.statusError }
        return Color("TextTertiary")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            screen
            HStack(spacing: 6) {
                Circle().fill(dot).frame(width: 6, height: 6)
                Text(computer.name)
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            Text(detail.isEmpty ? line : "\(line) · \(detail)")
                .font(.system(size: 12))
                .foregroundColor(Color("TextTertiary"))
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .onAppear { visible = true }
        .onDisappear { visible = false; bootTask?.cancel(); bootTask = nil; if starting { starting = false } }
        .task(id: watching) { await refreshLoop() }
        .onChange(of: eligible) { _, now in
            if !now { image = nil; still = .idle }
        }
    }

    private var screen: some View {
        ZStack {
            LinearGradient(colors: [PolishTokens.neutralFill, PolishTokens.neutralFill.opacity(0.55)],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFill()
                    .accessibilityLabel("\(computer.name) screen")
            }
            if running, still == .loading || still == .idle, image == nil {
                ProgressView()
                    .accessibilityLabel("Loading the screen")
            }
            if !running { overlay }
        }
        .aspectRatio(16.0 / 10.0, contentMode: .fit)
        .frame(maxWidth: .infinity)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .onTapGesture {
            guard running else { return }
            Haptics.light()
            onOpen(computer)
        }
        .accessibilityAddTraits(running ? .isButton : [])
        .accessibilityLabel(running ? "Open \(computer.name)" : "\(computer.name), \(statusWord)")
    }

    @ViewBuilder
    private var overlay: some View {
        ZStack {
            Color.black.opacity(0.55)
            VStack(spacing: 8) {
                if canStart {
                    if starting || boot.failure != nil {
                        if let bootSlot { bootSlot(computer) } else {
                            ComputerBootView(state: boot, onRetry: { start() })
                        }
                    } else {
                        Button {
                            Haptics.light()
                            start()
                        } label: {
                            Text("Start")
                                .font(.system(size: 14, weight: .medium))
                                .foregroundColor(.black)
                                .padding(.horizontal, 18)
                                .frame(minHeight: 44)
                                .background(Capsule().fill(Color.white))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Start \(computer.name)")
                    }
                } else if failed {
                    HStack(spacing: 6) {
                        Image(systemName: "exclamationmark.triangle.fill")
                        Text(statusWord)
                    }
                    .font(.system(size: 13)).foregroundColor(.white)
                } else {
                    Text(stopped ? statusWord : "\(statusWord)…")
                        .font(.system(size: 13)).foregroundColor(.white)
                }
            }
        }
    }

    private func start() {
        bootTask?.cancel()
        starting = true
        boot = ComputerBootState()
        let id = computer.id
        bootTask = Task {
            let result = await ComputerBoot.run(id: id) { boot = $0 }
            if Task.isCancelled { return }
            starting = false
            switch result {
            case .running:
                boot = ComputerBootState()
                onStarted()
            case .failed(let message):
                boot = ComputerBootState(phase: "Starting", lines: boot.lines, failure: message)
            case .cancelled:
                break
            }
        }
    }

    /// Asks for a still now, then every 30 s, only while `watching` (the task restarts when it flips).
    private func refreshLoop() async {
        guard watching else { return }
        if image == nil { still = .loading }
        while !Task.isCancelled {
            switch await ACIAgentClient().computerStill(computerId: computer.id, runtimeId: nil) {
            case .image(let data):
                if Task.isCancelled { return }
                if let ui = UIImage(data: data) { image = ui; still = .ready }
                else if image == nil { still = .error("Couldn't read the picture") }
            case .none(let message):
                if Task.isCancelled { return }
                image = nil
                still = .none(message)
                return // nothing to refresh
            case .failed(let message):
                if Task.isCancelled { return }
                if image == nil { still = .error(message) }
            }
            try? await Task.sleep(nanoseconds: Self.refreshSeconds * 1_000_000_000)
        }
    }
}

/// Grid and Deck of `ComputerScreenTile`, plus the dashed "Add a computer" tile (opens the
/// existing Add a computer sheet through `onAdd`). Real data only: the console list plus the
/// saved SSH servers, the same rows List shows.
struct ACIComputerScreens: View {
    let layout: OverviewLayout
    /// Bump to re-read (the Add sheet saved a host).
    var reloadKey: Int = 0
    var readsSavedServers: Bool = true
    /// Search text and Status filter from the pane header.
    var filter: (ACIComputersClient.ConsoleComputer) -> Bool = { _ in true }
    var isFiltering: Bool = false
    var onAdd: () -> Void

    private enum Phase { case loading, ready([ACIComputersClient.ConsoleComputer]), unavailable, failed(String) }
    @State private var phase: Phase = .loading
    @State private var attempt = 0
    @State private var saved: [ACIComputersClient.ConsoleComputer] = []
    @State private var selected: ACIComputersClient.ConsoleComputer? = nil

    private var deck: Bool { layout == .deck }

    var body: some View {
        content
            .padding(.top, 8)
            .task(id: "\(attempt)-\(reloadKey)") { await load() }
            .task(id: "\(attempt)-\(reloadKey)-\(readsSavedServers)") {
                guard readsSavedServers else { return }
                saved = await SSHConnectionsClient().savedServers().map(ACISavedServers.row)
            }
            .sheet(item: $selected) { ACIConsoleDetailView(computer: $0) }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .loading:
            VStack(spacing: 14) {
                ForEach(0..<(deck ? 2 : 3), id: \.self) { _ in
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(PolishTokens.neutralFill)
                        .aspectRatio(16.0 / 10.0, contentMode: .fit)
                        .frame(maxWidth: deck ? 460 : .infinity)
                }
            }
            .frame(maxWidth: .infinity)
            .accessibilityLabel("Loading computers")
        case .unavailable:
            note("Computers console isn't available on your account yet.")
        case .failed(let message):
            VStack(spacing: 8) {
                note(message)
                ACIPillButton(title: "Try again") { attempt += 1 }
            }
        case .ready(let cloud):
            let rows = ACISavedServers.merge(cloud: cloud, saved: saved)
            let shown = rows.filter(filter)
            if rows.isEmpty {
                VStack(spacing: 14) {
                    FriendlyStateView(title: "No computers yet. Add one and it shows its screen here.", art: .connectScene, size: .panel)
                    addTile
                }
            } else if shown.isEmpty && isFiltering {
                note("No matching computers")
            } else if deck {
                VStack(spacing: 20) {
                    ForEach(shown) { row in tile(row).frame(maxWidth: 460) }
                    addTile
                }
                .frame(maxWidth: .infinity)
            } else {
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 12, alignment: .top), GridItem(.flexible(), spacing: 12, alignment: .top)],
                          spacing: 16) {
                    ForEach(shown) { row in tile(row) }
                    addTile
                }
            }
        }
    }

    private func tile(_ row: ACIComputersClient.ConsoleComputer) -> some View {
        ComputerScreenTile(computer: row, onOpen: { selected = $0 }, onStarted: { attempt += 1 })
    }

    private var addTile: some View {
        Button {
            Haptics.light()
            onAdd()
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "plus").font(.system(size: 13, weight: .medium))
                Text("Add a computer").font(.system(size: 14))
            }
            .foregroundColor(Color("TextSecondary"))
            .frame(maxWidth: deck ? 460 : .infinity)
            .aspectRatio(16.0 / 10.0, contentMode: .fit)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
            )
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Add a computer")
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity).padding(.vertical, 24)
    }

    private func load() async {
        if case .ready = phase, reloadKey > 0 || attempt > 0 {} else { phase = .loading }
        do {
            phase = .ready(try await ACIComputersClient.shared.listConsole())
        } catch ACIComputersClient.Failure.notAvailable {
            phase = .unavailable
        } catch {
            phase = .failed((error as? LocalizedError)?.errorDescription ?? "Couldn't load computers. Try again.")
        }
    }
}

// MARK: In-tile boot (D2-12d)

/// What the boot view shows: the phase word and up to three real event lines, or a failure.
struct ComputerBootState: Equatable {
    var phase = "Starting"
    var lines: [String] = []
    var failure: String? = nil
}

/// Start, then follow the computer: every 3 s read its event history (limit 8) and its status,
/// done when it is running, failed on an error status or after 180 s. Same as web
/// `useComputerBoot` (D2-12c) and Android `ComputersApi.boot` (D2-12e).
enum ComputerBoot {
    static let pollSeconds: UInt64 = 3
    static let timeoutSeconds: TimeInterval = 180
    static let eventLimit = 8
    static let linesShown = 3
    static let timeoutText = "This is taking longer than expected. Try again."
    static let failedText = "This computer couldn\u{2019}t start. Try again."

    enum Result: Equatable { case running, failed(String), cancelled }

    private struct EventsEnvelope: Decodable { let events: [ACILossy<EventRow>]? }
    private struct EventRow: Decodable {
        struct Data: Decodable { let message: String?; let summary: String?; let title: String? }
        let message: String?, summary: String?, title: String?
        let data: Data?
        /// Readable text of the line, or nil when it carries none.
        var text: String? {
            [message, summary, title, data?.message, data?.summary, data?.title]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
        }
    }

    /// `GET computers/:id/events?limit=N`, newest last. An error is the same as "nothing yet" while the guest boots.
    static func events(id: String) async -> [String]? {
        let path = "computers/\(BotModeClient.escape(id))/events?limit=\(eventLimit)"
        if let env: EventsEnvelope = try? await APIClient.shared.get(path: path) {
            return (env.events ?? []).compactMap { $0.value?.text }
        }
        if let rows: [ACILossy<EventRow>] = try? await APIClient.shared.get(path: path) {
            return rows.compactMap { $0.value?.text }
        }
        return nil
    }

    static func run(id: String, update: @MainActor @escaping (ComputerBootState) -> Void) async -> Result {
        var state = ComputerBootState()
        await update(state)
        do {
            try await BotModeClient.shared.startComputer(id: id)
        } catch {
            if Task.isCancelled { return .cancelled }
            return .failed(FriendlyErrorMessage.from(error.localizedDescription))
        }
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while !Task.isCancelled {
            if let lines = await events(id: id) {
                state.lines = lines
                await update(state)
            }
            let status = (try? await ACIComputersClient.shared.listConsole())?
                .first { $0.id == id }?.status.lowercased() ?? ""
            if Task.isCancelled { return .cancelled }
            if ["running", "online", "ready"].contains(status) {
                state.phase = "Running"
                await update(state)
                return .running
            }
            if ["error", "failed"].contains(status) { return .failed(failedText) }
            if Date() > deadline { return .failed(timeoutText) }
            try? await Task.sleep(nanoseconds: pollSeconds * 1_000_000_000)
        }
        return .cancelled
    }
}

/// White ink: it sits on the dark scrim over the tile. The A:// mark, the real phase, up to three
/// real event lines (none = only the phase), or the failure with Retry.
struct ComputerBootView: View {
    let state: ComputerBootState
    var onRetry: () -> Void
    @ReducedMotion private var reduceMotion

    var body: some View {
        VStack(spacing: 8) {
            AProtocolMark(height: 14).foregroundColor(.white)
            if let failure = state.failure {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill").accessibilityHidden(true)
                    Text(failure)
                }
                .font(.system(size: 12.5)).foregroundColor(.white)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 10)
                Button {
                    Haptics.light()
                    onRetry()
                } label: {
                    Text("Retry")
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundColor(.black)
                        .padding(.horizontal, 16)
                        .frame(minHeight: 44)
                        .background(Capsule().fill(Color.white))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Retry starting")
            } else {
                HStack(spacing: 6) {
                    if state.phase != "Running" && !reduceMotion { ProgressView().tint(.white).controlSize(.small) }
                    Text(state.phase).font(.system(size: 12.5, weight: .medium))
                }
                .foregroundColor(.white)
                .accessibilityElement(children: .combine)
                ForEach(Array(state.lines.suffix(ComputerBoot.linesShown).enumerated()), id: \.offset) { _, line in
                    Text(line)
                        .font(.system(size: 11))
                        .foregroundColor(Color.white.opacity(0.7))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .padding(.horizontal, 10)
                }
            }
        }
        .frame(maxWidth: .infinity)
    }
}
