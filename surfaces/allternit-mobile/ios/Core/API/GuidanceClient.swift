import Foundation
import SwiftUI

enum GuidanceMode: String, Codable, CaseIterable, Identifiable, Sendable {
    case full, lean, auto
    var id: String { rawValue }
    var label: String { rawValue.capitalized }
}

/// Strict V1 decoding: optional diagnostics can grow, unknown required values cannot.
struct GuidanceStateV1: Decodable, Sendable {
    enum Profile: String, Decodable, Sendable { case full, lean }
    enum Status: String, Decodable, Sendable { case active, pending, unsupported }
    enum Context: String, Decodable, Sendable { case fresh, retained, external }
    let version: Int
    let requested: GuidanceMode
    let effective: Profile
    let status: Status
    let revision: Int
    let reason: String
    let context: Context
    let pending: GuidanceMode?
    let nextAction: String?
    let actualHarness: String?
}

struct GuidanceTarget: Sendable {
    let baseURL: URL
    let sessionId: String
    let directory: String
    var key: String { "\(baseURL)|\(sessionId)|\(directory)" }

    func state(mode: GuidanceMode? = nil, revision: Int? = nil) async throws -> GuidanceStateV1 {
        let api = APIClient(baseURL: baseURL, tokenProvider: { try await AuthManager.shared.getToken() })
        let safe = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_.~"))
        let id = sessionId.addingPercentEncoding(withAllowedCharacters: safe) ?? ""
        let dir = directory.addingPercentEncoding(withAllowedCharacters: safe) ?? ""
        struct Patch: Encodable { let mode: GuidanceMode; let expectedRevision: Int? }
        let body = try mode.map { try JSONEncoder().encode(Patch(mode: $0, expectedRevision: revision)) }
        let (data, status) = try await RuntimeRaw.send(api, path: "v1/session/\(id)/guidance?directory=\(dir)",
                                                     method: mode == nil ? "GET" : "PATCH", body: body)
        guard (200..<300).contains(status) else {
            throw RuntimeRaw.error(status: status, data: data,
                                   fallback: status == 409 ? "Guidance changed elsewhere. Refresh and retry" : "Guidance unavailable")
        }
        let value = try JSONDecoder().decode(GuidanceStateV1.self, from: data)
        guard value.version == 1, value.revision >= 0, !value.reason.isEmpty else {
            throw GuidanceFailure("Guidance unavailable: unsupported response")
        }
        return value
    }
}

struct GuidanceFailure: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

/// A draft is explicitly labelled as such. Only a server response reports applied state.
@MainActor final class GuidanceDraft: ObservableObject {
    static let shared = GuidanceDraft()
    private(set) var isExplicit = false
    /// Carries the direct computer/folder through Code's fresh-view recreation.
    var nextDirectTarget: GuidanceTarget?
    @Published var mode: GuidanceMode {
        didSet { isExplicit = true; UserDefaults.standard.set(mode.rawValue, forKey: "guidance.next-session") }
    }
    /// Full is the runtime's default, so it needs no confirmation before the first prompt.
    func choose(_ value: GuidanceMode) {
        if value == .full { useDefault() } else { mode = value }
    }
    func useDefault() {
        mode = .full
        isExplicit = false
        UserDefaults.standard.removeObject(forKey: "guidance.next-session")
    }
    private init() {
        let stored = UserDefaults.standard.string(forKey: "guidance.next-session")
        mode = GuidanceMode(rawValue: stored ?? "") ?? .full
        isExplicit = stored != nil
    }
}

@MainActor final class GuidanceStore: ObservableObject {
    @Published private(set) var state: GuidanceStateV1?
    @Published private(set) var error: String?
    @Published private(set) var busy = false
    /// The last choice did not go through. Stays until the next choice or retry.
    @Published private(set) var failed = false
    private var target: GuidanceTarget?
    private var generation = UUID()
    private var applied = Set<String>()
    var currentTarget: GuidanceTarget? { target }

