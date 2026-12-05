import SwiftUI
import UIKit

/// One computer as a screen (Shell IA D2-9a, same as the web `ComputerScreenTile`, PR #1691).
/// Online computers show a real still from `GET /computers/:id/screenshot`, refreshed slowly
/// (30 s) and only while the tile is on screen and the app is active. No still: the wallpaper
/// plus the status line (paired and SSH computers answer 409, so the tile stops asking).
/// Stopped: a Start button that uses the existing start call; `bootSlot` is where step 12c
/// puts the boot view (the default is "Starting…").
struct ComputerScreenTile: View {
    typealias Computer = ACIComputersClient.ConsoleComputer

    static let refreshSeconds: UInt64 = 30

    let computer: Computer
    var onOpen: (Computer) -> Void = { _ in }
    /// Start finished: the list should be read again.
    var onStarted: () -> Void = {}
    /// Boot view while a stopped computer starts (12c). nil = "Starting…".
    var bootSlot: ((Computer) -> AnyView)? = nil

    private enum StillState: Equatable { case idle, loading, ready, none(String), error(String) }

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.isViewPreview) private var isViewPreview
    @State private var visible = false
    @State private var still: StillState = .idle
    @State private var image: UIImage? = nil
    @State private var starting = false
    @State private var startError: String? = nil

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
        .onDisappear { visible = false }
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
                    if starting {
                        if let bootSlot { bootSlot(computer) } else {
                            HStack(spacing: 6) { ProgressView().tint(.white); Text("Starting…") }
                                .font(.system(size: 13)).foregroundColor(.white)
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
                if let startError {
                    Text(startError)
                        .font(.system(size: 12))
                        .foregroundColor(Color.white.opacity(0.85))
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 10)
                }
            }
        }
    }

    private func start() {
        starting = true
        startError = nil
        let id = computer.id
        Task {
            do {
                try await BotModeClient.shared.startComputer(id: id)
                starting = false
                onStarted()
            } catch {
                starting = false
                startError = FriendlyErrorMessage.from(error.localizedDescription)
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
