import SwiftUI
import AllternitFilesKit
import ClerkKit
import ClerkKitUI

/// A computer's detail (design 4A): Desktop, Files and Inbox requests rows,
/// then its status. Files is a row that pushes the Files screens; there is
/// no new rail tab. Shown only for computers with the Files drive on; a
/// computer without it still opens straight to its desktop.
///
/// iPhone: one navigation stack. iPad (regular width): a sidebar with
/// Desktop, the computer's folders and Inbox requests, and the folder in
/// the detail column. Files can be dragged out of a folder and dropped into
/// one (from other apps on iPad).
struct ACIComputerDetailCover: View {
    let computerId: ComputerId
    let name: String
    var startScan = false

    @StateObject private var model: FilesComputerModel
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.dismiss) private var dismiss

    @State private var path = NavigationPath()
    @State private var detailPath = NavigationPath()
    @State private var sidebar: Sidebar?
    @State private var desktop: ComputerRecord?
    @State private var isResolvingDesktop = false
    @State private var isScreenPickerOpen = false
    @State private var isScannerOpen = false

    enum Sidebar: Hashable {
        case desktop
        case root(RootId)
        case requests
    }

    init(computerId: ComputerId, name: String, startScan: Bool = false) {
        self.computerId = computerId
        self.name = name
        self.startScan = startScan
        _model = StateObject(wrappedValue: FilesComputerModel(computerId: computerId, name: name))
    }

    private var device: RelayRuntimeDevice? { relay.devices.first { $0.id == computerId } }

    var body: some View {
        Group {
            if sizeClass == .regular { split } else { stack }
        }
        .tint(Color("TextPrimary"))
        .sheet(item: $model.wakePrompt) { prompt in FilesWakeSheet(model: model, prompt: prompt) }
        .sheet(isPresented: $isScreenPickerOpen) { ACIComputerScreenSheet() }
        .fullScreenCover(isPresented: $isScannerOpen) {
            FilesDocumentScanner { pdf in
                isScannerOpen = false
                if let pdf { Task { await model.saveScan(pdf) } }
            }
            .ignoresSafeArea()
        }
        .overlay(alignment: .bottom) {
            VStack(spacing: 8) {
                FilesTransferBar(model: model)
                ACIToast(message: noticeBinding)
            }
        }
        .task {
            await model.load()
            if startScan, FilesDocumentScanner.isSupported { isScannerOpen = true }
        }
    }

    private var noticeBinding: Binding<ACIToast.Message?> {
        Binding(get: { model.notice.map { ACIToast.Message(kind: .info, title: $0) } },
                set: { if $0 == nil { model.notice = nil } })
    }

    private var backButton: some View {
        Button { dismiss() } label: {
            HStack(spacing: 4) {
                Image(systemName: "chevron.left").font(.system(size: 15, weight: .bold))
                Text("Computers")
            }
        }
        .accessibilityLabel("Back to Computers")
    }

    // MARK: iPhone

    private var stack: some View {
        NavigationStack(path: $path) {
            List {
                Section {
                    Button { Task { await openDesktop() } } label: {
                        FilesRowLabel(systemImage: "display", title: "Desktop", subtitle: "View and control",
                                      trailing: AnyView(trailingChevron(busy: isResolvingDesktop)))
                    }
                    .buttonStyle(.plain)
                    NavigationLink(value: FilesRoute.roots) {
                        FilesRowLabel(systemImage: "folder", title: "Files", subtitle: filesLine)
                    }
                    if !model.pendingTasks.isEmpty {
                        NavigationLink(value: FilesRoute.requests) {
                            FilesRowLabel(systemImage: "checkmark.shield", title: "Inbox requests",
                                          subtitle: FilesRootsScreen.requestsLine(model.pendingTasks.count))
                        }
                    }
                }
                .listRowBackground(Color("FillNeutral"))
                Section("Status") {
                    LabeledContent("State", value: stateText)
                    LabeledContent("Last seen", value: lastSeenText)
                    if let wake = model.wakeSetting {
                        LabeledContent("Wake for Files", value: FilesFormat.wakeLabel(wake))
                    }
                }
                .listRowBackground(Color("FillNeutral"))
                controlSection
            }
            .filesListStyle()
            .navigationTitle(name)
            .toolbar { ToolbarItem(placement: .topBarLeading) { backButton } }
            .refreshable { await model.load() }
            .navigationDestination(for: FilesRoute.self) { route in destination(route) }
            .navigationDestination(for: ComputerRecord.self) { computer in ComputerDriveView(computer: computer) }
        }
    }

    // MARK: iPad

    private var split: some View {
        NavigationSplitView {
            List(selection: $sidebar) {
                Section {
                    Label("Desktop", systemImage: "display").tag(Sidebar.desktop)
                }
                Section("Files") {
                    ForEach(model.sortedRoots, id: \.id) { root in
                        Label(root.name, systemImage: FilesFormat.symbol(root.kind)).tag(Sidebar.root(root.id))
                            .onDrop(of: [.item], isTargeted: nil) { providers in
                                guard root.policy.write else { return false }
                                Task { await dropInto(root, providers) }
                                return true
                            }
                    }
                    if !model.pendingTasks.isEmpty {
                        Label("Inbox requests (\(model.pendingTasks.count))", systemImage: "checkmark.shield").tag(Sidebar.requests)
                    }
                }
                Section("Status") {
                    LabeledContent("State", value: stateText)
                    if let wake = model.wakeSetting { LabeledContent("Wake for Files", value: FilesFormat.wakeLabel(wake)) }
                }
                controlSection
            }
            .navigationTitle(name)
            .toolbar { ToolbarItem(placement: .topBarLeading) { backButton } }
            .refreshable { await model.load() }
        } detail: {
            NavigationStack(path: $detailPath) {
                detailRoot
                    .navigationDestination(for: FilesRoute.self) { route in destination(route) }
            }
        }
        .onChange(of: sidebar) { _, value in
            detailPath = NavigationPath()
            if value == .desktop, desktop == nil { Task { await resolveDesktop() } }
        }
        .onChange(of: model.roots) { _, roots in
            if sidebar == nil, let first = model.sortedRoots.first ?? roots.first { sidebar = .root(first.id) }
        }
    }

    @ViewBuilder
    private var detailRoot: some View {
        switch sidebar {
        case .desktop:
            if let desktop {
                ComputerDriveView(computer: desktop)
            } else if isResolvingDesktop {
                ProgressView()
            } else {
                FriendlyStateView(style: .empty, icon: "display", title: "Desktop isn't linked here",
                                  message: "Pick the computer's screen from the list.", actionTitle: "Choose a screen",
                                  action: { isScreenPickerOpen = true })
            }
        case .root(let id):
            if let root = model.root(id: id) {
                FilesFolderScreen(model: model, rootId: root.id, parentId: root.rootItemId, title: root.name)
                    .id(root.id)
            } else {
                FilesRootsScreen(model: model)
            }
        case .requests:
            FilesInboxRequestsView(model: model)
        case nil:
            FilesRootsScreen(model: model)
        }
    }

    // MARK: Shared

    /// Control (plan step C1): who is on it, Ask to control (the Ask sheet) and Wake.
    private var controlSection: some View {
        Section {
            ControlComputerControls(computerId: computerId, name: name, isOnline: device?.isOnline ?? !model.isAsleep)
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
        }
    }

    @ViewBuilder
    private func destination(_ route: FilesRoute) -> some View {
        switch route {
        case .roots: FilesRootsScreen(model: model)
        case .folder(let rootId, let parentId, let title):
            FilesFolderScreen(model: model, rootId: rootId, parentId: parentId, title: title)
        case .requests: FilesInboxRequestsView(model: model)
        }
    }

    private func trailingChevron(busy: Bool) -> some View {
        Group {
            if busy { ProgressView() } else {
                Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextTertiary"))
            }
        }
    }

    private var filesLine: String {
        let count = model.roots.count
        let folders = count == 1 ? "1 folder" : "\(count) folders"
        return count == 0 ? "Works while asleep" : "\(folders) · works while asleep"
    }

    private var stateText: String {
        if model.isAsleep { return "Asleep" }
        if let device { return device.isOnline ? "Online" : device.status.capitalized }
        return model.stateLine.isEmpty ? "Unknown" : model.stateLine
    }

    private var lastSeenText: String {
        guard let raw = device?.lastSeenAt, let date = ACIDates.parse(raw) else { return "Unknown" }
        return date.formatted(date: .abbreviated, time: .shortened)
    }

    private func dropInto(_ root: Root, _ providers: [NSItemProvider]) async {
        var urls: [URL] = []
        for provider in providers {
            if let url = await FilesComputerModel.copyToTemporary(provider) { urls.append(url) }
        }
        guard !urls.isEmpty else { return }
        await model.needingWake(.upload) { [model] in
            try await model.upload(urls, rootId: root.id, parentId: root.rootItemId)
            model.notice = urls.count == 1 ? "Saved to \(root.name)." : "\(urls.count) files saved to \(root.name)."
        }
    }

    /// The desktop viewer is keyed by the computers registry; find this
    /// runtime device's record there (same match as the Computers list).
    private func resolveDesktop() async {
        isResolvingDesktop = true
        defer { isResolvingDesktop = false }
        let computers = (try? await BotModeClient.shared.listComputers()) ?? []
        desktop = computers.first(where: { $0.id == computerId })
            ?? computers.first(where: { $0.name == name || ($0.host != nil && $0.host == device?.hostname) })
    }

    private func openDesktop() async {
        if desktop == nil { await resolveDesktop() }
        if let desktop { path.append(desktop) } else { isScreenPickerOpen = true }
    }
}

