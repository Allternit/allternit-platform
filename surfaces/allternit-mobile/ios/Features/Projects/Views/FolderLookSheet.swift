import SwiftUI
import UIKit

/// Cover presets, same ids and values as `COVER_PRESETS` in
/// `allternit-ai/src/lib/appearance/model.ts`.
struct FolderCoverPreset: Identifiable {
    let id: String
    let name: String
    let color: String?
    let art: Cover.Art
    let font: Cover.Font
    let place: Cover.Place
    let pattern: Cover.Pattern
    let frame: Cover.Frame
    let edge: Cover.Edge

    static let all: [FolderCoverPreset] = [
        .init(id: "classic", name: "Classic", color: nil, art: .title, font: .mono, place: .center, pattern: .grain, frame: .dotted, edge: .ink),
        .init(id: "blueprint", name: "Blueprint", color: "#1F4FA8", art: .title, font: .mono, place: .top, pattern: .blueprint, frame: .none, edge: .ink),
        .init(id: "notebook", name: "Notebook", color: "#F4F1EA", art: .title, font: .typewriter, place: .top, pattern: .grid, frame: .none, edge: .soft),
        .init(id: "editorial", name: "Editorial", color: "#D2453A", art: .title, font: .serif, place: .bottom, pattern: .grain, frame: .double, edge: .ink),
        .init(id: "circuit", name: "Circuit", color: "#2FA7A0", art: .title, font: .mono, place: .center, pattern: .circuit, frame: .dotted, edge: .ink),
        .init(id: "badge", name: "Badge", color: "#9B6BD6", art: .symbol, font: .sans, place: .center, pattern: .dots, frame: .none, edge: .shadow),
    ]
}

/// Pure edits on an appearance record. Every edit of a cover field goes through
/// `Appearance.withCoverSync()` so the old `overlay` / `documents` fields never
/// undo it (web `patchCover`), and an edit of the old fields is mirrored into
/// the cover first (web `patchAppearance`).
enum FolderLookEdit {
    /// Edit cover fields, starting from the cover the folder shows now. The
    /// preset name drops once a field is changed by hand.
    static func patchCover(_ current: Appearance, _ change: (inout Cover) -> Void) -> Appearance {
        var cover = Appearance.resolvedCover(current)
        cover.preset = nil
        change(&cover)
        cover.tabLabel = String(cover.tabLabel.prefix(Cover.tabLabelMax))
        cover.sheets = min(3, max(0, cover.sheets))
        var next = current
        next.cover = cover
        return next.withCoverSync()
    }

    static func applyPreset(_ current: Appearance, _ preset: FolderCoverPreset) -> Appearance {
        var cover = Appearance.resolvedCover(current)
        cover.preset = preset.id
        cover.art = preset.art; cover.font = preset.font; cover.place = preset.place
        cover.pattern = preset.pattern; cover.frame = preset.frame; cover.edge = preset.edge
        var next = current
        if let color = preset.color { next.color = color }
        next.cover = cover
        return next.withCoverSync()
    }

    /// Edit the older fields, with the cover following (web `patchAppearance`).
    static func patch(_ current: Appearance, _ change: (inout Appearance) -> Void) -> Appearance {
        var next = current
        change(&next)
        guard var cover = next.cover, cover == current.cover else { return next }
        if next.overlay != current.overlay {
            switch next.overlay {
            case "symbol": cover.art = .symbol
            case "text": cover.art = .text
            case "image": cover.art = .image
            default: if cover.art != .none { cover.art = .title }
            }
        }
        if next.documents != current.documents {
            cover.sheets = next.documents ? (cover.sheets > 0 ? cover.sheets : 2) : 0
        }
        next.cover = cover
        return next
    }