    func reset() {
        generation = UUID(); target = nil; state = nil; error = nil; busy = false; failed = false
    }

    func unavailable(_ message: String) { reset(); error = message }

    /// "Try again": the failed choice is dropped, so the next read says what is really set.
    func clearFailure() { failed = false; error = nil }

    func refresh(_ value: GuidanceTarget) async {
        if target?.key != value.key { reset(); target = value }
        guard !busy else { return }
        await request(mode: nil)
    }

    func select(_ mode: GuidanceMode) async {
        // A choice waits for the status read in flight instead of being dropped.
        while busy { do { try await Task.sleep(for: .milliseconds(50)) } catch { return } }
        await request(mode: mode)
    }

    private func request(mode: GuidanceMode?) async {
        guard let target, !busy else { return }
        let token = generation
        busy = true
        defer { if token == generation { busy = false } }
        do {
            let result = try await target.state(mode: mode, revision: mode == nil ? nil : state?.revision)
            try Task.checkCancellation()
            guard token == generation else { return }
            guard result.revision >= (state?.revision ?? 0) else { throw GuidanceFailure("Guidance unavailable: stale response") }
            state = result
            if mode != nil || !failed { error = nil; failed = false }
        } catch is CancellationError { } catch {
            guard token == generation else { return }
            if mode != nil { failed = true }
            if mode != nil || !failed { self.error = error.localizedDescription }
        }
    }

    /// Called before the first prompt. Failure blocks the prompt, and retries the same session.
    func initialize(_ value: GuidanceTarget, mode: GuidanceMode) async throws {
        guard !applied.contains(value.key) else { return }
        // Never race the mounted control's GET/PATCH against startup.
        while busy { try await Task.sleep(for: .milliseconds(50)) }
        try Task.checkCancellation()
        if target?.key != value.key { reset(); target = value }
        let token = generation
        busy = true
        defer { if token == generation { busy = false } }
        do {
            let current = try await value.state()
            let result: GuidanceStateV1
            if current.status == .active && current.requested == mode && current.pending == nil {
                result = current
            } else {
                result = try await value.state(mode: mode, revision: current.revision)
            }
            try Task.checkCancellation()
            guard token == generation else { throw CancellationError() }
            state = result
            guard result.status == .active, result.requested == mode, result.pending == nil,
                  result.context != .external, (mode == .auto || result.effective.rawValue == mode.rawValue) else {
                throw GuidanceFailure("Guidance is not active yet. Resolve the pending change or start a new session.")
            }
            state = result; error = nil; applied.insert(value.key)
        } catch {
            if token == generation { self.error = "Guidance unavailable. \(error.localizedDescription)" }
            throw error
        }
    }
}

/// What the composer says about Guidance (web twin: allternit-ai `guidanceView`).
/// The tag never names a mode as running before the computer confirms it.
struct GuidanceDisplay: Equatable {
    enum Action: Equatable {
        case newChat, retry
        var label: String { self == .newChat ? "Start new chat" : "Try again" }
    }
    var mode: GuidanceMode? = nil
    var value: String
    /// nil on Full, so the composer stays clean.
    var tag: String? = nil
    /// The tag's short form, for the narrow Code prompt.
    var shortTag: String? = nil
    var note: String? = nil
    var disabled = false
    var action: Action? = nil

    static func draft(_ mode: GuidanceMode) -> GuidanceDisplay {
        let tag = mode == .full ? nil : mode.label
        return GuidanceDisplay(mode: mode, value: mode.label, tag: tag, shortTag: tag)
    }

