import AVFoundation
import SwiftUI

// -----------------------------------------------------------------------------
// Live computer drive for ANY computer (allternit-ai src/components/
// computers/ComputerViewport.tsx + lib/computers-control.ts): the control
// lease decides who drives (`/api/v1/computers/:id/control[/take|/release]`),
// a short-lived VNC token is minted per connect (`…/ws-token`, read-only
// unless this device holds the lease — server-enforced), and the stream is
// `/ws/computers/:id/stream` (H.264) when the computer offers it, else
// `/ws/computers/:id/vnc` rendered by the existing native RFB stack
// (Features/Agents/Desktop: BotDesktopSession + DesktopInteractionOverlay).
// A hand-off reconnects, because control is decided when the stream opens.
// -----------------------------------------------------------------------------

struct ComputersListView: View {
    @State private var computers: [ComputerRecord] = []
    @State private var isLoading = true
    @State private var error: String? = nil

    var body: some View {
        List {
            if isLoading && computers.isEmpty {
                ProgressView().frame(maxWidth: .infinity)
            } else if let error {
                FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load computers",
                                  message: error, actionTitle: "Retry", action: { Task { await load() } })
            } else if computers.isEmpty {
                FriendlyStateView(style: .empty, icon: "desktopcomputer", title: "No computers yet",
                                  message: "Pair a Mac with Allternit Desktop or add a cloud computer in Settings → Computers.",
                                  art: .sheets)
            } else {
                ForEach(computers) { computer in
                    NavigationLink(value: BotRoute.computer(computer)) {
                        ComputerRowLabel(computer: computer)
                    }
                }
            }
        }
        .navigationTitle("Computers")
        .refreshable { await load() }
        .task { await load() }
    }

    private func load() async {
        isLoading = true
        defer { isLoading = false }
        do {
            computers = try await ComputerScreenRoute.list()
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

struct ComputerRowLabel: View {
    let computer: ComputerRecord

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: computer.os?.lowercased().contains("mac") == true ? "laptopcomputer" : "desktopcomputer")
                .frame(width: 26)
                .foregroundColor(Color.lookSecondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(computer.name).lineLimit(1)
                Text([computer.kindLabel, computer.os].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption)
                    .foregroundColor(Color.lookSecondary)
            }
            Spacer()
            Circle()
                .fill(computer.isRunning ? Theme.statusSuccess : Color.lookTertiary)
                .frame(width: 8, height: 8)
                .accessibilityLabel(computer.isRunning ? "Running" : computer.status)
        }
    }
}

enum ScreenControlRecovery {
    static func isTransient(_ error: Error) -> Bool {
        if let api = error as? APIError {
            switch api {
            case .transport(let cause): return isTransient(cause)
            case .httpError(let status, _): return [408, 502, 503, 504].contains(status)
            default: return false
            }
        }
        if let relay = error as? RuntimeRelayError { return relay == .unreachable }
        guard let network = error as? URLError else { return false }
        return [.timedOut, .networkConnectionLost, .cannotConnectToHost,
                .notConnectedToInternet, .dnsLookupFailed].contains(network.code)
    }

    static func matches(_ current: ComputerControlLease?, previous: ComputerControlLease?,
                        computer: String, device: String, acquisition: String?) -> Bool {
        guard let current, let previous, let acquisition, !acquisition.isEmpty else { return false }
        return [previous, current].allSatisfy { (lease: ComputerControlLease) -> Bool in
            guard lease.computerId == computer, lease.acquiredAt == acquisition else { return false }
            guard lease.holder.kind == "user", lease.holder.deviceId == device else { return false }
            return lease.holder.id == previous.holder.id
        }
    }
}

/// Where a computer is viewed, and who may drive it. A paired Mac that another runtime lists has
/// two ids: its own, on its own runtime, and the `fabric` mirror row. When the Mac offers live
/// video it is viewed as itself, and control is one act on both leases (stream contract, 10a).
struct ComputerSeat: Sendable {
    /// Gives the picture and takes the input.
    let screen: ComputerScreenTarget
    /// The mirror row, when `screen` is the Mac's own computer.
    var mirror: ComputerScreenTarget? = nil

    /// The `acquired_at` of each lease that was taken.
    struct Hold: Sendable, Equatable {
        let screen: String
        let mirror: String?
    }

    struct State: Sendable {
        let screen: ComputerControlState
        let mirror: ComputerControlState?

        /// The Mac's own holder, or the mirror's when the Mac itself has none.
        var lease: ComputerControlLease? { screen.control ?? mirror?.control }
        var hold: Hold? { screen.control?.acquiredAt.map { Hold(screen: $0, mirror: mirror?.control?.acquiredAt) } }
        var guardedRenewal: Bool { screen.guarded_renewal == true && (mirror.map { $0.guarded_renewal == true } ?? true) }
        var guardedRelease: Bool { screen.guarded_release == true && (mirror.map { $0.guarded_release == true } ?? true) }
    }

    private struct NotTaken: LocalizedError {
        var errorDescription: String? { "Control wasn’t taken, because the computer that lists this Mac didn’t allow it. You’re watching." }
    }

    @MainActor static func find(_ computer: ComputerRecord) async throws -> ComputerSeat {
        let listed = try ComputerScreenTarget(id: computer.id, readOnly: true, route: computer.screenRoute)
        guard computer.provider == "fabric", let machine = computer.nativeId, !machine.isEmpty else {
            return ComputerSeat(screen: try await listed.located())
        }
        // Side by side, so a Mac that doesn't answer holds the mirror up only for the limit below.
        async let row = listed.located()
        let own = try? await setupWithTimeout(6) { try await ownScreen(of: machine) }
        try Task.checkCancellation()
        guard let own else { return ComputerSeat(screen: try await row) }
        return ComputerSeat(screen: own, mirror: (try? await row) ?? listed)
    }

