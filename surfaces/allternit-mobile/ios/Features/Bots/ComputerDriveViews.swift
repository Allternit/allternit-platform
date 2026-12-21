import SwiftUI

// -----------------------------------------------------------------------------
// Live computer drive for ANY computer (allternit-ai src/components/
// computers/ComputerViewport.tsx + lib/computers-control.ts): the control
// lease decides who drives (`/api/v1/computers/:id/control[/take|/release]`),
// a short-lived VNC token is minted per connect (`…/ws-token`, read-only
// unless this device holds the lease — server-enforced), and the stream is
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
            computers = try await BotModeClient.shared.listComputers()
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
                .foregroundColor(Color("TextSecondary"))
            VStack(alignment: .leading, spacing: 2) {
                Text(computer.name).lineLimit(1)
                Text([computer.kindLabel, computer.os].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
            Spacer()
            Circle()
                .fill(computer.isRunning ? Theme.statusSuccess : Color("TextTertiary"))
                .frame(width: 8, height: 8)
                .accessibilityLabel(computer.isRunning ? "Running" : computer.status)
        }
    }
}

struct ComputerDriveView: View {
    let computer: ComputerRecord

    @State private var running: Bool
    @State private var lease: ComputerControlLease? = nil
    @State private var screen: BotDesktopSession? = nil
    @State private var error: String? = nil
    @State private var isBusy = false
    @State private var isFullScreen = false

    init(computer: ComputerRecord) {
        self.computer = computer
        _running = State(initialValue: computer.isRunning)
    }

    private var holdsControl: Bool {
        guard let lease else { return false }
        return lease.holder.kind == "user" && lease.holder.deviceId == BotModeClient.deviceId
    }