/// Opens what a Files shortcut asked for (Open Files on, Scan to): the
/// computer's detail, with the document camera when it was a scan.
struct FilesLaunchHost: ViewModifier {
    @ObservedObject private var files = FilesDrive.shared

    func body(content: Content) -> some View {
        content.fullScreenCover(item: $files.launch) { launch in
            ACIComputerDetailCover(computerId: launch.computerId, name: files.name(of: launch.computerId),
                                   startScan: { if case .scan = launch { return true } else { return false } }())
        }
    }
}

// MARK: - Browser computer

/// The Browser computer's detail: status, a plain terminal, and Reset disk.
/// The VM runs in a web view inside the app (see BrowserComputerWebView.swift),
/// so it needs iOS 27 or later; a capability probe decides before any boot.
/// Terminal: a monospaced text view fed by the pty stream plus an input field
/// (smaller than embedding the box page's own terminal, which the contract
/// does not define).
struct ACIBrowserComputerCover: View {
    @StateObject private var model = BrowserComputerModel()
    @Environment(\.dismiss) private var dismiss
    @State private var input = ""
    @State private var confirmReset = false

    var body: some View {
        NavigationStack {
            List {
                Section {
                    content
                }
                .listRowBackground(Color("FillNeutral"))
                if showsTerminal {
                    Section("Terminal") { terminal }
                        .listRowBackground(Color("FillNeutral"))
                }
                if showsReset {
                    Section {
                        Button(role: .destructive) { confirmReset = true } label: {
                            Text(model.isResetting ? "Resetting…" : "Reset disk")
                        }
                        .disabled(model.isResetting)
                    } footer: {
                        Text("Deletes everything on this computer's disk.")
                    }
                    .listRowBackground(Color("FillNeutral"))
                }
            }
            .filesListStyle()
            .navigationTitle("Browser computer")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button { model.stop(); dismiss() } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "chevron.left").font(.system(size: 15, weight: .bold))
                            Text("Computers")
                        }
                    }
                    .accessibilityLabel("Back to Computers")
                }
            }
            .background(
                BrowserComputerWebView(model: model)
                    .frame(width: 1, height: 1)
                    .opacity(0.01)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            )
            .confirmationDialog("Reset this computer's disk?", isPresented: $confirmReset, titleVisibility: .visible) {
                Button(holdTitle: "Reset disk", role: .destructive, irreversible: true) { Task { await model.resetDisk() } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Everything on its disk is deleted. This can't be undone.")
            }
        }
        .tint(Color("TextPrimary"))
        .task { await model.probe() }
    }

    private var showsTerminal: Bool { model.phase == .running && model.status.state == "ready" }
    private var showsReset: Bool {
        switch model.phase {
        case .idle, .running, .stopped, .failed: return true
        default: return false
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .probing:
            LabeledContent("State", value: "Checking this iPhone…")
        case .unsupported:
            Text(BrowserComputerModel.unsupportedLine)
                .font(.system(size: 15))
                .foregroundColor(Color("TextSecondary"))
        case .idle:
            LabeledContent("State", value: "Stopped")
            startButton("Start")
        case .starting:
            LabeledContent("State", value: "Starting…")
        case .stopped:
            Text(BrowserComputerModel.memoryLine)
                .font(.system(size: 15))
                .foregroundColor(Color("TextPrimary"))
            startButton("Start again")
        case .failed(let message):
            Text(message)
                .font(.system(size: 15))
                .foregroundColor(Theme.statusError)
            startButton("Try again")
        case .running:
            LabeledContent("State", value: Self.stateText(model.status))
            if let used = model.status.diskBytesUsed {
                LabeledContent("Disk used", value: ByteCountFormatter.string(fromByteCount: Int64(used), countStyle: .file))
            }
            if let message = model.status.errorMessage {
                Text(message).font(.system(size: 13)).foregroundColor(Theme.statusError)
            }
            Button("Stop") { model.stop() }
        }
    }

    private func startButton(_ title: String) -> some View {
        Button(title) { Task { await model.start() } }
            .disabled(model.isResetting)
    }

    private var terminal: some View {
        VStack(alignment: .leading, spacing: 8) {
            ScrollViewReader { proxy in
                ScrollView {
                    Text(model.output.isEmpty ? " " : model.output)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                    Color.clear.frame(height: 1).id("end")
                }
                .frame(height: 220)
                .onChange(of: model.output) { _, _ in proxy.scrollTo("end") }
            }
            HStack {
                TextField("Type a command", text: $input)
                    .font(.system(size: 14, design: .monospaced))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.send)
                    .onSubmit(sendLine)
                Button("Send", action: sendLine)
                    .disabled(input.isEmpty)
            }
        }
    }

    private func sendLine() {
        let line = input
        input = ""
        Task { await model.send(line) }
    }

    private static func stateText(_ s: BrowserComputerModel.Status) -> String {
        switch s.state {
        case "loading":
            if let p = s.progress, p.total > 0 { return "Downloading \(p.loaded * 100 / p.total)%" }
            return "Downloading…"
        case "booting": return "Starting…"
        case "ready": return "Running"
        case "resetting": return "Resetting…"
        case "error": return "Problem"
        default: return "Stopped"
        }
    }
}