    /// Scale to at most 256px on the long side and encode as a PNG data URL
    /// under the 128000-character cap the record allows.
    static func imageDataURL(from data: Data) -> String? {
        guard let source = UIImage(data: data), source.size.width > 0, source.size.height > 0 else { return nil }
        for side in [256.0, 192.0, 128.0] as [CGFloat] {
            let ratio = min(1, side / max(source.size.width, source.size.height))
            let size = CGSize(width: max(1, (source.size.width * ratio).rounded()), height: max(1, (source.size.height * ratio).rounded()))
            let format = UIGraphicsImageRendererFormat.default()
            format.scale = 1
            let scaled = UIGraphicsImageRenderer(size: size, format: format).image { _ in
                source.draw(in: CGRect(origin: .zero, size: size))
            }
            guard let png = scaled.pngData() else { continue }
            let url = "data:image/png;base64," + png.base64EncodedString()
            if url.count <= 128_000 { return url }
        }
        return nil
    }
}

/// Membership actions never mutate session metadata, workdir, model or tools.
struct ProjectMembershipView: View {
    let projectId: String
    let onOpen: (AgentSession) -> Void
    @State private var members: [ProjectSessionMembership] = []
    @State private var candidates: [AgentSession] = []
    @State private var selected: AgentSession?
    @State private var removing: ProjectSessionMembership?
    @State private var loading = true
    @State private var busy = false
    @State private var error: String?
    @State private var picking = false
    private let client = ProjectsClient()

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Project sessions").font(.headline)
            if loading { ProgressView("Loading sessions") }
            if let error { Text(error).foregroundColor(Theme.statusError) }
            if !loading && members.isEmpty { Text("No attached sessions.").foregroundColor(.secondary) }
            ForEach(members) { member in
                HStack {
                    Button(member.name.flatMap { $0.isEmpty ? nil : $0 } ?? "Session") {
                        Task {
                            do {
                                let all = try await AgentChatClient().listSessions()
                                guard let session = all.first(where: { $0.id == member.sessionId }) else {
                                    error = "This session is no longer available."; return
                                }
                                onOpen(session)
                            } catch { self.error = FriendlyErrorMessage.from(error) }
                        }
                    }.frame(minHeight: 44)
                    Spacer()
                    Button("Detach") { removing = member }.disabled(busy).frame(minHeight: 44)
                }
            }
            Button("Attach existing session") {
                Task {
                    busy = true
                    defer { busy = false }
                    do {
                        let ids = Set(members.map(\.sessionId))
                        candidates = try await AgentChatClient().listSessions().filter { !ids.contains($0.id) && !$0.ephemeral }
                        picking = true
                    } catch { self.error = FriendlyErrorMessage.from(error) }
                }
            }.disabled(busy || loading).frame(minHeight: 44)
            Button("Refresh sessions") { Task { await reload() } }.disabled(busy).frame(minHeight: 44)
        }
        .task(id: projectId) { await reload() }
        .fullScreenCover(isPresented: $picking) {
            NavigationStack {
                List {
                    Text("Attachment changes project context on subsequent turns. The session keeps its history, model and computer folder.")
                    ForEach(candidates) { session in
                        Button {
                            selected = session
                        } label: {
                            VStack(alignment: .leading) {
                                Text(session.displayTitle)
                                Text(session.projectId == nil ? "Unattached" : "In another project · Move explicitly")
                                    .font(.caption).foregroundColor(.secondary)
                            }.frame(minHeight: 44)
                        }.disabled(busy)
                    }
                    if candidates.isEmpty { Text("No other sessions available.") }
                    if let error { Text(error).foregroundColor(Theme.statusError) }
                }
                .navigationTitle("Attach session")
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { picking = false } } }
                .confirmationDialog("Attach this session to this project?", isPresented: Binding(get: { selected != nil }, set: { if !$0 { selected = nil } }), titleVisibility: .visible) {
                    if let session = selected {
                        Button(session.projectId == nil ? "Attach session" : "Move to this project") {
                            Task {
                                busy = true
                                defer { busy = false; selected = nil }
                                do {
                                    _ = try await client.attach(projectId: projectId, sessionId: session.id, expectedProjectId: session.projectId)
                                    picking = false
                                    await reload()
                                } catch { self.error = membershipError(error) }
                            }
                        }
                    }
                    Button("Cancel", role: .cancel) { selected = nil }
                }
            }
        }
        .confirmationDialog("Detach session? History and files stay intact.", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            if let member = removing {
                Button(holdTitle: "Detach membership", role: .destructive) {
                    Task {
                        busy = true
                        defer { busy = false; removing = nil }
                        do { try await client.detach(projectId: projectId, sessionId: member.sessionId); await reload() }
                        catch { self.error = membershipError(error) }
                    }
                }
            }
        }
    }

    private func membershipError(_ error: Error) -> String {
        if (error as? APIError)?.httpStatus == 409 {
            return "The session is running or its project changed. Refresh and try again after the turn ends."
        }
        if (error as? APIError)?.httpStatus == 404 { return "Update your computer to manage project sessions." }
        return FriendlyErrorMessage.from(error)
    }

    private func reload() async {
        loading = true
        defer { loading = false }
        do { members = try await client.sessions(projectId: projectId); error = nil }
        catch { self.error = membershipError(error) }
    }
}