    /// The paired machine's own computer, on its own runtime, if it can send live video now.
    @MainActor private static func ownScreen(of machine: String) async throws -> ComputerScreenTarget? {
        // Only the account's list knows which runtime a paired machine runs.
        let machines = try await ACIComputersClient.shared.listConsole()
        guard let runtime = machines.first(where: { $0.matches(machine) || $0.pairedId == machine }),
              runtime.isOnline, let id = runtime.runtimeId, !id.isEmpty,
              let host = ComputerScreenRoute.host(in: try await ComputerScreenRoute.list(on: id)) else { return nil }
        let target = try ComputerScreenTarget(id: host.id, readOnly: true, route: host.screenRoute)
        let status = try await target.boundClient().viewStatus(computerId: target.id)
        return status.ws.stream == nil ? nil : target
    }

    @MainActor func state() async throws -> State {
        async let here = Self.control(of: screen)
        guard let mirror else { return State(screen: try await here, mirror: nil) }
        async let there = Self.control(of: mirror)
        return State(screen: try await here, mirror: try await there)
    }

    @MainActor private static func control(of target: ComputerScreenTarget) async throws -> ComputerControlState {
        try await target.boundClient().controlState(computerId: target.id)
    }

    /// Both or neither.
    @MainActor func take() async throws {
        let acquired = try await screen.boundClient().takeControl(computerId: screen.id)
        guard let mirror else { return }
        do {
            try await mirror.boundClient().takeControl(computerId: mirror.id)
        } catch {
            // Its own task: closing the viewer must not stop this from being given back.
            await Task { try? await screen.boundClient().releaseControl(computerId: screen.id, acquiredAt: acquired) }.value
            try Task.checkCancellation()
            throw NotTaken()
        }
    }

    @MainActor func renew(_ hold: Hold) async throws {
        try await screen.boundClient().takeControl(computerId: screen.id, renewing: hold.screen)
        if let mirror, let acquired = hold.mirror {
            try await mirror.boundClient().takeControl(computerId: mirror.id, renewing: acquired)
        }
    }

    /// Without a hold (an older server) whatever this person has. One refusal doesn't keep the other lease.
    @MainActor func release(_ hold: Hold?) async throws {
        var refused: Error?
        do { try await screen.boundClient().releaseControl(computerId: screen.id, acquiredAt: hold?.screen) } catch { refused = error }
        if let mirror, hold == nil || hold?.mirror != nil {
            do { try await mirror.boundClient().releaseControl(computerId: mirror.id, acquiredAt: hold?.mirror) } catch { refused = refused ?? error }
        }
        if let refused { throw refused }
    }

    /// This device still has every lease it took as `hold`.
    func holds(_ now: State?, previous: State?, hold: Hold?) -> Bool {
        guard let now, let previous, let hold else { return false }
        func same(_ target: ComputerScreenTarget, _ now: ComputerControlLease?, _ previous: ComputerControlLease?, _ acquired: String?) -> Bool {
            ScreenControlRecovery.matches(now, previous: previous, computer: target.id, device: BotModeClient.deviceId, acquisition: acquired)
        }
        return same(screen, now.screen.control, previous.screen.control, hold.screen)
            && (mirror.map { same($0, now.mirror?.control, previous.mirror?.control, hold.mirror) } ?? true)
    }
}

struct ComputerDriveView: View {
    let computer: ComputerRecord

    @State private var running: Bool
    @State private var control: ComputerSeat.State? = nil
    @State private var screen: BotDesktopSession? = nil
    @State private var error: String? = nil
    @State private var isBusy = false
    @State private var isFullScreen = false

    @Environment(\.dismiss) private var dismiss
    @State private var browsingFiles = false
    private let closeCover: (() -> Void)?

    init(computer: ComputerRecord, closeCover: (() -> Void)? = nil) {
        self.closeCover = closeCover
        self.computer = computer
        _running = State(initialValue: computer.isRunning)
    }

    @Environment(\.scenePhase) private var scenePhase
    @State private var epoch = 0
    @State private var action: Task<Void, Never>?
    @State private var seat: ComputerSeat?
    @State private var acquisition: ComputerSeat.Hold?
    @State private var guardedRelease = false
    @State private var backgrounded = false
    @State private var recoveryUsed = false
    @State private var nextRenewal = Date.distantPast

    /// Phones have no navigation bar here: the keys on the glass carry Back and Files, in both orientations.
    private var phone: Bool { UIDevice.current.userInterfaceIdiom == .phone }

    private var phoneNavigation: ComputerScreenCanvas.Navigation {
        .init(name: computer.name, files: { browsingFiles = true }, back: {
            if let closeCover { closeCover() } else { dismiss() }
        })
    }

    private var holdsControl: Bool {
        seat?.holds(control, previous: control, hold: acquisition) ?? false
    }

    private var selection: ComputerScreenTarget? { seat?.screen }