// MARK: - Auth on open (Shell IA D2-13i)

/// What opening one computer asks before its detail (D2 decision 7: boot if
/// stopped, then auth, then the live detail). Same cases as web D2-13d
/// (ai `ComputerAuthCard.tsx`) and Android D2-13j (`AciConsoleDetail.kt`):
/// a cloud-routed computer whose session ended, a saved SSH server whose
/// host key changed, any other failure. This iPhone's own computers ask
/// nothing extra: the app lock (D2-13f) already covers the app.
enum ACIComputerOpenAuth: Equatable {
    /// Nothing to ask (or a check that could not tell).
    case clear
    /// One host read answered 401, or there is no cloud session at all.
    case sessionEnded
    case hostKeyChanged(connectionId: String, newFingerprint: String, oldFingerprint: String?)
    case failed(String)

    static let hostKeyFallback = SSHConnectAnswer.fallback["host_key_changed"]
        ?? "The host key is not the one seen last time, so Allternit did not sign in."

    /// Running (online, not still starting): only then is anything checked; a
    /// stopped or starting computer shows its own state first.
    static func isRunning(_ c: ACIComputersClient.ConsoleComputer) -> Bool {
        c.isOnline && !["starting", "creating", "booting"].contains(c.status.lowercased())
    }

    /// The saved SSH connection behind a "Your servers" row: its id or alias,
    /// else the one connection on its host (web `findSshConnectionId`).
    static func connectionId(for c: ACIComputersClient.ConsoleComputer, in connections: [SSHConnection]) -> String? {
        let ids = Set([c.id] + c.aliases)
        if let hit = connections.first(where: { ids.contains($0.id) }) { return hit.id }
        guard let address = c.address else { return nil }
        let onHost = connections.filter { $0.host == address }
        return onHost.count == 1 ? onHost[0].id : nil
    }

