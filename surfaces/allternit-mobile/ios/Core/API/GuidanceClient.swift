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

    var detail: String {
        ["Requested: \(requested.label)", "Effective: \(effective.rawValue.capitalized)",
         "Status: \(status.rawValue)", pending.map { "Pending: \($0.label)" },
         "Context: \(context.rawValue)", "Reason: \(reason)",
         nextAction.map { "Next action: \($0)" }, actualHarness.map { "Harness: \($0)" }]
            .compactMap { $0 }.joined(separator: " · ")
    }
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
    private var target: GuidanceTarget?
    private var generation = UUID()
    private var applied = Set<String>()
    var currentTarget: GuidanceTarget? { target }

    func reset() {
        generation = UUID(); target = nil; state = nil; error = nil; busy = false
    }

    func unavailable(_ message: String) { reset(); error = message }

    func refresh(_ value: GuidanceTarget) async {
        if target?.key != value.key { reset(); target = value }
        guard !busy else { return }
        await request(mode: nil)
    }

    func select(_ mode: GuidanceMode) async { await request(mode: mode) }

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
            state = result; error = nil
        } catch is CancellationError { } catch {
            guard token == generation else { return }
            self.error = "Guidance unavailable. \(error.localizedDescription)"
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

struct GuidanceInitialPicker: View {
    @ObservedObject private var draft = GuidanceDraft.shared
    var body: some View {
        Menu {
            ForEach(GuidanceMode.allCases) { mode in
                Button(mode.label) { draft.mode = mode }
            }
            Button("Use runtime default (Full)") { draft.useDefault() }
        } label: {
            Label("Next session Guidance: \(draft.mode.label)", systemImage: "slider.horizontal.3")
                .font(.system(size: 13))
        }
        .accessibilityHint("Explicit choices are confirmed on the computer before the first prompt. Permissions are separate.")
    }
}

struct GuidanceControl: View {
    @ObservedObject var viewModel: ChatViewModel
    @ObservedObject var store: GuidanceStore
    var onNewChat: (() -> Void)? = nil
    @State private var presented = false
    var body: some View {
        Button { presented = true } label: {
            HStack {
                Text("Guidance")
                Spacer()
                Text(viewModel.currentSessionId == nil ? "Next session" : store.error != nil ? "Unavailable" : store.state.map { "\($0.requested.label) · \($0.status.rawValue)" } ?? "Unavailable")
                Image(systemName: "chevron.right")
            }
            .font(.system(size: 13))
            .foregroundStyle(Color("TextSecondary"))
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .accessibilityLabel("Session Guidance")
        .sheet(isPresented: $presented) {
            NavigationStack {
                Form {
                    if viewModel.currentSessionId == nil {
                        GuidanceInitialPicker()
                        Text("Draft for the next native session. Auto uses Full until evaluation evidence permits Lean.")
                    } else {
                        ForEach(GuidanceMode.allCases) { mode in
                            Button(mode.label) { Task { await viewModel.selectGuidance(mode) } }
                                .disabled(store.busy || store.state == nil || store.state?.status == .unsupported)
                                .accessibilityLabel("Guidance \(mode.label)")
                        }
                    }
                    if store.busy { ProgressView("Reading Guidance") }
                    if let state = store.state { Text(state.detail).font(.footnote) }
                    if let state = store.state, state.pending != nil || state.nextAction == "new_session" {
                        Button("New session with \((state.pending ?? state.requested).label) Guidance") {
                            viewModel.startNewGuidanceSession(mode: state.pending ?? state.requested, navigate: onNewChat)
                            presented = false
                        }
                        .disabled(store.busy || viewModel.isStreaming || viewModel.isCreatingSession)
                        Text("Opens a fresh session in this folder. This conversation stays in history.").font(.footnote)
                    }
                    if let error = store.error { Text(error).foregroundStyle(.red) }
                    Button("Refresh / Retry") { Task { await viewModel.refreshGuidance() } }
                        .disabled(store.busy)
                    Text("Guidance does not change permissions. Retained context keeps earlier instructions. Pending changes may require a new session.")
                        .font(.footnote)
                }
                .navigationTitle("Guidance")
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { presented = false } } }
            }
        }
        .task(id: viewModel.currentSessionId) {
            while !Task.isCancelled {
                await viewModel.refreshGuidance()
                do { try await Task.sleep(for: .seconds(3)) } catch { return }
            }
        }
    }
}
