import SwiftUI
import UIKit
import Combine

enum NativeDeleteContext {
    @TaskLocal static var isUserInitiated = false
    @TaskLocal static var hasCancellationWindow = false
    @TaskLocal static var originatingIdentity: String?
    static func checkBinding() async throws {
        guard let originatingIdentity else { return }
        guard await MainActor.run(body: { NativeProjectRuntimeIdentity.current == originatingIdentity }) else { throw CancellationError() }
    }
}

/// Token consumption is independent of view lifetime. A cancelled or already
/// consumed hold can never commit, even when an old UI callback arrives late.
@MainActor
final class NativeDeleteIntentGate {
    private var pending: UUID?
    func begin() -> UUID? {
        guard pending == nil else { return nil }
        let token = UUID(); pending = token; return token
    }
    func consume(_ token: UUID) -> Bool {
        guard pending == token else { return false }
        pending = nil; return true
    }
    func isPending(_ token: UUID) -> Bool { pending == token }
    func cancel(_ token: UUID) { if pending == token { pending = nil } }
}

/// One-use deferred intent. It can cancel before any local/server side effect.
@MainActor
final class NativeDeferredDeleteIntent {
    let identity: String
    let deadline: Date
    private var pending = true
    init(identity: String, deadline: Date) { self.identity = identity; self.deadline = deadline }
    func cancel() { pending = false }
    func consume(identity: String, now: Date) -> Bool {
        guard pending else { return false }
        guard self.identity == identity else { pending = false; return false }
        guard now >= deadline else { return false }
        pending = false; return true
    }
}

/// A single native confirmation gate, including actions originating in menus/alerts.
/// The action is consumed before dismissal; leaving/cancelling never executes it.
@MainActor
final class NativeDeleteCenter: ObservableObject {
    static let shared = NativeDeleteCenter()
    struct UndoEntry: Identifiable {
        let id = UUID()
        let receipt: NativeTrashReceipt
        let account: String?
        let restore: () async throws -> Void
    }
    struct DeferredEntry: Identifiable {
        let id = UUID()
        let label: AnyView
        let intent: NativeDeferredDeleteIntent
        let action: () -> Void
    }
    @Published private(set) var deferred: [DeferredEntry] = [] { didSet { updateToast() } }
    private var deferredTasks: [UUID: Task<Void, Never>] = [:]
    private var contextObserver: AnyCancellable?
    private var backgroundObserver: AnyCancellable?