    /// A connect answer as what the screen must ask for (web `needOfConnect`).
    static func of(_ r: SSHConnectAnswer, connectionId: String) -> ACIComputerOpenAuth {
        if r.success { return .clear }
        if r.status == "host_key_changed", let seen = r.fingerprint {
            return .hostKeyChanged(connectionId: connectionId, newFingerprint: seen, oldFingerprint: r.expectedFingerprint)
        }
        return .failed(r.error ?? (r.status == "host_key_changed" ? hostKeyFallback : "The server did not connect."))
    }

    /// The open check. Saved SSH server: connect (no matching connection =
    /// nothing to ask). This iPhone's own desktop: nothing. Anything else:
    /// one GET host/snapshot; 401 or no session = session ended, any other
    /// answer = nothing to ask (the tabs show their own errors).
    @MainActor static func check(_ c: ACIComputersClient.ConsoleComputer) async -> ACIComputerOpenAuth {
        if ACISavedServers.isSaved(c) {
            let api = SSHConnectionsClient()
            guard let connections = try? await api.listConnections(),
                  let id = connectionId(for: c, in: connections) else { return .clear }
            return of(await api.connectAnswer(id: id), connectionId: id)
        }
        if c.kind == "desktop" { return .clear }
        return await cloudSessionEnded(computerId: c.id) ? .sessionEnded : .clear
    }