    static func live(_ state: GuidanceStateV1?, error: String?, failed: Bool) -> GuidanceDisplay {
        guard let state else {
            guard let error else { return GuidanceDisplay(value: "…", disabled: true) }
            return GuidanceDisplay(value: "Unavailable", tag: failed ? "Guidance not changed" : nil, shortTag: failed ? "Not changed" : nil,
                                   note: failed ? error : "Can't check right now", disabled: true, action: .retry)
        }
        if state.status == .unsupported {
            return GuidanceDisplay(value: "Off", note: "\(state.actualHarness ?? "This agent") uses its own instructions", disabled: true)
        }
        let wanted = state.pending ?? state.requested
        var display = GuidanceDisplay.draft(wanted)
        let runs = wanted == .auto || state.effective.rawValue == wanted.rawValue
        if state.status == .pending || state.pending != nil || !runs {
            let newChat = state.nextAction != "wait"
            display.tag = newChat ? "\(wanted.label) in a new chat" : "\(wanted.label) after this reply"
            display.shortTag = "\(wanted.label) next"
            display.note = newChat ? "\(wanted.label) starts in a new chat" : "Changes after this reply"
            display.action = newChat ? .newChat : nil
        } else if state.effective == .lean, state.context == .retained {
            display.note = "Earlier instructions stay in this chat"
        }
        if failed {
            display.tag = "Guidance not changed"
            display.shortTag = "Not changed"
            display.note = error
        } else if error != nil, display.action == nil {
            display.note = "Can't check right now"
            display.action = .retry
        }
        return display
    }
}

extension GuidanceMode {
    var summary: String {
        switch self {
        case .full: return "Detailed instructions and every tool"
        case .lean: return "Short instructions, for top models"
        case .auto: return "Chooses for you. Uses Full for now"
        }
    }
}

/// The chat whose Guidance the composer below shows. ChatView sets it with
/// `.guidance(_:onNewChat:)`; without one, a composer edits the next chat's draft.
struct GuidanceHost {
    let viewModel: ChatViewModel
    var onNewChat: (() -> Void)? = nil
}

private struct GuidanceHostKey: EnvironmentKey {
    static var defaultValue: GuidanceHost? { nil }
}

extension EnvironmentValues {
    var guidanceHost: GuidanceHost? {
        get { self[GuidanceHostKey.self] }
        set { self[GuidanceHostKey.self] = newValue }
    }
}

extension View {
    /// Shares the chat's Guidance with its composer and keeps it fresh.
    func guidance(_ viewModel: ChatViewModel, onNewChat: (() -> Void)?) -> some View {
        environment(\.guidanceHost, GuidanceHost(viewModel: viewModel, onNewChat: onNewChat))
            .task(id: viewModel.currentSessionId) {
                while !Task.isCancelled {
                    await viewModel.refreshGuidance()
                    do { try await Task.sleep(for: .seconds(3)) } catch { return }
                }
            }
    }
}

struct GuidanceActions {
    let display: GuidanceDisplay
    let choose: (GuidanceMode) -> Void
    let runAction: () -> Void
}

/// Reads the host's chat, or the next chat's draft, and redraws when it changes.
struct GuidanceReader<Content: View>: View {
    let host: GuidanceHost?
    @ViewBuilder let content: (GuidanceActions) -> Content

    var body: some View {
        if let host {
            Live(host: host, viewModel: host.viewModel, store: host.viewModel.guidance, content: content)
        } else {
            Draft(content: content)
        }
    }

    private struct Draft: View {
        @ObservedObject private var draft = GuidanceDraft.shared
        let content: (GuidanceActions) -> Content
        init(content: @escaping (GuidanceActions) -> Content) { self.content = content }
        var body: some View {
            content(GuidanceActions(display: .draft(draft.mode), choose: { draft.choose($0) }, runAction: {}))
        }
    }

    private struct Live: View {
        let host: GuidanceHost
        @ObservedObject var viewModel: ChatViewModel
        @ObservedObject var store: GuidanceStore
        let content: (GuidanceActions) -> Content
        /// A new chat can't start during a reply, so the button isn't offered then.
        private var current: GuidanceDisplay {
            var display = GuidanceDisplay.live(store.state, error: store.error, failed: store.failed)
            if display.action == .newChat, viewModel.isStreaming || viewModel.isCreatingSession { display.action = nil }
            return display
        }
        var body: some View {
            if viewModel.currentSessionId == nil {
                Draft(content: content)
            } else {
                let display = current
                content(GuidanceActions(
                    display: display,
                    choose: { mode in Task { await viewModel.selectGuidance(mode) } },
                    runAction: {
                        switch display.action {
                        case .newChat: if let mode = display.mode { viewModel.startNewGuidanceSession(mode: mode, navigate: host.onNewChat) }
                        case .retry:
                            store.clearFailure()
                            Task { await viewModel.refreshGuidance() }
                        case nil: break
                        }
                    }
                ))
            }
        }
    }
}

