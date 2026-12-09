import SwiftUI
import Network

struct NativeProjectsLabsView: View {
    @AppStorage("allternit.spaces.beta") private var enabled = false
    var body: some View {
        Form {
            Section("Labs") {
                Toggle("Spaces · Beta", isOn: $enabled)
                Text("Organize projects in Private and team shelves. Team members see shared summaries, not private threads or files. Turning this off returns to flat Projects.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
        .navigationTitle("Labs")
    }
}

/// An additive shelf above existing folder cards. Shared items only open a
/// summary here; they never enter an owner-only thread/files navigation path.
struct NativeSpacesShelf: View {
    let projects: [LibraryProject]
    @Binding var selection: String
    @Binding var teamProjectIds: Set<String>
    @ObservedObject private var auth = AuthManager.shared
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var reachability = NativeProjectsReachability()
    @State private var spaces: [NativeSpace] = []
    @State private var items: [NativeSpaceItem] = []
    @State private var summary: NativeSpaceItem?
    @State private var loading = false
    @State private var loadGeneration = 0
    @State private var error: String?
    @State private var name = ""
    @State private var email = ""
    @State private var folderName = ""
    @State private var projectId = ""
    @State private var destination = "private"
    @State private var coverageReady = false
    private let client = NativeSpacesClient()
    @State private var artifactId = ""
    @State private var folderId = ""
    private var space: NativeSpace? { spaces.first { $0.id == selection } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Spaces · Beta").font(.headline)
                Spacer()
                Button("Refresh") { Task { await load() } }.disabled(loading).frame(minHeight: 44)
            }
            Picker("Space", selection: $selection) {
                Text("Private").tag("private")
                if selection != "private", !spaces.contains(where: { $0.id == selection }) {
                    Text("Refreshing selected space…").tag(selection)
                }
                ForEach(spaces.filter { $0.id != "private" }) { Text($0.name).tag($0.id) }
            }.pickerStyle(.menu).frame(minHeight: 44)
            if loading { ProgressView("Loading Spaces…") }
            if let error {
                Text(error).font(.footnote).foregroundStyle(Theme.statusError)
                Button("Retry") { Task { await load() } }.frame(minHeight: 44)
            }
            if !coverageReady && selection == "private" {
                Text("Local projects stay visible while team placement is unavailable.").font(.footnote).foregroundStyle(.secondary)
            }
            if selection != "private" {
                Text("Shared summaries only. Private threads and files remain with their owner.").font(.footnote).foregroundStyle(.secondary)
                if items.isEmpty && !loading && error == nil { Text("This shelf is empty.").foregroundStyle(.secondary) }
            }
                ForEach(items.filter { item in selection != "private" || item.type != "project" || !projects.contains(where: { $0.canonicalProjectId == item.id }) }, id: \.key) { item in
                    Button { summary = item } label: {
                        HStack(spacing: 12) {
                            FolderCoverView(title: item.title, mode: "chat", appearance: nil, width: 44, flat: true)
                                .frame(width: 52, height: 52).accessibilityHidden(true)
                            VStack(alignment: .leading) {
                                Text(item.title).font(.subheadline.weight(.semibold))
                                Text(item.type == "folder" ? "Folder" : (selection == "private" ? "Private summary" : "Shared summary")).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Image(systemName: "chevron.right").accessibilityHidden(true)
                        }.frame(minHeight: 64).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            DisclosureGroup("Manage Spaces · Beta") {
                VStack(alignment: .leading, spacing: 12) {
                    TextField("Space name", text: $name).textFieldStyle(.roundedBorder)
                    Button("Create team space") { perform { _ = try await client.create(name.trimmingCharacters(in: .whitespacesAndNewlines)); name = "" } }
                        .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || loading)
                    if let space, space.kind == "team" {
                        Text("Members").font(.headline)
                        ForEach(space.members, id: \.user_id) { member in
                            HStack {
                                Text(member.name ?? member.email ?? member.user_id)
                                Spacer()
                                Text(member.role).font(.caption)
                                if space.role == "owner", member.role != "owner" {
                                    Button(holdTitle: "Remove member · can't undo", irreversible: true) { perform { try await client.removeMember(space, user: member.user_id) } }
                                }
                            }.frame(minHeight: 44)
                        }
                        if space.role == "owner" {
                            TextField("Existing account email", text: $email).textInputAutocapitalization(.never).keyboardType(.emailAddress)
                            Text("Members must already have an Allternit account. No invitation is sent.").font(.caption).foregroundStyle(.secondary)
                            Button("Add member") { perform { _ = try await client.member(space, email: email); email = "" } }.disabled(email.isEmpty || loading)
                            Button("Rename selected space") { perform { _ = try await client.rename(space, name: name); name = "" } }.disabled(name.isEmpty || loading)
                            Button(holdTitle: "Delete space") {
                                perform {
                                    let receipt: NativeTrashReceipt = try await client.cloud.request("DELETE", "spaces/\(projectsPathComponent(space.id))")
                                    NativeDeleteCenter.shared.receive(receipt) {
                                        _ = try await client.cloud.data("POST", receipt.restorePath)
                                    }
                                    selection = "private"
                                }
                            }
                        }
                        TextField("Folder name", text: $folderName).textFieldStyle(.roundedBorder)
                        Button("Create folder") { perform { try await client.folder(space, name: folderName); folderName = "" } }.disabled(folderName.isEmpty || loading)
                    }
                    if let space, space.kind == "private" {
                        TextField("Folder name", text: $folderName).textFieldStyle(.roundedBorder)
                        Button("Create private folder") { perform { try await client.folder(space, name: folderName); folderName = "" } }.disabled(folderName.isEmpty || loading)
                    }
                    if space != nil {
                        Picker("Artifact", selection: $artifactId) {
                            Text("Choose an artifact on this shelf").tag("")
                            ForEach(items.filter { $0.type == "artifact" }) { Text($0.title).tag($0.id) }
                        }
                        Picker("Folder", selection: $folderId) {
                            Text("Loose on shelf").tag("")
                            ForEach(items.filter { $0.type == "folder" }) { Text($0.title).tag($0.id) }
                        }
                        Button("Move artifact into folder") {
                            perform {
                                var body = ["space_id": selection]
                                if !folderId.isEmpty { body["folder_id"] = folderId }
                                _ = try await client.cloud.data("PUT", "artifacts/\(projectsPathComponent(artifactId))/space", body: JSONEncoder().encode(body))
                            }
                        }.disabled(artifactId.isEmpty || loading)
                    }
                    Text("Project placement").font(.headline)
                    Picker("Project", selection: $projectId) {
                        Text("Choose a project").tag("")
                        ForEach(projects) { Text($0.title).tag($0.id) }
                    }
                    Picker("Move to", selection: $destination) {
                        Text("Private").tag("private")
                        ForEach(spaces.filter { $0.id != "private" }) { Text($0.name).tag($0.id) }
                    }
                    Button("Move project") {
                        guard let project = projects.first(where: { $0.id == projectId }) else { return }
                        perform { try await client.place(project, spaceId: destination) }
                    }.disabled(projectId.isEmpty || loading || !coverageReady)
                }.padding(.top, 12)
            }
        }
        .padding(14)
        .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 16))
        .task(id: auth.currentUserId) {
            while !Task.isCancelled {
                if scenePhase == .active && reachability.reachable { await load() }
                do { try await Task.sleep(for: .seconds(15)) } catch { return }
            }
        }
        .task(id: selection) { await load(force: true) }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { Task { await load(force: true) } }
        }
        .onChange(of: reachability.reachable) { _, reachable in
            if reachable { Task { await load(force: true) } }
            else {
                loadGeneration += 1; loading = false
                invalidateShelves()
                error = "Spaces is offline. Reconnect or retry to refresh membership and shared summaries."
            }
        }
        .onChange(of: auth.currentUserId) { _, _ in
            loadGeneration += 1; loading = false
            spaces = []; items = []; teamProjectIds = []; coverageReady = false; selection = "private"
            name = ""; email = ""; folderName = ""; artifactId = ""; folderId = ""; projectId = ""; summary = nil
            Task { await load() }
        }
        .sheet(item: $summary) { item in
            NavigationStack {
                List {
                    Section(item.title) {
                        Text(item.description ?? "No description.")
                        if let instructions = item.instructions { Text(instructions) }
                        Text("Summary only. This does not grant access to private conversations or files.").font(.footnote).foregroundStyle(.secondary)
                    }
                    if item.type == "folder" {
                        NativeSpaceFolderContents(spaceId: selection, folder: item, owner: space?.role == "owner" || item.owner?.user_id == auth.currentUserId)
                    }
                }.navigationTitle(item.type == "folder" ? "Folder" : "Shared project")
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { summary = nil } } }
            }
        }
    }
    private func perform(_ action: @escaping () async throws -> Void) {
        guard !loading else { error = "A refresh is still in progress. Try this action again."; return }
        loading = true; error = nil
        Task {
            do { try await action(); loading = false; await load() }
            catch {
                self.error = FriendlyErrorMessage.from(error); loading = false
                invalidateShelves()
            }
        }
    }
    private func load(force: Bool = false) async {
        guard force || !loading else { return }
        if force { invalidateShelves(resetSelection: false) }
        guard reachability.reachable else { invalidateShelves(); return }
        loading = true; error = nil
        let account = AuthManager.shared.currentUserId
        loadGeneration += 1; let generation = loadGeneration
        defer { if generation == loadGeneration { loading = false } }
        do {
            let fetched = try await client.list()
            var teamIds: Set<String> = []
            var capped = false
            for space in fetched where space.kind == "team" {
                let shelf = try await client.items(space.id)
                teamIds.formUnion(shelf.filter { $0.type == "project" }.map(\.id))
                if shelf.filter({ $0.type == "project" }).count >= 500 { capped = true }
            }
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            let picked = fetched.contains(where: { $0.id == selection }) ? selection : "private"
            let fetchedItems = try await client.items(picked)
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            spaces = fetched; teamProjectIds = teamIds; coverageReady = !capped
            if capped { error = "A team shelf reached the server's item limit. Some items may be missing; project moves are disabled." }
            selection = picked
            items = fetchedItems
            if let shown = summary { summary = fetchedItems.first { $0.key == shown.key } }
        } catch {
            guard account == auth.currentUserId, generation == loadGeneration else { return }
            self.error = FriendlyErrorMessage.from(error)
            invalidateShelves()
        }
    }
    private func invalidateShelves(resetSelection: Bool = true) {
        spaces = []; items = []; summary = nil; teamProjectIds = []; coverageReady = false
        if resetSelection { selection = "private" }
        artifactId = ""; folderId = ""

    }
}