    init() {
        contextObserver = Publishers.MergeMany([
            AuthManager.shared.objectWillChange.eraseToAnyPublisher(),
            EnvironmentStore.shared.objectWillChange.eraseToAnyPublisher(),
            RuntimeRelayStore.shared.objectWillChange.eraseToAnyPublisher(),
            InstanceStore.shared.objectWillChange.eraseToAnyPublisher()
        ]).receive(on: RunLoop.main).sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.cancelChangedContext() }
        }
        backgroundObserver = NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification).sink { [weak self] _ in
            Task { @MainActor [weak self] in self?.cancelAllDeferred() }
        }
    }
    func deferAction(label: AnyView, action: @escaping () -> Void) {
        let entry = DeferredEntry(label: label, intent: NativeDeferredDeleteIntent(identity: NativeProjectRuntimeIdentity.current, deadline: Date().addingTimeInterval(10)), action: action)
        deferred.append(entry)
        message = nil
        deferredTasks[entry.id] = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(10)) } catch { return }
            guard let self else { return }
            guard UIApplication.shared.applicationState == .active,
                  entry.intent.consume(identity: NativeProjectRuntimeIdentity.current, now: Date()) else {
                self.cancel(entry); return
            }
            self.deferred.removeAll { $0.id == entry.id }
            self.deferredTasks.removeValue(forKey: entry.id)
            self.message = "Undo window ended."
            NativeDeleteContext.$isUserInitiated.withValue(true) {
                NativeDeleteContext.$hasCancellationWindow.withValue(true) {
                    NativeDeleteContext.$originatingIdentity.withValue(entry.intent.identity) { entry.action() }
                }
            }
        }
    }
    func cancel(_ entry: DeferredEntry) {
        entry.intent.cancel()
        deferredTasks.removeValue(forKey: entry.id)?.cancel()
        deferred.removeAll { $0.id == entry.id }
    }
    private func cancelChangedContext() {
        for entry in deferred where entry.intent.identity != NativeProjectRuntimeIdentity.current { cancel(entry) }
    }
    private func cancelAllDeferred() { for entry in deferred { cancel(entry) } }

    @Published var entries: [UndoEntry] = [] { didSet { updateToast() } }
    @Published var busy = false { didSet { updateToast() } }
    @Published var deleting = 0 { didSet { updateToast() } }
    @Published var message: String? {
        didSet {
            updateToast()
            if let message { UIAccessibility.post(notification: .announcement, argument: message) }
        }
    }
    private var toastWindow: UIWindow?
    private var expiryTasks: [UUID: Task<Void, Never>] = [:]

    /// A small, non-key window keeps Undo reachable above existing sheets.
    /// It covers only the measured banner, leaving the rest of the app interactive.
    private func updateToast() {
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState == .foregroundActive }) else { return }
        guard !entries.isEmpty || !deferred.isEmpty || busy || deleting > 0 || message != nil else {
            toastWindow?.isHidden = true; toastWindow = nil; return
        }
        let window = toastWindow ?? UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: NativeDeleteFeedback())
        host.view.backgroundColor = .clear
        window.rootViewController = host
        window.backgroundColor = .clear
        window.windowLevel = .alert + 1
        let bounds = scene.coordinateSpace.bounds
        let size = host.sizeThatFits(in: CGSize(width: bounds.width, height: bounds.height * 0.45))
        let bottom = scene.windows.first(where: \.isKeyWindow)?.safeAreaInsets.bottom ?? 0
        window.frame = CGRect(x: 0, y: bounds.height - bottom - min(size.height, bounds.height * 0.45) - 8,
                              width: bounds.width, height: min(size.height, bounds.height * 0.45))
        window.isHidden = false
        toastWindow = window
    }
    private var confirmation: UIViewController?
    private let gate = NativeDeleteIntentGate()

    func confirm(label: AnyView, irreversible: Bool = false, action: @escaping () -> Void) {
        guard confirmation == nil else { return }
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene })
            .first(where: { $0.activationState == .foregroundActive }),
              var presenter = scene.windows.first(where: \.isKeyWindow)?.rootViewController else { return }
        while let next = presenter.presentedViewController { presenter = next }
        // UIKit alert buttons are dismissing when their action runs. Wait for that transition.
        guard let token = gate.begin() else { return }
        let context = NativeProjectRuntimeIdentity.current
        let controller = UIHostingController(rootView: NativeDeleteConfirmation(label: label, irreversible: irreversible, confirm: { [weak self] in
            guard let self, self.gate.consume(token) else { return }
            let controller = self.confirmation
            self.confirmation = nil
            controller?.dismiss(animated: false) {
                Task { @MainActor in
                    guard context == NativeProjectRuntimeIdentity.current else { return }
                    if irreversible {
                        NativeDeleteContext.$isUserInitiated.withValue(true) {
                            NativeDeleteContext.$originatingIdentity.withValue(context) { action() }
                        }
                    }
                    else { self.deferAction(label: label, action: action) }
                }
            }
        }, cancel: { [weak self] in
            guard let self, self.gate.consume(token) else { return }
            self.confirmation?.dismiss(animated: false)
            self.confirmation = nil
        }))
        controller.modalPresentationStyle = .pageSheet
        controller.isModalInPresentation = true
        if let sheet = controller.sheetPresentationController { sheet.detents = [.medium()] }
        confirmation = controller
        if let parent = presenter.presentingViewController, presenter is UIAlertController || presenter.isBeingDismissed {
            let present = { [weak self] in
                guard self?.gate.isPending(token) == true else { return }
                parent.present(controller, animated: false)
            }
            if presenter.isBeingDismissed, let transition = presenter.transitionCoordinator {
                transition.animate(alongsideTransition: nil) { _ in present() }
            } else { presenter.dismiss(animated: false, completion: present) }
        } else {
            presenter.present(controller, animated: false)
        }
    }

    func receive(_ receipt: NativeTrashReceipt, restore: @escaping () async throws -> Void) {
        guard !NativeDeleteContext.hasCancellationWindow else {
            if let purge = NativeTrashReceipt.date(receipt.purge_at), purge > Date() {
                message = "Deleted. Available in Recently deleted until \(purge.formatted(date: .abbreviated, time: .omitted))."
            } else { message = "Deleted. Check Recently deleted for supported items." }
            return
        }
        guard let deadline = receipt.undoDeadline, deadline > Date() else { return }
        let entry = UndoEntry(receipt: receipt, account: AuthManager.shared.currentUserId, restore: restore)
        entries.append(entry)
        expiryTasks[entry.id] = Task { [weak self] in
            let delay = max(0, deadline.timeIntervalSinceNow)
            try? await Task.sleep(for: .seconds(delay))
            guard !Task.isCancelled else { return }
            self?.entries.removeAll { $0.id == entry.id }
            self?.expiryTasks.removeValue(forKey: entry.id)
        }
        message = nil
    }
    func undo(_ entry: UndoEntry) async {
        guard !busy, entry.receipt.undoDeadline.map({ $0 > Date() }) == true else { return }
        guard entry.account == AuthManager.shared.currentUserId else {
            message = "Switch back to the account that deleted this item."
            return
        }
        busy = true
        defer { busy = false }
        do {
            try await entry.restore()
            expiryTasks.removeValue(forKey: entry.id)?.cancel()
            entries.removeAll { $0.id == entry.id }
            message = "Restored. Refresh the original list to see the item."
            NotificationCenter.default.post(name: .historyMutated, object: nil)
            ProjectStore.shared.fetchProjectsIfNeeded(force: true)
        } catch { message = "Couldn't restore. \(FriendlyErrorMessage.from(error)). Retry in Recently deleted." }
    }
}