    /// Only the status matters here: ACIComputersClient folds a 401 into a
    /// plain server message, so this one read asks the cloud API directly.
    @MainActor private static func cloudSessionEnded(computerId: String) async -> Bool {
        let token: String?
        do {
            if let clerk = try await AuthManager.shared.getToken() { token = clerk } else { token = try await AuthManager.shared.effectiveToken() }
        } catch {
            return false
        }
        guard let token, !token.isEmpty else { return true }
        let id = computerId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? computerId
        var request = URLRequest(url: AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v1/computers/\(id)/host/snapshot"))
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = 20
        // Offline or unreachable is not an auth answer.
        guard let answer = try? await URLSession.shared.data(for: request) else { return false }
        return (answer.1 as? HTTPURLResponse)?.statusCode == 401
    }
}

/// Face ID / passcode before Trust new key, through the app lock's own check
/// (D2-13f), so its cover does not fire for the prompt. Used by the open
/// check below and by the add sheet's Trust new key (#3755).
enum ACITrustOwnerCheck: Equatable {
    case passed, cancelled, blocked(String)

    @MainActor static func run(host: String) async -> ACITrustOwnerCheck {
        switch await AppLockStore.shared.confirmOwner(reason: "Trust the new key for \(host)") {
        case .success: return .passed
        case .cancelled: return .cancelled
        case .unavailable: return .blocked(AppLockStore.noPasscodeReason)
        case .failed: return .blocked("Allternit couldn’t confirm it’s you. Try again.")
        }
    }
}

/// Runs the open check once the computer is running and shows the detail
/// only when nothing is left to ask. A stopped or asleep computer shows the
/// detail straight away (its own state; it is never woken here).
struct ACIComputerAuthGate<Content: View>: View {
    let computer: ACIComputersClient.ConsoleComputer
    @ViewBuilder let content: () -> Content

    @State private var need: ACIComputerOpenAuth? = nil
    @State private var attempt = 0
    @Environment(\.dismiss) private var dismiss

    private var running: Bool { ACIComputerOpenAuth.isRunning(computer) }

    var body: some View {
        Group {
            if !running || need == .some(.clear) {
                content()
            } else {
                NavigationStack {
                    ScrollView {
                        card.padding(16)
                    }
                    .background(Color("BgPrimary"))
                    .navigationTitle(computer.name)
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
                }
            }
        }
        .task(id: "\(computer.id)-\(attempt)-\(running)") {
            guard running else { return }
            need = nil
            need = await ACIComputerOpenAuth.check(computer)
        }
    }

    @ViewBuilder
    private var card: some View {
        switch need {
        case nil, .some(.clear):
            HStack(spacing: 8) {
                ProgressView()
                Text("Connecting to \(computer.name)…")
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
            .frame(maxWidth: .infinity).padding(.vertical, 32)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("aciAuthChecking")
        case .some(.sessionEnded):
            ACIAuthSessionEndedCard(name: computer.name) { attempt += 1 }
        case .some(.hostKeyChanged(let connectionId, let seen, let old)):
            ACIAuthHostKeyCard(host: computer.address ?? computer.name, connectionId: connectionId,
                               newFingerprint: seen, oldFingerprint: old,
                               onNeed: { need = $0 }, onRetry: { attempt += 1 })
                .id("\(connectionId)-\(seen)")
        case .some(.failed(let message)):
            consoleCard {
                ACIAuthWarnLine(message)
                ACIPillButton(title: "Try again") { attempt += 1 }
                    .accessibilityIdentifier("aciAuthRetry")
            }
            .accessibilityIdentifier("aciAuthFailed")
        }
    }
}

private struct ACIAuthWarnLine: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundColor(Theme.statusError)
            Text(text).font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

private func authMono(_ text: String, secondary: Bool = false) -> some View {
    Text(text)
        .font(.system(size: 12, design: .monospaced))
        .foregroundColor(Color(secondary ? "TextSecondary" : "TextTertiary"))
        .textSelection(.enabled)
        .fixedSize(horizontal: false, vertical: true)
}

/// "Your session ended" + Sign in again: the app's own Clerk sign-in sheet
/// (the same AuthView Settings uses when signed out). Closing it checks again.
private struct ACIAuthSessionEndedCard: View {
    let name: String
    let onRetry: () -> Void
    @ObservedObject private var auth = AuthManager.shared
    @State private var isSigningIn = false