func openNativeProjectSession(_ session: AgentSession) {
    NotificationCenter.default.post(name: .openChatSession, object: nil,
                                    userInfo: ["sessionId": session.id, "originSurface": session.originSurface ?? "chat"])
}

/// Canonical records use the existing CRUD contract. Flags merge into metadata.
/// Archive or delete a code or design project.
struct ProjectManageSheet: View {
    let projectId: String
    let onDeleted: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form { ProjectRecordManageView(projectId: projectId, onDeleted: onDeleted) }
                .navigationTitle("Manage project")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }
}

struct ProjectRecordManageView: View {
    let projectId: String
    let onDeleted: () -> Void
    @State private var archived = false
    @State private var loaded = false
    @State private var busy = false
    @State private var confirming = false
    @State private var metadata: [String: JSONValue] = [:]
    @State private var error: String?

    var body: some View {
        Group {
            if let error { Text(error).foregroundColor(Theme.statusError) }
            Button(archived ? "Unarchive" : "Archive") {
                Task {
                    busy = true
                    defer { busy = false }
                    do {
                        struct Envelope: Decodable {
                            struct Record: Decodable { let metadata: String? }
                            let project: Record
                        }
                        let current: Envelope = try await APIClient.shared.get(path: "cowork/projects/\(BotModeClient.escape(projectId))")
                        var next: [String: JSONValue] = [:]
                        if let raw = current.project.metadata?.data(using: .utf8) {
                            next = try JSONDecoder().decode([String: JSONValue].self, from: raw)
                        }
                        next["archived"] = .bool(!archived)
                        struct Body: Encodable { let metadata: String }
                        let raw = String(decoding: try JSONEncoder().encode(next), as: UTF8.self)
                        try await APIClient.shared.patch(path: "cowork/projects/\(BotModeClient.escape(projectId))", body: Body(metadata: raw))
                        let library = ProjectsLibraryStore.shared
                        if let row = library.projects(from: []).first(where: { $0.canonicalProjectId == projectId }), row.isArchived != !archived {
                            library.toggleArchive(row)
                        }
                        metadata = next; archived.toggle(); error = nil
                    } catch { self.error = FriendlyErrorMessage.from(error) }
                }
            }.disabled(busy || !loaded).frame(minHeight: 44)
            Button("Delete project", role: .destructive) { confirming = true }.disabled(busy).frame(minHeight: 44)
        }
        .task(id: projectId) {
            do {
                struct Envelope: Decodable {
                    struct Record: Decodable { let metadata: String? }
                    let project: Record
                }
                let record: Envelope = try await APIClient.shared.get(path: "cowork/projects/\(BotModeClient.escape(projectId))")
                if let raw = record.project.metadata?.data(using: .utf8) {
                    metadata = try JSONDecoder().decode([String: JSONValue].self, from: raw)
                }
                if case .bool(let value)? = metadata["archived"] { archived = value }
                if let row = ProjectsLibraryStore.shared.projects(from: []).first(where: { $0.canonicalProjectId == projectId }) {
                    archived = row.isArchived
                }
                loaded = true
            } catch { self.error = FriendlyErrorMessage.from(error) }
        }
        .confirmationDialog("Delete project?", isPresented: $confirming, titleVisibility: .visible) {
            Button(holdTitle: "Delete project", role: .destructive) {
                Task {
                    busy = true
                    defer { busy = false }
                    do { try await ProjectsClient().deleteProject(id: projectId); onDeleted() }
                    catch { self.error = FriendlyErrorMessage.from(error) }
                }
            }
            Button("Cancel", role: .cancel) {}
        }
    }
}