private struct NativeDeleteConfirmation: View {
    let label: AnyView
    let irreversible: Bool
    let confirm: () -> Void
    let cancel: () -> Void
    @Environment(\.scenePhase) private var scenePhase
    var body: some View {
        VStack(spacing: 20) {
            label.font(.headline)
            Text(irreversible ? "This action can't be undone." : "After holding, you have 10 seconds to Undo before anything is deleted. Recently deleted is available only for supported items.")
                .font(.subheadline).foregroundStyle(.secondary)
            ACIHoldButton(title: irreversible ? "Hold to confirm · can't undo" : "Hold to delete", danger: true, action: confirm)
            Button("Cancel", action: cancel).frame(minHeight: 44)
        }
        .padding(24)
        .background(Color("BgPrimary"))
        .onAppear { if scenePhase != .active { cancel() } }
        .onChange(of: scenePhase) { _, phase in if phase != .active { cancel() } }
    }
}

/// These initializers still return real Buttons, so native alerts/context menus
/// recognize them. Their action only opens the common hold gate.
extension Button {
    @MainActor init(holdRole role: ButtonRole?, irreversible: Bool = false, action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        let content = label()
        self.init(role: role, action: {
            NativeDeleteCenter.shared.confirm(label: AnyView(content), irreversible: irreversible, action: action)
        }, label: { content })
    }
}
extension Button where Label == Text {
    @MainActor init(holdTitle title: String, role: ButtonRole? = .destructive, irreversible: Bool = false, action: @escaping () -> Void) {
        self.init(role: role, action: {
            NativeDeleteCenter.shared.confirm(label: AnyView(Text(title)), irreversible: irreversible, action: action)
        }, label: { Text(title) })
    }
}

struct NativeDeleteFeedback: View {
    @ObservedObject private var center = NativeDeleteCenter.shared
    @ObservedObject private var auth = AuthManager.shared
    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            VStack(spacing: 8) {
                if center.busy { ProgressView("Restoring…") }
                if center.deleting > 0 { ProgressView("Deleting…") }
                ForEach(center.deferred.filter { $0.intent.identity == NativeProjectRuntimeIdentity.current }) { entry in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            entry.label.font(.footnote).lineLimit(2)
                            Text("Not deleted yet").font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Undo") { center.cancel(entry) }.frame(minWidth: 44, minHeight: 44)
                        ProgressView(value: max(0, min(10, entry.intent.deadline.timeIntervalSince(context.date))), total: 10)
                            .frame(width: 36).accessibilityLabel("Cancellation time remaining")
                    }
                }
                ForEach(center.entries.filter { $0.account == auth.currentUserId && $0.receipt.undoDeadline.map { $0 > context.date } == true }) { entry in
                    HStack {
                        Text("Deleted \(entry.receipt.name)").lineLimit(2)
                        Spacer()
                        Button("Undo") { Task { await center.undo(entry) } }.disabled(center.busy || center.deleting > 0)
                            .frame(minWidth: 44, minHeight: 44)
                        if let date = entry.receipt.undoDeadline {
                            ProgressView(value: max(0, min(10, date.timeIntervalSince(context.date))), total: 10)
                                .frame(width: 36).accessibilityLabel("Undo time remaining")
                        }
                    }
                }
                if let message = center.message {
                    HStack {
                        Text(message).accessibilityAddTraits(.updatesFrequently)
                        Button("Dismiss") { center.message = nil }.frame(minHeight: 44)
                    }
                }
            }
            .font(.footnote)
            .padding(center.entries.isEmpty && center.deferred.isEmpty && center.message == nil ? 0 : 12)
            .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 14))
            .padding(.horizontal, 16)
        }
    }
}