    var body: some View {
        consoleCard {
            Text("Your session ended")
                .font(.system(size: 16, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                .accessibilityAddTraits(.isHeader)
            Text("Sign in to Allternit again to open \(name).")
                .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            ACIPillButton(title: "Sign in again") { isSigningIn = true }
                .disabled(!auth.isClerkConfigured)
                .accessibilityIdentifier("aciAuthSignInAgain")
        }
        .accessibilityIdentifier("aciAuthSessionEnded")
        .sheet(isPresented: $isSigningIn, onDismiss: {
            auth.refreshAuthState()
            onRetry()
        }) {
            if auth.isClerkConfigured {
                AuthView(mode: .signIn)
                    .environment(Clerk.shared)
            }
        }
    }
}

/// Host key changed on open: both keys, Trust new key, then a confirm step
/// whose button also says Trust new key (#3755 words and call). Face ID /
/// passcode runs before the trust is posted.
private struct ACIAuthHostKeyCard: View {
    let host: String
    let connectionId: String
    let newFingerprint: String
    let oldFingerprint: String?
    let onNeed: (ACIComputerOpenAuth) -> Void
    let onRetry: () -> Void

    @State private var confirming = false
    @State private var busy = false
    @State private var refused: (message: String, seen: String?, given: String?)? = nil
    @State private var ownerError: String? = nil

    var body: some View {
        consoleCard {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundColor(Theme.statusError)
                Text("The server’s key changed")
                    .font(.system(size: 16, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            Text(ACIComputerOpenAuth.hostKeyFallback)
                .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            if !confirming {
                authMono("Seen now \(newFingerprint)", secondary: true)
                if let old = oldFingerprint, !old.isEmpty { authMono("Trusted \(old)") }
            }
            if let r = refused {
                VStack(alignment: .leading, spacing: 4) {
                    ACIAuthWarnLine(r.message)
                    if let f = r.seen { authMono("Server showed \(f)", secondary: true) }
                    if let f = r.given { authMono("You trusted \(f)") }
                }
                .accessibilityIdentifier("aciAuthTrustRefused")
            }
            if confirming { confirmStep } else {
                HStack(spacing: 8) {
                    ACIPillButton(title: "Trust new key") { refused = nil; ownerError = nil; confirming = true }
                        .accessibilityIdentifier("aciAuthTrustNewKey")
                    ACIPillButton(title: "Try again", action: onRetry)
                        .accessibilityIdentifier("aciAuthRetry")
                }
            }
        }
        .accessibilityIdentifier("aciAuthHostKeyChanged")
    }

    private var confirmStep: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Trust the new key for \(host)?")
                .font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            Text("Only trust it if you changed this server’s key. From now on Allternit signs in to \(host) only when it shows this key.")
                .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            authMono("New \(newFingerprint)", secondary: true)
            if let old = oldFingerprint, !old.isEmpty { authMono("Trusted until now \(old)") }
            Text("Allternit asks for \(AppLockStore.shared.unlockMethods) before it trusts the key.")
                .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            if let ownerError { ACIAuthWarnLine(ownerError) }
            HStack(spacing: 8) {
                ACIPillButton(title: busy ? "Trusting…" : "Trust new key") { trust() }
                    .disabled(busy)
                    .accessibilityIdentifier("aciAuthTrustConfirm")
                ACIPillButton(title: "Cancel") { confirming = false; ownerError = nil }
                    .disabled(busy)
                    .accessibilityIdentifier("aciAuthTrustCancel")
            }
        }
        .padding(12)
        .background(Color("BgPrimary"))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("aciAuthTrustConfirmCard")
    }

    private func trust() {
        guard !busy else { return }
        busy = true
        ownerError = nil
        Task {
            switch await ACITrustOwnerCheck.run(host: host) {
            case .passed: break
            case .cancelled: busy = false; return
            case .blocked(let message): ownerError = message; busy = false; return
            }
            switch await SSHConnectionsClient().trustHostKey(id: connectionId, fingerprint: newFingerprint) {
            case .answer(let a):
                onNeed(ACIComputerOpenAuth.of(a, connectionId: connectionId))
            case .refused(let message, let seen, let given, _):
                confirming = false
                refused = (message, seen, given)
            case .failed(let message):
                confirming = false
                refused = (message, nil, nil)
            }
            busy = false
        }
    }
}