    var body: some View {
        viewer(full: false)
            .background(Color.black.ignoresSafeArea())
            .statusBarHidden(phone)
            .navigationDestination(isPresented: $browsingFiles) {
                NativeDriveView(targetKind: "computer", targetId: computer.id)
                    .toolbar(.visible, for: .navigationBar)
            }
            .navigationTitle(computer.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(phone ? .hidden : .visible, for: .navigationBar)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    NavigationLink { NativeDriveView(targetKind: "computer", targetId: computer.id) } label: {
                        Image(systemName: "folder")
                    }
                    .accessibilityLabel("Browse files, read only")
                }
            }
            .fullScreenCover(isPresented: $isFullScreen) {
                viewer(full: true)
                    .statusBarHidden()
                    .onChange(of: scenePhase) { _, phase in updatePhase(phase) }
            }
            .onAppear { if screen == nil && !isBusy && !isFullScreen { begin(.watch) } }
            .onChange(of: scenePhase) { _, phase in
                if !isFullScreen { updatePhase(phase) }
            }
            .onDisappear { if !isFullScreen { closeViewer() } }
    }

    private func viewer(full: Bool) -> some View {
        VStack(spacing: 0) {
            if let error, screen != nil, !phone {
                Text(error).font(.footnote).foregroundStyle(.red).padding(8).frame(maxWidth: .infinity).background(Color("BgSecondary"))
            }
            ZStack {
                Color.black
                if backgrounded {
                    Color.black
                } else if !running {
                    FriendlyStateView(style: .offline, icon: "power", title: "\(computer.name) is off",
                                      message: "Start it to see its screen.",
                                      actionTitle: isBusy ? nil : "Start", action: isBusy ? nil : { begin(.start) })
                } else if let screen {
                    let controls = ComputerScreenCanvas.Controls(
                        full: full, busy: isBusy, holder: otherHolder,
                        navigation: phone && !full ? phoneNavigation : nil,
                        toggleControl: { begin(screen.allowsInput ? .release : .take) },
                        toggleSize: { isFullScreen.toggle() },
                        notice: error, placeholder: ComputerPictures.shared[computer]
                    )
                    // The phone keeps its zoom and pointer when control changes the stream.
                    if phone { ComputerPhoneScreen(session: screen, controls: controls) }
                    else { ComputerScreenCanvas(session: screen, controls: controls).id(ObjectIdentifier(screen)) }
                } else {
                    VStack(spacing: 16) {
                        if let error {
                            FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn’t connect",
                                              message: error, actionTitle: "Try again", action: { begin(.watch) })
                        } else {
                            ProgressView("Checking access…").tint(.white).foregroundStyle(.white)
                        }
                        if full { Button("Exit full screen") { isFullScreen = false }.buttonStyle(.borderedProminent) }
                    }
                }
            }
            if phone && !full && screen == nil && !backgrounded {
                let navigation = phoneNavigation
                HStack {
                    navigation.backButton
                    Spacer()
                    Text(computer.name).font(.footnote).lineLimit(1)
                    Spacer()
                    navigation.filesButton
                }
                .padding(.horizontal, 6)
                .foregroundStyle(.white)
                .background(Color.black)
            }
        }
        .task(id: isFullScreen) {
            if full == isFullScreen { await observeControl() }
        }
    }

    private var otherHolder: String? {
        guard let lease = control?.lease, lease.holder.deviceId != BotModeClient.deviceId else { return nil }
        return lease.holder.displayLabel
    }

    private func updatePhase(_ phase: ScenePhase) {
        if phase == .background {
            backgrounded = true
            closeViewer()
        } else if phase == .active && backgrounded {
            backgrounded = false
            begin(.watch)
        }
    }

    private func closeViewer() {
        epoch += 1
        action?.cancel()
        action = nil
        isBusy = false
        keepPicture()
        screen?.stop()
        screen = nil
        if guardedRelease, holdsControl, let acquisition, let seat {
            Task { try? await seat.release(acquisition) }
        }
        acquisition = nil
        control = nil
    }

    /// With two leases, losing one means giving back the other.
    private func giveBack(_ rest: ComputerSeat.Hold?) {
        guard guardedRelease, let seat, seat.mirror != nil, let rest else { return }
        Task { try? await seat.release(rest) }
    }

    /// The computer's card and the next connect show the last thing it sent.
    private func keepPicture() {
        if let frame = screen?.frame { ComputerPictures.shared[computer] = UIImage(cgImage: frame) }
    }

    private enum Intent { case watch, start, take, release, verify }

    private func begin(_ intent: Intent) {
        guard !backgrounded, !isBusy, running || intent == .start else { return }
        #if DEBUG
        if ComputersGallery.isOn {
            let demo = BotDesktopSession(controlState: .humanObserving)
            demo.showGallery((ComputerPictures.shared[computer.id] ?? ComputersGallery.desktop(hue: 0))?.cgImage, driving: intent == .take || !(screen?.allowsInput ?? false),
                             path: launchArgumentEnabled("computers-gallery-direct") ? .direct : .relay)
            screen = demo
            return
        }
        #endif
        epoch += 1
        let ticket = epoch
        error = nil
        isBusy = true
        let releasing = guardedRelease ? acquisition : nil
        if intent != .verify { recoveryUsed = false }
        let previous = control
        let priorAcquisition = acquisition
        if intent == .release || intent == .verify {
            // Revoke input synchronously. Move the in-memory sign-in to an
            // unstarted watcher before stop() clears the previous session.
            acquisition = nil
            do { try openStream(start: false) }
            catch {
                screen?.stop()
                screen = nil
                isBusy = false
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
                return
            }
        }
        action = Task { @MainActor in
            defer { if epoch == ticket { isBusy = false; action = nil } }
            do {
                guard epoch == ticket, !Task.isCancelled else { return }
                var place: ComputerSeat
                // A paired Mac may have started or stopped offering itself since the last look.
                if let seat, intent != .watch || computer.provider != "fabric" { place = seat }
                else { place = try await ComputerSeat.find(computer) }
                guard epoch == ticket, !Task.isCancelled else { return }
                seat = place
                let target = place.screen
                // Watching only needs a read-only token. Do not delay the first
                // picture on the optional holder lookup, even on a slow relay.
                if intent == .watch {
                    acquisition = nil
                    try openStream()
                    return
                }
                switch intent {
                case .verify:
                    // Only read the holder. Never re-take control or replay an input.
                    let state = try await place.state()
                    try target.checkSelection()
                    guard epoch == ticket, !Task.isCancelled else { return }
                    control = state
                    guard place.holds(state, previous: previous, hold: priorAcquisition) else {
                        giveBack(priorAcquisition)
                        screen?.start()
                        error = "Control changed. You’re watching."
                        return
                    }
                    guardedRelease = state.guardedRelease
                    acquisition = priorAcquisition
                    try openStream()
                    return
                case .start:
                    // The runtime that lists the computer starts it. A Mac that wakes up may offer itself then.
                    let listed = place.mirror ?? target
                    try await listed.boundClient().startComputer(id: listed.id)
                    try target.checkSelection()
                    place = try await ComputerSeat.find(computer)
                    guard epoch == ticket, !Task.isCancelled else { return }
                    seat = place
                    running = true
                case .take:
                    try await place.take()
                case .release:
                    try await place.release(releasing)
                    try target.checkSelection()
                    guard epoch == ticket else { return }
                    control = nil
                    screen?.start()
                    return
                case .watch:
                    break
                }
                try target.checkSelection()
                let state = try await place.state()
                try target.checkSelection()
                guard epoch == ticket else { return }
                control = state
                guardedRelease = state.guardedRelease
                acquisition = intent == .take ? state.hold : nil
                if !holdsControl {
                    giveBack(acquisition)
                    acquisition = nil
                }
                if intent == .take && !holdsControl { error = "Control wasn’t granted. You’re watching." }
                nextRenewal = Date().addingTimeInterval(45)
                try openStream()
            } catch {
                guard epoch == ticket, !Task.isCancelled else { return }
                if intent == .verify {
                    acquisition = nil
                    guard let selection, (try? selection.checkSelection()) != nil else {
                        closeViewer()
                        self.error = "Account or computer changed. Reopen Computers."
                        return
                    }
                    screen?.start()
                    self.error = "Couldn’t confirm control. Watching only. Check the last action before taking control again."
                    return
                }
                if intent == .release {
                    // The replacement is read-only even if the server did not acknowledge release.
                    screen?.start()
                }
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private func openStream(start: Bool = true) throws {
        try selection?.checkSelection()
        let target = try ComputerScreenTarget(id: selection?.id ?? computer.id, readOnly: !holdsControl, route: selection?.route ?? computer.screenRoute)
        let next = BotDesktopSession(screenTarget: target)
        keepPicture()
        if let screen {
            next.inheritScreenSignIn(from: screen)
            screen.stop()
        }
        screen = next
        if start { next.start() }
    }

    private func observeControl() async {
        while !Task.isCancelled {
            do {
                try await Task.sleep(for: .seconds(5))
            } catch { return }
            let ticket = epoch
            // Reopening here would go around what was just switched off on the Mac.
            guard !isBusy, let seat, let stream = screen, !stream.endedByComputer else { continue }
            do {
                let state = try await seat.state()
                try seat.screen.checkSelection()
                guard epoch == ticket, !isBusy, screen === stream else { continue }
                let previous = control
                control = state
                if acquisition != nil && !seat.holds(state, previous: previous, hold: acquisition) {
                    giveBack(acquisition)
                    acquisition = nil
                    // The H.264 stream may have heard first and be watching already.
                    if stream.allowsInput { try openStream() }
                    error = "Control changed. You’re watching."
                } else if state.guardedRenewal, holdsControl, let acquisition,
                          stream.frame != nil, Date() >= nextRenewal {
                    try await seat.renew(acquisition)
                    try seat.screen.checkSelection()
                    guard epoch == ticket, !isBusy, screen === stream else { continue }
                    nextRenewal = Date().addingTimeInterval(45)
                }
                // Only a complete healthy poll replenishes the recovery budget.
                if Date() < nextRenewal || !state.guardedRenewal { recoveryUsed = false }
            } catch {
                guard !Task.isCancelled else { return }
                guard epoch == ticket, !isBusy, screen === stream else { continue }
                if (try? seat.screen.checkSelection()) == nil {
                    closeViewer()
                    self.error = "Account or computer changed. Reopen Computers."
                } else if holdsControl && !recoveryUsed && ScreenControlRecovery.isTransient(error) {
                    recoveryUsed = true
                    begin(.verify)
                } else if acquisition != nil {
                    giveBack(acquisition)
                    acquisition = nil
                    do {
                        try openStream()
                        self.error = "Couldn’t confirm control. Watching only. Check the last action before taking control again."
                    } catch {
                        closeViewer()
                        self.error = FriendlyErrorMessage.from(error.localizedDescription)
                    }
                }
            }
        }
    }

}

/// Rendering and hit testing use the same bounded desktop rectangle.
struct ComputerViewportTransform {
    let framebuffer: CGSize
    let rect: CGRect
    let offset: CGSize

    init(framebuffer fb: CGSize, viewport size: CGSize, zoom: CGFloat, pan: CGSize,
         insets: EdgeInsets = EdgeInsets()) {
        framebuffer = fb
        guard fb.width > 0, fb.height > 0, size.width > 0, size.height > 0 else {
            rect = .zero
            offset = .zero
            return
        }
        let scale = min(size.width / fb.width, size.height / fb.height) * min(8, max(1, zoom))
        let w = fb.width * scale, h = fb.height * scale
        let dx = max(0, (w - size.width) / 2)
        // With insets (keys, island) a tall picture may slide clear of them; without, this is ±half the overflow.
        let tall = h > size.height - insets.top - insets.bottom
        let down = tall ? max(0, (h - size.height) / 2 + insets.top) : 0
        let up = tall ? min(0, (size.height - h) / 2 - insets.bottom) : 0
        let x = min(dx, max(-dx, pan.width)), y = min(down, max(up, pan.height))
        offset = CGSize(width: x, height: y)
        rect = CGRect(x: (size.width - w) / 2 + x, y: (size.height - h) / 2 + y, width: w, height: h)
    }

    static func fillZoom(framebuffer fb: CGSize, viewport size: CGSize) -> CGFloat {
        guard fb.width > 0, fb.height > 0, size.width > 0, size.height > 0 else { return 1 }
        let x = size.width / fb.width, y = size.height / fb.height
        return min(8, max(x, y) / min(x, y))
    }

    static func anchoredPan(_ pan: CGSize, viewport: CGSize, anchor: UnitPoint, ratio: CGFloat) -> CGSize {
        CGSize(width: pan.width * ratio + (anchor.x - 0.5) * viewport.width * (1 - ratio),
               height: pan.height * ratio + (anchor.y - 0.5) * viewport.height * (1 - ratio))
    }

    func pixel(_ p: CGPoint, clamp: Bool = false) -> CGPoint? {
        guard !rect.isEmpty, p.x.isFinite, p.y.isFinite, clamp || rect.contains(p) else { return nil }
        return CGPoint(
            x: max(0, min(framebuffer.width - 1, floor((p.x - rect.minX) * framebuffer.width / rect.width))),
            y: max(0, min(framebuffer.height - 1, floor((p.y - rect.minY) * framebuffer.height / rect.height)))
        )
    }
}

/// The desktop itself: the RFB image, or the layer the H.264 stream draws in.
struct ComputerScreenPicture: View {
    @ObservedObject var session: BotDesktopSession
    let frame: CGImage

    var body: some View {
        if session.transport == .video {
            ScreenVideoLayer(session: session).allowsHitTesting(false).accessibilityHidden(true)
        } else {
            Image(decorative: frame, scale: 1).resizable()
        }
    }
}

private struct ScreenVideoLayer: UIViewRepresentable {
    let session: BotDesktopSession

    func makeUIView(context: Context) -> AnnexBDisplayView {
        let view = AnnexBDisplayView()
        view.isUserInteractionEnabled = false
        view.backgroundColor = .clear
        // The frame already has the desktop's shape; fill it as the image does.
        (view.layer as? AVSampleBufferDisplayLayer)?.videoGravity = .resize
        session.attach(view)
        return view
    }

    /// Taking or releasing control swaps the session under the same view.
    func updateUIView(_ view: AnnexBDisplayView, context: Context) { session.attach(view) }
}

/// Connecting, sign-in, black screen and failure, over the picture.
struct ComputerScreenStatus: View {
    @ObservedObject var session: BotDesktopSession
    var dim: Double = 0.85

    var body: some View {
        if session.blankScreenHelp {
            ScrollView {
                status {
                    Text("Connected, but the screen is black").font(.headline)
                    Text("Wake the display. On a Mac, check System Settings → General → Sharing → Screen Sharing. If needed, turn it off and back on. This disconnects other viewers.")
                        .font(.callout)
                    Button("Retry", action: session.retry).buttonStyle(.borderedProminent)
                }
                .multilineTextAlignment(.center)
            }
            .defaultScrollAnchor(.center)
        } else {
            connectionOverlay
        }
    }

    @ViewBuilder private var connectionOverlay: some View {
        switch session.state {
        case .connecting:
            status { ProgressView().tint(.white); Text(session.connectionStep) }
        case .reconnecting(let attempt):
            status {
                ProgressView().tint(.white)
                Text("Reconnecting (\(attempt)/\(session.retryLimit))…")
                Text(session.connectionStep).font(.caption)
            }
        case .failed(let message):
            status {
                Text("Couldn't show the screen").font(.headline)
                Text(message).font(.caption).multilineTextAlignment(.center)
                Button("Retry") { session.retry() }.buttonStyle(.borderedProminent)
            }
        case .needsCredentials(let needsUsername, let message):
            ScrollView {
                RFBCredentialsForm(needsUsername: needsUsername, message: message) { username, password in
                    session.submitCredentials(username: username, password: password)
                }
                .frame(maxWidth: .infinity)
            }
            .defaultScrollAnchor(.center)
            .scrollDismissesKeyboard(.interactively)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color.black.opacity(dim))
        case .live:
            if session.frame == nil {
                status { ProgressView().tint(.white); Text("Waiting for the first frame…") }
            }
        }
    }

    private func status<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        VStack(spacing: 10) { content() }
            .foregroundColor(.white)
            .padding(28)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color.black.opacity(dim))
    }
}