/// The same Al project conversation used by the main project page.
struct NativeProjectCoordinatorView: View {
    let projectId: String
    @State private var messages: [ProjectMessage] = []
    @State private var draft = ""
    @State private var sending = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Al · Project coordinator").font(.headline)
            ForEach(messages) { message in Text(message.text).frame(maxWidth: .infinity, alignment: .leading) }
            if let error { Text(error).foregroundColor(Theme.statusError) }
            TextField("Tell Al what this project needs", text: $draft, axis: .vertical)
                .lineLimit(1...6).textFieldStyle(.roundedBorder)
            Button(sending ? "Sending…" : "Send to Al") {
                let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty, !sending else { return }
                sending = true
                Task {
                    defer { sending = false }
                    do {
                        try await BotModeClient.shared.sendToCoordinator(projectId: projectId, text: text)
                        draft = ""
                        messages = try await BotProjectClient.shared.messages(projectId: projectId)
                        error = nil
                    } catch { self.error = FriendlyErrorMessage.from(error) }
                }
            }.disabled(sending || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty).frame(minHeight: 44)
        }
        .task(id: projectId) {
            while !Task.isCancelled {
                do { messages = try await BotProjectClient.shared.messages(projectId: projectId); error = nil }
                catch is CancellationError { return }
                catch { self.error = FriendlyErrorMessage.from(error) }
                do { try await Task.sleep(nanoseconds: 5_000_000_000) }
                catch { return }
            }
        }
    }
}

struct NativeProjectDetailsView: View {
    let projectId: String
    let onSaved: () -> Void
    @State private var title: String
    @State private var description: String
    @State private var instructions = ""
    @State private var loaded = false
    @State private var busy = false
    @State private var error: String?
    @Environment(\.dismiss) private var dismiss

    init(projectId: String, title: String, description: String, onSaved: @escaping () -> Void) {
        self.projectId = projectId; self.onSaved = onSaved
        _title = State(initialValue: title); _description = State(initialValue: description)
    }
    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $title)
                TextField("Description", text: $description, axis: .vertical).lineLimit(2...6)
                Section("Coordinator instructions") {
                    if loaded { TextField("How should Al manage this project?", text: $instructions, axis: .vertical).lineLimit(4...12) }
                    else if error == nil { ProgressView("Loading instructions") }
                    else { Button("Retry loading instructions") { Task { await load() } } }
                }
                if let error { Text(error).foregroundColor(Theme.statusError) }
            }
            .navigationTitle("Details").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(busy ? "Saving…" : "Save") {
                        busy = true
                        Task {
                            defer { busy = false }
                            do {
                                try await ProjectsClient().updateProject(id: projectId, title: title.trimmingCharacters(in: .whitespacesAndNewlines), description: description, instructions: instructions)
                                error = nil; onSaved(); dismiss()
                            } catch { self.error = FriendlyErrorMessage.from(error) }
                        }
                    }.disabled(!loaded || busy || title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }.task(id: projectId) { await load() }
    }
    private func load() async {
        do { instructions = try await BotProjectClient.shared.instructions(projectId: projectId); loaded = true; error = nil }
        catch { self.error = FriendlyErrorMessage.from(error) }
    }
}
