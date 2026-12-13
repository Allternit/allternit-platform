import SwiftUI
import Combine

/// Virtual read-only mounts on the selected paired runtime. No OS paths are
/// resolved on the phone and these IDs are never passed to Files mutation APIs.
struct NativeDriveView: View {
    let targetKind: String
    let targetId: String
    var onFile: ((String, String) -> Void)? = nil
    @ObservedObject private var auth = AuthManager.shared
    @State private var runtimeIdentity = NativeProjectRuntimeIdentity.current
    @State private var loadGeneration = 0
    @State private var runtime: APIClient?
    @State private var sources: [NativeDriveSource] = []
    @State private var mounts: [NativeDriveMount] = []
    @State private var available: [NativeDriveMount] = []
    @State private var virtualLocations: [NativeDriveLocation] = []
    @State private var locationsError: String?
    @State private var sourceId = ""
    @State private var relativePath = ""
    @State private var loading = false
    @State private var error: String?
    @State private var pickerMessage = "Checking selected-file import availability…"
    var body: some View {
        List {
            Section("Read-only Drive") {
                Text("Files stay on the selected computer. These are virtual mounts; the phone does not scan its own filesystem.").font(.footnote)
                Text(pickerMessage).font(.footnote).foregroundStyle(.secondary)
                Text("Use Drive for desktop on your paired Mac, or upload a file with Add files in the composer. Mounted document content supports text, Markdown, CSV and TSV exports. Google pointer files, PDFs and Office files need a supported text export. Windows local Drive access is unavailable in the current safe runtime path.").font(.footnote)
            }
            if loading { ProgressView("Loading Drive…") }
            if let error {
                Section { Text(error).foregroundStyle(Theme.statusError); Button("Retry") { Task { await load() } } }
            }
            if targetKind == "computer" || targetKind == "library" {
                Section("Virtual Files locations on this computer") {
                    if let locationsError { Text(locationsError).font(.footnote).foregroundStyle(Theme.statusWarning) }
                    ForEach(virtualLocations) { location in
                        NavigationLink {
                            if let runtime { NativeDriveBrowser(mount: location.mount, client: NativeDriveClient(runtime: runtime), onFile: onFile) }
                        } label: {
                            VStack(alignment: .leading) {
                                Text(location.name)
                                Text("\(location.path_hint) · read only · \(location.status)").font(.caption).foregroundStyle(.secondary)
                            }.frame(minHeight: 44)
                        }
                    }
                }
            }
            Section("Mounted here") {
                if !loading && mounts.isEmpty && error == nil { Text("No Drive mounts here yet.").foregroundStyle(.secondary) }
                ForEach(mounts) { mount in
                    NavigationLink {
                        if let runtime {
                            NativeDriveBrowser(mount: mount, client: NativeDriveClient(runtime: runtime), onFile: onFile)
                        }
                    } label: {
                        VStack(alignment: .leading) {
                            Label(mount.label, systemImage: "externaldrive")
                            Text("Read only · \(mount.status)").font(.caption).foregroundStyle(.secondary)
                            if let error = mount.error { Text(error).font(.caption).foregroundStyle(Theme.statusWarning) }
                        }.frame(minHeight: 44)
                    }
                    Button(holdTitle: "Unmount \(mount.label) · source files stay on computer") { [selected = runtime] in
                        mutate {
                            guard let selected else { return }
                            try await selected.delete(path: "drive/mounts/\(projectsPathComponent(mount.id))")
                        }
                    }
                }
            }
            if targetKind == "session" {
                Section("Add context to this conversation") {
                    Text("Only this conversation receives access. Adding a mount allows its scoped search/read tools to read that mount; it does not paste the folder into a message.").font(.footnote)
                    ForEach(available.filter { mount in !mounts.contains { $0.id == mount.id } }) { mount in
                        Button("Add \(mount.label) to this conversation") {
                            mutate {
                                guard let runtime else { return }
                                struct Body: Encodable { let targets: [NativeDriveTarget]; let access = "read" }
                                let target = NativeDriveTarget(kind: "session", id: targetId)
                                try await runtime.patch(path: "drive/mounts/\(projectsPathComponent(mount.id))", body: Body(targets: mount.targets + [target]))
                            }
                        }.frame(minHeight: 44)
                    }
                }
            }
            Section("Mount a local Drive folder") {
                if sources.isEmpty && !loading {
                    Text("No readable Drive for desktop source was returned by this computer. Set it up there, or upload an exported file from your phone.").font(.footnote)
                }
                ForEach(sources.filter { $0.error != nil }) { source in
                    Text("\(source.label): \(source.error ?? "")").font(.footnote).foregroundStyle(Theme.statusWarning)
                }
                Picker("Source on selected computer", selection: $sourceId) {
                    Text("Choose a source").tag("")
                    ForEach(sources) { Text("\($0.label) · \($0.status)").tag($0.id) }
                }
                TextField("Relative folder within source", text: $relativePath).textInputAutocapitalization(.never).autocorrectionDisabled()
                Text("Leave blank to mount the selected source. Enter only a relative folder supplied by that computer. Source files are never modified.").font(.caption).foregroundStyle(.secondary)
                Button("Mount read only") {
                    mutate {
                        guard let runtime else { return }
                        try await NativeDriveClient(runtime: runtime).create(sourceId: sourceId, path: relativePath, kind: targetKind, id: targetId)
                    }
                }.disabled(sourceId.isEmpty || loading || targetId.isEmpty)
            }
        }
        .navigationTitle("Drive")
        .task { runtimeIdentity = NativeProjectRuntimeIdentity.current; runtime = await APIClient.shared.pinned(); await load() }
        .onReceive(Publishers.MergeMany([
            EnvironmentStore.shared.objectWillChange.eraseToAnyPublisher(),
            RuntimeRelayStore.shared.objectWillChange.eraseToAnyPublisher(),
            InstanceStore.shared.objectWillChange.eraseToAnyPublisher()
        ]).receive(on: RunLoop.main)) { _ in
            Task { @MainActor in
                guard runtimeIdentity != NativeProjectRuntimeIdentity.current else { return }
                loadGeneration += 1; loading = false
                sources = []; mounts = []; available = []; virtualLocations = []; sourceId = ""; relativePath = ""
                runtimeIdentity = NativeProjectRuntimeIdentity.current
                runtime = await APIClient.shared.pinned()
                await load()
            }
        }
        .onChange(of: auth.currentUserId) { _, _ in
            loadGeneration += 1; loading = false
            sources = []; mounts = []; available = []; virtualLocations = []; sourceId = ""; relativePath = ""
            error = nil; pickerMessage = "Sign in and refresh Drive for the selected computer."
            Task { runtimeIdentity = NativeProjectRuntimeIdentity.current; runtime = await APIClient.shared.pinned(); await load() }
        }
        .refreshable { await load() }
    }
    private func load() async {
        guard !loading, let runtime else { return }
        loading = true; error = nil
        let account = auth.currentUserId
        loadGeneration += 1; let generation = loadGeneration
        defer { if generation == loadGeneration { loading = false } }
        do {
            let fetched: [NativeDriveSource] = try await runtime.get(path: "drive/sources")
            let fetchedMounts = try await NativeDriveClient(runtime: runtime).mounts(kind: targetKind, id: targetId)
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            sources = fetched
            mounts = fetchedMounts
            if targetKind == "session" {
                struct Envelope: Decodable { let mounts: [NativeDriveMount] }
                let all: Envelope = try await runtime.get(path: "drive/mounts")
                guard account == auth.currentUserId, generation == loadGeneration else { return }
                available = all.mounts
            }
            if targetKind == "computer" || targetKind == "library" {
                do {
                    let locations = try await NativeDriveClient(runtime: runtime).virtualLocations()
                    guard account == auth.currentUserId, generation == loadGeneration else { return }
                    virtualLocations = locations; locationsError = nil
                }
                catch { locationsError = "Files locations unavailable: \(FriendlyErrorMessage.from(error))" }
            }
            struct Config: Decodable { let configured: Bool }
            let config: Config = try await runtime.get(path: "drive/google/config")
            pickerMessage = config.configured
                ? "Selected-file sign-in/import is not supported by this iPhone client. Use local Drive or upload an exported file."
                : "Google Picker is not configured. Use local Drive or upload an exported file."
        } catch {
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            self.error = FriendlyErrorMessage.from(error)
            pickerMessage = "Selected-file sign-in/import is unavailable. Use local Drive or upload an exported file."
        }
    }
    private func mutate(_ action: @escaping () async throws -> Void) {
        guard !loading else { error = "Drive is still refreshing. Try this action again."; return }
        loading = true; error = nil
        Task {
            do { try await action(); loading = false; await load() }
            catch { self.error = FriendlyErrorMessage.from(error); loading = false }
        }
    }
}