/// The VNC canvas: aspect-fit framebuffer, pinch zoom + pan, tap = click,
/// two-finger tap / long press = right click, drag = pointer drag, and a
/// keyboard while driving. Same mapping as BotDesktopView.
struct ComputerScreenCanvas: View {
    struct Navigation {
        let name: String
        let files: () -> Void
        let back: () -> Void

        @MainActor var backButton: some View {
            Button(action: back) {
                Image(systemName: "chevron.left").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Back to computers")
        }

        @MainActor var filesButton: some View {
            Button(action: files) {
                Image(systemName: "folder").frame(width: 44, height: 44)
            }
            .accessibilityLabel("Browse files, read only")
        }
    }

    struct Controls {
        let full: Bool
        let busy: Bool
        let holder: String?
        let navigation: Navigation?
        let toggleControl: () -> Void
        let toggleSize: () -> Void
        /// A problem to show over the picture (phone only; the bar above the canvas elsewhere).
        var notice: String? = nil
        /// The last picture of this computer, until the stream has its own.
        var placeholder: UIImage? = nil
    }

    @ObservedObject var session: BotDesktopSession
    var controls: Controls? = nil
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @State private var viewSize: CGSize = .zero
    @State private var userScale: CGFloat = 1
    @GestureState private var magnifyDelta: CGFloat = 1
    @GestureState private var pinchAnchor: UnitPoint = .center
    @State private var pan: CGSize = .zero
    @State private var panAtDragStart: CGSize? = nil
    @State private var dragPixel: CGPoint?
    @State private var panMode = false
    @State private var scrollMode = false
    @State private var scrollTravel: CGFloat = 0
    @GestureState private var dragging = false
    @State private var isKeyboardVisible = false