    var body: some View {
        VStack(spacing: 0) {
            controlBar
            ZStack {
                Color.black
                if !running {
                    FriendlyStateView(style: .offline, icon: "power", title: "\(computer.name) is off",
                                      message: "Start it to see its screen.",
                                      actionTitle: isBusy ? nil : "Start", action: isBusy ? nil : { start() })
                } else if let screen {
                    ComputerScreenCanvas(session: screen)
                } else if let error {
                    FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't connect",
                                      message: error, actionTitle: "Try again", action: { Task { await connect() } })
                } else {
                    ProgressView().tint(.white)
                }
            }
        }
        .navigationTitle(computer.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                NavigationLink { NativeDriveView(targetKind: "computer", targetId: computer.id) } label: {
                    Image(systemName: "folder")
                }
                .accessibilityLabel("Browse files, read only")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button { isFullScreen = true } label: { Image(systemName: "arrow.up.left.and.arrow.down.right") }
                    .disabled(screen == nil)
                    .accessibilityLabel("Full screen")
            }
        }
        .fullScreenCover(isPresented: $isFullScreen) {
            if let screen {
                NavigationStack {
                    VStack(spacing: 0) {
                        controlBar
                        ComputerScreenCanvas(session: screen)
                    }
                    .task { await observeControl() }
                    .navigationTitle(computer.name)
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .topBarLeading) { Button("Close") { isFullScreen = false } }
                    }
                }
            }
        }
        .task { if screen == nil { await connect() } }
        .onDisappear {
            // A full-screen presentation borrows the same live client.
            if !isFullScreen {
                screen?.stop()
                screen = nil
            }
        }
        .task(id: isFullScreen) { if !isFullScreen { await observeControl() } }
    }

    /// Both presentations monitor the same grant. A delayed renewal must
    /// never act like an explicit takeover on an older host.
    private func observeControl() async {
        var nextRenewal = Date().addingTimeInterval(45)
        while !Task.isCancelled {
            do {
                try await Task.sleep(for: .seconds(5))
                guard running, !isBusy else { continue }
                let state = try await BotModeClient.shared.controlState(computerId: computer.id)
                try Task.checkCancellation()
                guard !isBusy else { continue }
                if state.control?.holder != lease?.holder || state.control?.acquiredAt != lease?.acquiredAt {
                    lease = state.control
                    await connect(refreshLease: false)
                    nextRenewal = Date().addingTimeInterval(45)
                } else if state.guarded_renewal == true, holdsControl, let acquired = lease?.acquiredAt,
                          screen?.frame != nil, Date() >= nextRenewal {
                    try await BotModeClient.shared.takeControl(computerId: computer.id, renewing: acquired)
                    nextRenewal = Date().addingTimeInterval(45)
                }
            } catch is CancellationError {
                return
            } catch {
                guard !Task.isCancelled, holdsControl, !isBusy else { continue }
                lease = nil
                await connect(refreshLease: false)
                self.error = "Couldn’t confirm control. Watching until access is verified."
            }
        }
    }

    @ViewBuilder private var controlBar: some View {
        HStack(spacing: 10) {
            Image(systemName: holdsControl ? "hand.point.up.left.fill" : "eye")
                .foregroundColor(holdsControl ? Color("AccentPrimary") : Color("TextSecondary"))
            Text(controlLabel)
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
            Spacer()
            if running {
                if holdsControl {
                    Button("Release") { release() }.buttonStyle(.bordered)
                } else {
                    Button("Take control") { take() }.buttonStyle(.borderedProminent)
                }
            }
        }
        .font(.subheadline)
        .disabled(isBusy)
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color("BgSecondary"))
        if let error, screen != nil {
            Text(error).font(.footnote).foregroundStyle(.red).padding(.horizontal)
        }
    }

    private var controlLabel: String {
        guard running else { return "Off" }
        guard let lease else { return "Watching" }
        if holdsControl { return "Control granted" }
        return "\(lease.holder.displayLabel) is driving — view only"
    }

    private func connect(refreshLease: Bool = true) async {
        guard running else { return }
        error = nil
        do {
            if refreshLease {
                lease = try await BotModeClient.shared.controlState(computerId: computer.id).control
            }
            try Task.checkCancellation()
            let target = try ComputerScreenTarget(id: computer.id, readOnly: !holdsControl)
            screen?.stop()
            let next = BotDesktopSession(screenTarget: target)
            screen = next
            next.start()
        } catch is CancellationError {
        } catch {
            screen?.stop()
            screen = nil
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }

    private func take() {
        isBusy = true
        Task {
            defer { isBusy = false }
            do {
                try await BotModeClient.shared.takeControl(computerId: computer.id)
                await connect()
            } catch {
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private func release() {
        isBusy = true
        Task {
            defer { isBusy = false }
            do {
                try await BotModeClient.shared.releaseControl(computerId: computer.id)
                await connect()
            } catch {
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private func start() {
        isBusy = true
        Task {
            defer { isBusy = false }
            do {
                try await BotModeClient.shared.startComputer(id: computer.id)
                running = true
                await connect()
            } catch {
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }
}

/// Rendering and hit testing use the same bounded desktop rectangle.
struct ComputerViewportTransform {
    let framebuffer: CGSize
    let rect: CGRect
    let offset: CGSize

    init(framebuffer fb: CGSize, viewport size: CGSize, zoom: CGFloat, pan: CGSize) {
        framebuffer = fb
        guard fb.width > 0, fb.height > 0, size.width > 0, size.height > 0 else {
            rect = .zero
            offset = .zero
            return
        }
        let scale = min(size.width / fb.width, size.height / fb.height) * min(8, max(1, zoom))
        let w = fb.width * scale, h = fb.height * scale
        let dx = max(0, (w - size.width) / 2), dy = max(0, (h - size.height) / 2)
        let x = min(dx, max(-dx, pan.width)), y = min(dy, max(-dy, pan.height))
        offset = CGSize(width: x, height: y)
        rect = CGRect(x: (size.width - w) / 2 + x, y: (size.height - h) / 2 + y, width: w, height: h)
    }

    func pixel(_ p: CGPoint, clamp: Bool = false) -> CGPoint? {
        guard !rect.isEmpty, p.x.isFinite, p.y.isFinite, clamp || rect.contains(p) else { return nil }
        return CGPoint(
            x: max(0, min(framebuffer.width - 1, floor((p.x - rect.minX) * framebuffer.width / rect.width))),
            y: max(0, min(framebuffer.height - 1, floor((p.y - rect.minY) * framebuffer.height / rect.height)))
        )
    }
}

/// The VNC canvas: aspect-fit framebuffer, pinch zoom + pan, tap = click,
/// two-finger tap / long press = right click, drag = pointer drag, and a
/// keyboard while driving. Same mapping as BotDesktopView.
struct ComputerScreenCanvas: View {
    @ObservedObject var session: BotDesktopSession
    @State private var userScale: CGFloat = 1
    @GestureState private var magnifyDelta: CGFloat = 1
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
                    let rect = transform(geometry.size).rect
                    Image(decorative: frame, scale: 1)
                        .resizable()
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
            .overlay { overlay }
            .onChange(of: geometry.size) { _, size in
                finishDrag()
                pan = transform(size).offset
            }
            .onChange(of: dragging) { _, active in if !active { finishDrag() } }
            .onDisappear { finishDrag(); isKeyboardVisible = false }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if session.state == .live, session.frame != nil {
                HStack(spacing: 12) {
                    Button("Fit") { resetView() }.accessibilityLabel("Fit entire desktop")
                    Button {
                        finishDrag()
                        userScale = min(8, userScale * 1.5)
                        panMode = true
                        scrollMode = false
                    } label: { Image(systemName: "plus.magnifyingglass") }
                    .disabled(userScale >= 8)
                    .accessibilityLabel("Zoom in")
                    if session.allowsInput {
                        Menu {
                            Button("Drag on computer") { finishDrag(); panMode = false; scrollMode = false }
                            Button("Scroll on computer") { finishDrag(); panMode = false; scrollMode = true }
                            if userScale > 1 {
                                Button("Pan view") { finishDrag(); panMode = true; scrollMode = false }
                            }
                        } label: {
                            Text(scrollMode ? "Scroll" : (panMode ? "Pan" : "Drag"))
                        }
                        .accessibilityHint("Choose what swiping on the desktop does")
                    }
                    Spacer()
                    if session.allowsInput {
                        Button { isKeyboardVisible.toggle() } label: {
                            Image(systemName: isKeyboardVisible ? "keyboard.chevron.compact.down" : "keyboard")
                        }
                        .accessibilityLabel(isKeyboardVisible ? "Hide keyboard" : "Show keyboard")
                    }
                }
                .buttonStyle(.bordered)
                .frame(minHeight: 44)
                .padding(.horizontal, 12)
                .background(.bar)
            }
        }
    }

    @ViewBuilder
    private var overlay: some View {
        switch session.state {
        case .connecting:
            status { ProgressView().tint(.white); Text("Connecting…") }
        case .reconnecting(let attempt):
            status { ProgressView().tint(.white); Text("Reconnecting (\(attempt)/\(session.retryLimit))…") }
        case .failed(let message):
            status {
                Text("Couldn't show the screen").font(.headline)
                Text(message).font(.caption).multilineTextAlignment(.center)
                Button("Retry") { session.retry() }.buttonStyle(.borderedProminent)
            }
        case .needsCredentials(let needsUsername, let message):
            RFBCredentialsForm(needsUsername: needsUsername, message: message) { username, password in
                session.submitCredentials(username: username, password: password)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color.black.opacity(0.85))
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
            .background(Color.black.opacity(0.85))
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
            .updating($magnifyDelta) { value, state, _ in state = value.magnification }
            .onChanged { _ in finishDrag() }
            .onEnded { value in
                let scale = min(8, max(1, userScale * value.magnification))
                if scale <= 1.02 { resetView(); return }
                userScale = scale
                panMode = true
                scrollMode = false
                pan = transform(size, zoom: scale).offset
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
                            .foregroundColor(Color("TextSecondary"))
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
                        .foregroundColor(Color("TextSecondary"))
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
        .refreshable { await reload() }
        .task { await reload() }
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
}

private struct IdentifiedDesktopStatus: Identifiable {
    let status: BotDesktopStatus
    var id: String { status.sandboxId }
}