struct NativeRecentlyDeletedView: View {
    @ObservedObject private var auth = AuthManager.shared
    @State private var client: APIClient?
    @State private var items: [NativeTrashItem] = []
    @State private var cursor: String?
    @State private var complete = false
    @State private var warnings: [String] = []
    @State private var loading = false
    @State private var loaded = false
    @State private var loadGeneration = 0
    @State private var error: String?
    var body: some View {
        List {
            Section { Text("Supported items stay here for up to 30 days. Permanently deleting them can't be undone.") }
            if loading { ProgressView("Loading Recently deleted…") }
            if let error { Section { Text(error).foregroundStyle(Theme.statusError); Button("Retry") { Task { await load() } } } }
            ForEach(warnings, id: \.self) { Text($0).foregroundStyle(Theme.statusWarning) }
            if loaded && items.isEmpty && error == nil {
                Text(complete ? "Recently deleted is empty." : "No deleted items from the available sources.")
            }
            ForEach(items, id: \.key) { item in
                VStack(alignment: .leading, spacing: 8) {
                    Text(item.name).font(.headline)
                    Text("\(item.kind) · Removed after \(item.purge_at)").font(.caption).foregroundStyle(.secondary)
                    Button("Restore") { Task { await mutate(item, restore: true) } }.frame(minHeight: 44)
                    ACIHoldButton(title: "Hold to delete now · can't undo", danger: true, disabled: loading) {
                        Task { await mutate(item, restore: false) }
                    }
                }
            }
            if cursor != nil { Button("Load more") { Task { await load(more: true) } }.disabled(loading) }
            Section {
                ACIHoldButton(title: "Hold to empty · can't undo", danger: true, disabled: !complete || loading || cursor != nil || items.isEmpty) {
                    Task {
                        guard !loading, UIApplication.shared.applicationState == .active, let client else { return }
                        loading = true
                        do { try await client.delete(path: "trash"); loading = false; await load() }
                        catch { self.error = "Empty may have partially completed. \(FriendlyErrorMessage.from(error))"; loading = false; await load(keepError: true) }
                    }
                }
                if !complete { Text("Empty is unavailable until every source is reachable.").font(.footnote) }
            }
        }
        .navigationTitle("Recently deleted")
        .disabled(loading)
        .task { client = await APIClient.shared.pinned(); await load() }
        .onChange(of: auth.currentUserId) { _, _ in
            loadGeneration += 1; loading = false
            items = []; warnings = []; cursor = nil; complete = false; loaded = false; error = nil
            Task { client = await APIClient.shared.pinned(); await load() }
        }
        .refreshable { await load() }
    }
    private func load(more: Bool = false, keepError: Bool = false) async {
        guard !loading, let client else { return }
        loading = true
        let account = auth.currentUserId
        loadGeneration += 1
        let generation = loadGeneration
        if !keepError { error = nil }
        defer { if generation == loadGeneration { loading = false } }
        do {
            let suffix = more ? cursor.map { "?cursor=" + projectsPathComponent($0) } ?? "" : ""
            let page: NativeTrashPage = try await client.get(path: "trash" + suffix)
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            if more {
                let keys = Set(items.map(\.key))
                items += page.items.filter { !keys.contains($0.key) }
                complete = complete && page.complete
            } else { items = page.items; complete = page.complete; warnings = [] }
            warnings = Array(Set(warnings + (page.warnings ?? []))).sorted()
            cursor = page.next_cursor
            loaded = true
        } catch {
            if account == auth.currentUserId, generation == loadGeneration { self.error = FriendlyErrorMessage.from(error); complete = false }
        }
    }
    private func mutate(_ item: NativeTrashItem, restore: Bool) async {
        guard !loading, let client else { return }
        guard restore || UIApplication.shared.applicationState == .active else { return }
        loading = true
        do {
            if restore { try await client.post(path: item.path + "/restore") }
            else { try await client.delete(path: item.path) }
            loading = false
            NotificationCenter.default.post(name: .historyMutated, object: nil)
            await load()
        } catch { self.error = FriendlyErrorMessage.from(error); loading = false }
    }
}