    var body: some View {
        GeometryReader { geometry in
            ZStack {
                Color.black
                if let frame = session.frame {
                    let scale = min(8, max(1, userScale * magnifyDelta))
                    let offset = ComputerViewportTransform.anchoredPan(pan, viewport: geometry.size,
                                                                       anchor: pinchAnchor, ratio: scale / userScale)
                    let rect = transform(geometry.size, zoom: scale, offset: offset).rect
                    ComputerScreenPicture(session: session, frame: frame)
                        .frame(width: rect.width, height: rect.height)
                        .position(x: rect.midX, y: rect.midY)
                }
                DesktopInteractionOverlay(
                    isKeyboardVisible: isKeyboardVisible && session.allowsInput,
                    onTap: { point in tap(point, mask: 1, size: geometry.size) },
                    onRightClick: { point in tap(point, mask: 4, size: geometry.size) },
                    onKeysym: { keysym, down in session.sendKey(keysym: keysym, down: down) }
                )
            }
            .clipped()
            .contentShape(Rectangle())
            .gesture(magnification(in: geometry.size))
            .gesture(drag(in: geometry.size))
            .overlay { ComputerScreenStatus(session: session) }
            .onChange(of: geometry.size, initial: true) { _, size in
                viewSize = size
                finishDrag()
                pan = transform(size).offset
            }
            .onChange(of: dragging) { _, active in
                session.touch(down: active)
                if !active { finishDrag() }
            }
            .onDisappear { finishDrag(); isKeyboardVisible = false }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !sideRail { strip(vertical: false) }
        }
        .safeAreaInset(edge: .trailing, spacing: 0) {
            if sideRail { strip(vertical: true) }
        }
        .onChange(of: session.state) { _, state in
            if state != .live { resetView(); isKeyboardVisible = false }
        }
    }