/// Full · Lean · Auto, the one-line note, and its action.
struct GuidanceOptions: View {
    let host: GuidanceHost?
    /// After a pick, or after "Start new chat".
    let onDone: (_ startedNewChat: Bool) -> Void

    var body: some View {
        GuidanceReader(host: host) { guidance in
            VStack(alignment: .leading, spacing: 10) {
                PlusGroup {
                    ForEach(Array(GuidanceMode.allCases.enumerated()), id: \.element) { index, mode in
                        if index > 0 { PlusDivider() }
                        Button {
                            Haptics.selection()
                            guidance.choose(mode)
                            onDone(false)
                        } label: {
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(mode.label)
                                        .font(.system(size: 15, weight: .medium))
                                        .foregroundColor(Color("TextPrimary"))
                                    Text(mode.summary)
                                        .font(.system(size: 12))
                                        .foregroundColor(Color("TextSecondary"))
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Spacer(minLength: 8)
                                if mode == guidance.display.mode {
                                    Image(systemName: "checkmark")
                                        .font(.system(size: 14, weight: .semibold))
                                        .foregroundColor(Color("TextPrimary"))
                                }
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 11)
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(guidance.display.disabled)
                        .opacity(guidance.display.disabled ? 0.5 : 1)
                        .accessibilityAddTraits(mode == guidance.display.mode ? [.isSelected] : [])
                    }
                }
                if let note = guidance.display.note {
                    Text(note)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 6)
                }
                if let action = guidance.display.action {
                    Button {
                        Haptics.light()
                        guidance.runAction()
                        if action == .newChat { onDone(true) }
                    } label: {
                        Text(action.label)
                            .font(.system(size: 14, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }
}

/// "Guidance · Full ›" in the + sheet, under Permission.
struct GuidancePlusRow: View {
    let host: GuidanceHost
    let action: () -> Void
    var body: some View {
        GuidanceReader(host: host) { guidance in
            PlusRow(icon: "gauge.with.dots.needle.33percent", title: "Guidance", value: guidance.display.value, chevron: true, testId: "plus-sheet-guidance", action: action)
        }
    }
}

/// The composer's small tag. Hidden on Full; `always` keeps the icon where the
/// composer's + opens no sheet (the Code home).
struct GuidanceTag: View {
    var always = false
    var short = false
    var tint = Color("TextSecondary")
    @Environment(\.guidanceHost) private var host
    @State private var presented = false

    var body: some View {
        GuidanceReader(host: host) { guidance in
            let tag = short ? guidance.display.shortTag : guidance.display.tag
            if tag != nil || always {
                Button {
                    Haptics.light()
                    presented = true
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "gauge.with.dots.needle.33percent").font(.system(size: 15))
                        if let tag { Text(tag).font(.system(size: 12, weight: .medium)).lineLimit(1).truncationMode(.tail) }
                    }
                    .foregroundColor(tint)
                    .padding(.horizontal, 6)
                    .frame(minWidth: 40, minHeight: short ? 40 : 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Guidance: \(guidance.display.tag ?? guidance.display.value)")
                .accessibilityIdentifier("composer-guidance")
            }
        }
        .sheet(isPresented: $presented) {
            VStack(spacing: 14) {
                Text("Guidance")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityAddTraits(.isHeader)
                GuidanceOptions(host: host) { _ in presented = false }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .padding(.top, 24)
            .background(Color("BgPrimary"))
            .presentationDetents([.medium])
            .presentationDragIndicator(.visible)
        }
    }
}