private struct NativeSpaceFolderContents: View {
    let spaceId: String
    let folder: NativeSpaceItem
    let owner: Bool
    @State private var items: [NativeSpaceItem] = []
    @State private var name = ""
    @State private var loading = false
    @State private var error: String?
    private let cloud = ProjectsCloudTransport()
    var body: some View {
        Section("Folder contents") {
            if loading { ProgressView() }
            ForEach(items, id: \.key) { Text($0.title) }
            if !loading && items.isEmpty { Text("No items in this folder.").foregroundStyle(.secondary) }
            if let error { Text(error).foregroundStyle(Theme.statusError) }
            Button("Refresh") { Task { await load() } }
            if owner {
                TextField("New folder name", text: $name)
                Button("Rename folder") { mutate("PATCH", body: ["name": name]) }.disabled(name.isEmpty || loading)
                Button(holdTitle: "Remove grouping") { mutate("DELETE") }
                Text("Removing a folder leaves its items loose in the space.").font(.footnote)
            }
        }.task { await load() }
    }
    private func load() async {
        loading = true; defer { loading = false }
        do {
            // URLComponents keeps the query separate from path encoding.
            let all = try await cloud.data("GET", "spaces/\(projectsPathComponent(spaceId))/items?folder_id=\(projectsPathComponent(folder.id))")
            struct Envelope: Decodable { let items: [NativeSpaceItem] }
            items = try JSONDecoder().decode(Envelope.self, from: all).items
        } catch { items = []; self.error = FriendlyErrorMessage.from(error) }
    }
    private func mutate(_ method: String, body: [String: String]? = nil) {
        guard !loading else { return }
        loading = true
        Task {
            do {
                _ = try await cloud.data(method, "spaces/\(projectsPathComponent(spaceId))/folders/\(projectsPathComponent(folder.id))", body: body.map { try JSONEncoder().encode($0) })
                error = method == "DELETE" ? "Grouping removed. Close this folder and refresh the shelf." : nil
            } catch { self.error = FriendlyErrorMessage.from(error) }
            loading = false
        }
    }
}


@MainActor
private final class NativeProjectsReachability: ObservableObject {
    @Published private(set) var reachable = true
    private let monitor = NWPathMonitor()
    init() {
        monitor.pathUpdateHandler = { [weak self] path in
            let reachable = path.status == .satisfied
            Task { @MainActor [weak self] in self?.reachable = reachable }
        }
        monitor.start(queue: DispatchQueue(label: "com.allternit.projects.spaces-reachability"))
    }
    deinit { monitor.cancel() }
}