    private var ready: Bool { session.state == .live && session.frame != nil && !session.blankScreenHelp }
    private var sideRail: Bool { controls?.full == true && verticalSizeClass == .compact }

    @ViewBuilder private func strip(vertical: Bool) -> some View {
        if ready || controls != nil {
            let layout = vertical ? AnyLayout(VStackLayout(spacing: 2)) : AnyLayout(HStackLayout(spacing: 4))
            let buttons = layout {
                if let controls {
                    Button(action: controls.toggleSize) {
                        Image(systemName: controls.full ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                            .frame(width: 44, height: 44)
                    }
                    .accessibilityLabel(controls.full ? "Exit full screen" : "Full screen")
                }
                if ready {
                    Button { resetView() } label: {
                        Text("Fit").font(.subheadline.weight(.semibold)).frame(minWidth: 44, minHeight: 44)
                    }
                    .accessibilityLabel("Fit entire desktop")
                    Menu {
                        Button("Fill screen") { setZoom(ComputerViewportTransform.fillZoom(framebuffer: session.framebufferSize, viewport: viewSize)) }
                        Button("Zoom in") { setZoom(userScale * 1.5) }.disabled(userScale >= 8)
                        Button("Zoom out") { setZoom(userScale / 1.5) }.disabled(userScale <= 1)
                    } label: {
                        Image(systemName: "plus.magnifyingglass").frame(width: 44, height: 44)
                    }
                    .accessibilityLabel("Zoom and fill")
                    .accessibilityValue("\(Int(userScale * 100)) percent")
                    if session.allowsInput {
                        Menu {
                            Button("Drag on computer") { finishDrag(); panMode = false; scrollMode = false }
                            Button("Scroll on computer") { finishDrag(); panMode = false; scrollMode = true }
                            if userScale > 1 {
                                Button("Pan view") { finishDrag(); panMode = true; scrollMode = false }
                            }
                        } label: {
                            Image(systemName: scrollMode ? "arrow.up.and.down" : (panMode ? "hand.raised" : "cursorarrow.motionlines"))
                                .frame(width: 44, height: 44)
                        }
                        .accessibilityLabel(scrollMode ? "Scroll" : (panMode ? "Pan" : "Drag"))
                        .accessibilityHint("Choose what swiping on the desktop does")
                        Button { isKeyboardVisible.toggle() } label: {
                            Image(systemName: isKeyboardVisible ? "keyboard.chevron.compact.down" : "keyboard")
                                .frame(width: 44, height: 44)
                        }
                        .accessibilityLabel(isKeyboardVisible ? "Hide keyboard" : "Show keyboard")
                    }
                }
                if let controls {
                    let driving = session.allowsInput
                    Button(action: controls.toggleControl) {
                        Group {
                            if vertical {
                                VStack(spacing: 2) {
                                    Image(systemName: driving ? "hand.raised.fill" : "hand.tap")
                                    Text(driving ? "Release" : "Control")
                                        .font(.caption2).lineLimit(1).minimumScaleFactor(0.7)
                                }
                                .frame(width: 48, height: 48)
                            } else {
                                Text(driving ? "Release" : "Take control")
                                    .font(.subheadline.weight(.semibold)).padding(.horizontal, 12)
                                    .frame(minHeight: 44).fixedSize(horizontal: true, vertical: false)
                            }
                        }
                        .foregroundStyle(driving ? Color.white : Color.black)
                        .background(driving ? Color.white.opacity(0.16) : Color("AccentPrimary"), in: Capsule())
                    }
                    .accessibilityLabel(driving ? "Release control" : "Take control")
                    .disabled(controls.busy || (!ready && !driving))
                    .overlay { if controls.busy { ProgressView().padding(6).background(.regularMaterial, in: Circle()) } }
                }
            }
            if vertical {
                ScrollView(.vertical) {
                    buttons.padding(.vertical, 6).frame(maxWidth: .infinity)
                        .buttonStyle(.plain).foregroundStyle(.white)
                }
                .frame(width: 56)
                .background(.ultraThinMaterial)
                .environment(\.colorScheme, .dark)
            } else {
                VStack(spacing: 0) {
                    if ready, controls != nil || session.connectionLine != nil {
                        HStack(spacing: 5) {
                            if let controls {
                                if let navigation = controls.navigation {
                                    Text(navigation.name).lineLimit(1).truncationMode(.middle)
                                    Text("·")
                                }
                                Label(session.allowsInput ? "Controlling · " + (scrollMode ? "Scroll" : (panMode ? "Pan" : "Drag")) :
                                        controls.holder.map { "Watching · \($0) has control" } ?? "Watching",
                                      systemImage: session.allowsInput ? "hand.point.up.left.fill" : "eye")
                                    .lineLimit(1).layoutPriority(1)
                            }
                            if let line = session.connectionLine {
                                if controls != nil { Text("·") }
                                Text(line).lineLimit(1).layoutPriority(1)
                            }
                        }
                        .font(.caption.weight(.medium)).padding(.horizontal, 12).padding(.top, 6)
                    }
                    HStack(spacing: 0) {
                        if let navigation = controls?.navigation { navigation.backButton }
                        ScrollView(.horizontal) { buttons.padding(.horizontal, 4) }
                            .defaultScrollAnchor(.center)
                            .fixedSize(horizontal: false, vertical: true)
                        if let navigation = controls?.navigation { navigation.filesButton }
                    }
                    .padding(.horizontal, 4)
                    .buttonStyle(.plain).foregroundStyle(.white)
                }
                .padding(.vertical, 4)
                .background(.ultraThinMaterial)
                .environment(\.colorScheme, .dark)
            }
        }
    }

    private func setZoom(_ zoom: CGFloat) {
        finishDrag()
        if zoom <= 1.02 { resetView(); return }
        userScale = min(8, zoom)
        panMode = true
        scrollMode = false
        pan = .zero
    }

    private func transform(_ size: CGSize, zoom: CGFloat? = nil, offset: CGSize? = nil) -> ComputerViewportTransform {
        ComputerViewportTransform(framebuffer: session.framebufferSize, viewport: size,
                                  zoom: zoom ?? userScale * magnifyDelta, pan: offset ?? pan)
    }

    private func resetView() {
        finishDrag()
        userScale = 1
        pan = .zero
        panMode = false
        scrollMode = false
    }

    private func tap(_ p: CGPoint, mask: UInt8, size: CGSize) {
        guard session.allowsInput, let point = transform(size).pixel(p) else { return }
        session.tap(x: Int(point.x), y: Int(point.y), buttonMask: mask)
    }

    private func magnification(in size: CGSize) -> some Gesture {
        MagnifyGesture()
            .updating($pinchAnchor) { value, state, _ in state = value.startAnchor }
            .updating($magnifyDelta) { value, state, _ in state = value.magnification }
            .onChanged { _ in finishDrag(); session.touch(down: false) }
            .onEnded { value in
                let scale = min(8, max(1, userScale * value.magnification))
                if scale <= 1.02 { resetView(); return }
                let offset = ComputerViewportTransform.anchoredPan(pan, viewport: size,
                                                                   anchor: value.startAnchor, ratio: scale / userScale)
                userScale = scale
                panMode = true
                scrollMode = false
                pan = transform(size, zoom: scale, offset: offset).offset
            }
    }

    private func finishDrag() {
        if let pixel = dragPixel {
            session.sendPointer(x: Int(pixel.x), y: Int(pixel.y), buttonMask: 0)
        }
        dragPixel = nil
        scrollTravel = 0
        panAtDragStart = nil
    }

    private func drag(in size: CGSize) -> some Gesture {
        DragGesture()
            .updating($dragging) { _, state, _ in state = true }
            .onChanged { value in
                guard magnifyDelta == 1 else { return }
                if scrollMode && session.allowsInput {
                    guard let pixel = transform(size).pixel(value.startLocation) else { return }
                    let movement = value.translation.height - scrollTravel
                    if abs(movement) >= 18 {
                        session.tap(x: Int(pixel.x), y: Int(pixel.y), buttonMask: movement < 0 ? 16 : 8)
                        scrollTravel = value.translation.height
                    }
                } else if userScale > 1 && (panMode || !session.allowsInput) {
                    let base = panAtDragStart ?? pan
                    panAtDragStart = base
                    let next = CGSize(width: base.width + value.translation.width, height: base.height + value.translation.height)
                    pan = transform(size, offset: next).offset
                } else if session.allowsInput {
                    let mapping = transform(size)
                    if dragPixel == nil {
                        guard let start = mapping.pixel(value.startLocation) else { return }
                        session.sendPointer(x: Int(start.x), y: Int(start.y), buttonMask: 1)
                    }
                    if let point = mapping.pixel(value.location, clamp: true) {
                        dragPixel = point
                        session.sendPointer(x: Int(point.x), y: Int(point.y), buttonMask: 1)
                    }
                }
            }
            .onEnded { value in
                if dragPixel != nil { dragPixel = transform(size).pixel(value.location, clamp: true) ?? dragPixel }
                finishDrag()
            }
    }
}

/// A bot's own computer from its page: the bot desktop sandbox
/// (BotDesktopStore — observe / take over / hand back, existing native VNC
/// viewer) plus any `/api/v1/computers?bot_id=` computers it is assigned.
struct BotComputerView: View {
    let bot: AgentRecord