private struct NativeDriveBrowser: View {
    let mount: NativeDriveMount
    let client: NativeDriveClient
    let onFile: ((String, String) -> Void)?
    @ObservedObject private var auth = AuthManager.shared
    @State private var ownerAccount: String? = AuthManager.shared.currentUserId
    @State private var files: [NativeDriveFile] = []
    @State private var hits: [NativeDriveHit] = []
    @State private var query = ""
    @State private var loading = false
    @State private var offset = 0
    @State private var hasMore = true
    @State private var error: String?
    @State private var document: NativeDriveText?
    @State private var readGeneration = 0
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        List {
            Section {
                Text("Virtual mount · read only").font(.footnote)
                TextField("Search this mount", text: $query).onSubmit { Task { await search() } }
                Button("Search") { Task { await search() } }.disabled(loading || query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            if loading { ProgressView("Reading selected computer…") }
            if let error { Text(error).foregroundStyle(Theme.statusError); Button("Retry") { Task { if query.isEmpty { await load(reset: true) } else { await search() } } } }
            if query.isEmpty {
                ForEach(files) { file in
                    Button { read(file.id) } label: { VStack(alignment: .leading) { Text(file.name); Text(file.path).font(.caption).foregroundStyle(.secondary) }.frame(minHeight: 44) }
                }
                if hasMore { Button("Load files") { Task { await load() } }.disabled(loading) }
                if files.isEmpty && !loading && error == nil { Text("No readable files indexed yet. Refresh after the computer scans the mount.") }
            } else {
                ForEach(hits) { hit in
                    Button { read(hit.id) } label: { VStack(alignment: .leading) { Text(hit.name); Text(hit.snippet).font(.caption).lineLimit(3) }.frame(minHeight: 44) }
                }
                if hits.isEmpty && !loading && error == nil { Text("No search results.") }
            }
            if let document {
                Section(document.name) {
                    if document.truncated { Text("Preview is truncated. Export/upload the original for complete content.").font(.footnote).foregroundStyle(Theme.statusWarning) }
                    Text(document.text).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                    if let onFile {
                        Button("Attach this readable preview only") {
                            guard ownerAccount == auth.currentUserId, document.isReadableText else { return }
                            onFile(document.name + ".txt", document.text)
                            dismiss()
                        }.disabled(document.truncated || !document.isReadableText)
                        Text("Attaches this file's text, not the whole folder. Google pointer files must be exported first.").font(.footnote)
                    }
                }
            }
        }
        .navigationTitle(mount.label)
        .task { await load(reset: true) }
        .refreshable { await load(reset: true) }
        .onDisappear { readGeneration += 1 }
        .onChange(of: auth.currentUserId) { _, _ in
            document = nil; files = []; hits = []; readGeneration += 1; dismiss()
        }
    }
    private func load(reset: Bool = false) async {
        guard !loading else { return }
        loading = true; error = nil
        defer { loading = false }
        do {
            let page = try await client.files(mount.id, offset: reset ? 0 : offset)
            guard ownerAccount == auth.currentUserId else { return }
            if reset { files = page; offset = page.count }
            else { let ids = Set(files.map(\.id)); files += page.filter { !ids.contains($0.id) }; offset += page.count }
            hasMore = page.count == 100
        } catch { self.error = FriendlyErrorMessage.from(error) }
    }
    private func search() async {
        guard !loading else { return }
        loading = true; error = nil; hits = []
        let searched = query
        defer { loading = false }
        do { let result = try await client.search(mount.id, query: searched); if query == searched && ownerAccount == auth.currentUserId { hits = result } }
        catch { self.error = FriendlyErrorMessage.from(error) }
    }
    private func read(_ id: String) {
        guard !loading else { return }
        loading = true; error = nil; document = nil; readGeneration += 1
        let generation = readGeneration
        Task {
            do { let result = try await client.read(mount.id, file: id); if generation == readGeneration && ownerAccount == auth.currentUserId { document = result } }
            catch { if generation == readGeneration { self.error = FriendlyErrorMessage.from(error) } }
            loading = false
        }
    }
}