    @ObservedObject private var desktop = BotDesktopStore.shared
    @State private var computers: [ComputerRecord] = []
    @State private var viewing: BotDesktopStatus? = nil
    /// Every computer, to find the one behind this desktop. One that several bots share has no bot on its row.
    @State private var all: [ComputerRecord] = []
    @State private var setupOpen = false

    private var own: ComputerRecord? {
        ComputerSetup.computer(behind: desktop.entry(for: bot.id)?.sandboxId, in: all)
    }

    var body: some View {
        let entry = desktop.entry(for: bot.id)
        BotDockList(title: "Computer") {
            Section("\(bot.botDisplayName)'s desktop") {
                if entry?.isLoading == true && entry?.status == nil {
                    ProgressView().frame(maxWidth: .infinity)
                } else if let status = entry?.status, status.status == .running {
                    HStack {
                        Label("Running", systemImage: "circle.fill")
                            .foregroundColor(Theme.statusSuccess)
                        Spacer()
                        Text(status.controlState.label)
                            .font(.caption)
                            .foregroundColor(Color.lookSecondary)
                    }
                    if status.wsURL != nil {
                        Button("View desktop") { viewing = status }
                    }
                    switch status.controlState {
                    case .humanControls:
                        Button("Hand back to \(bot.botDisplayName)") { Task { await desktop.handBack(botId: bot.id) } }
                    default:
                        Button("Take over") { Task { await desktop.takeOver(botId: bot.id) } }
                        if status.controlState != .humanObserving {
                            Button("Watch without pausing") { Task { await desktop.observe(botId: bot.id) } }
                        }
                    }
                } else {
                    BotNameText("\(bot.botDisplayName) has no desktop running.", size: 15, ink: "TextSecondary")
                        .foregroundColor(Color.lookSecondary)
                    Button(entry?.isProvisioning == true ? "Starting…" : "Start a desktop") {
                        Task { await desktop.provision(botId: bot.id) }
                    }
                    .disabled(entry?.isProvisioning == true)
                }
                if let error = entry?.error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .disabled(entry?.isControlActionInFlight == true)

            if own != nil {
                Section {
                    Button {
                        setupOpen = true
                        // Its status or sleep time may have changed since the screen opened.
                        Task { await readAll() }
                    } label: {
                        HStack(spacing: 12) {
                            BotGlyphTile(systemImage: "gearshape", size: 28)
                            Text("Setup").foregroundColor(Color("TextPrimary"))
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.footnote.weight(.semibold))
                                .foregroundColor(Color("TextTertiary"))
                        }
                        .contentShape(Rectangle())
                    }
                    .accessibilityIdentifier("botComputerSetup")
                }
            }
            if !computers.isEmpty {
                Section("Assigned computers") {
                    ForEach(computers) { computer in
                        NavigationLink(value: BotRoute.computer(computer)) { ComputerRowLabel(computer: computer) }
                    }
                }
            }
            Section {
                NavigationLink(value: BotRoute.computers) {
                    HStack(spacing: 12) {
                        BotGlyphTile(systemImage: "desktopcomputer", size: 28)
                        Text("All computers")
                    }
                }
            }
        }
        .refreshable {
            await reload()
            await readAll()
        }
        .task { await reload() }
        .task(id: entry?.sandboxId) { await readAll() }
        .sheet(isPresented: Binding(get: { setupOpen && own != nil }, set: { setupOpen = $0 })) {
            if let own {
                ComputerSetupSheet(computer: own, bot: bot, onChanged: { changed in
                    all = all.map { $0.id == changed.id ? changed : $0 }
                }, reload: readAll)
            }
        }
        .fullScreenCover(item: Binding(
            get: { viewing.map(IdentifiedDesktopStatus.init) },
            set: { viewing = $0?.status }
        )) { item in
            BotDesktopView(agent: bot, status: item.status)
        }
    }

    private func reload() async {
        desktop.refresh(botId: bot.id)
        computers = (try? await BotModeClient.shared.listComputers(botId: bot.id)) ?? []
    }

    /// A failed read keeps the last list.
    private func readAll() async {
        guard desktop.entry(for: bot.id)?.sandboxId?.isEmpty == false,
              let rows = try? await BotModeClient.shared.listComputers() else { return }
        all = rows
    }
}

private struct IdentifiedDesktopStatus: Identifiable {
    let status: BotDesktopStatus
    var id: String { status.sandboxId }
}
