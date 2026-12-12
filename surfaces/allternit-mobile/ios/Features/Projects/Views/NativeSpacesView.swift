import SwiftUI
import Network
import PhotosUI
import UIKit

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
    @State private var email = ""
    @State private var newIdentity = false
    @State private var editIdentity = false
    @State private var identityAccount: String?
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
            if let space, space.role == "owner" { Button("Edit workspace") { newIdentity = false; identityAccount = auth.currentUserId; editIdentity = true }.disabled(loading) }
            Picker("Space", selection: $selection) {
                Text(spaces.first(where: { $0.id == "private" })?.name ?? "Private").tag("private")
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
                    Button("New Space") { newIdentity = true; identityAccount = auth.currentUserId; editIdentity = true }.disabled(loading)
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
                            Button("Edit this Space") { newIdentity = false; identityAccount = auth.currentUserId; editIdentity = true }.disabled(loading)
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
            await NativeWorkspaceContext.shared.load()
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
            spaces = []; items = []; teamProjectIds = []; coverageReady = false
            email = ""; folderName = ""; artifactId = ""; folderId = ""; projectId = ""; summary = nil
            Task { await load() }
        }
        .fullScreenCover(isPresented: $editIdentity) { NativeWorkspaceIdentityEditor(space: newIdentity ? nil : space, account: identityAccount) { Task { await load(force: true) } } }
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
    private func invalidateShelves(resetSelection: Bool = false) {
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

// One device selection shared by the drawer and Projects; partitioned by account.
@MainActor final class NativeWorkspaceContext: ObservableObject {
    static let shared = NativeWorkspaceContext()
    @Published private(set) var spaces: [NativeSpace] = []
    @Published private(set) var selection = "private"
    @Published private(set) var error: String?
    @Published private(set) var loading = false
    private var account: String?
    private var generation = 0
    var isCurrentAccount: Bool { account != nil && account == AuthManager.shared.currentUserId }
    var activeSelection: String { isCurrentAccount ? selection : "private" }
    private var key: String { "allternit.workspace." + (account ?? "signed-out") }
    func select(_ id: String) {
        guard account == AuthManager.shared.currentUserId, account != nil else { return }
        selection = id
        UserDefaults.standard.set(id, forKey: key)
    }
    func load() async {
        let user = AuthManager.shared.currentUserId
        if account != user {
            account = user; spaces = []; error = nil
            selection = user == nil ? "private" : UserDefaults.standard.string(forKey: key) ?? "private"
        }
        generation += 1; let token = generation
        guard user != nil else { loading = false; return }
        loading = true
        do {
            let fetched = try await NativeSpacesClient().list()
            guard token == generation, user == AuthManager.shared.currentUserId else { return }
            spaces = fetched; error = nil
            if !fetched.contains(where: { $0.id == selection }) { select("private") }
        } catch {
            guard token == generation, user == AuthManager.shared.currentUserId else { return }
            spaces = []; self.error = FriendlyErrorMessage.from(error)
        }
        if token == generation { loading = false }
    }
}

struct NativeSpaceMark: View {
    let name: String
    let logo: String?
    var color: String? = nil
    var size: CGFloat = 28
    private var tint: Color {
        guard let color, color.hasPrefix("#"), color.count == 7, let rgb = UInt32(color.dropFirst(), radix: 16) else { return .gray }
        return Color(red: Double((rgb >> 16) & 255) / 255, green: Double((rgb >> 8) & 255) / 255, blue: Double(rgb & 255) / 255)
    }
    var body: some View {
        Group {
            if let logo, logo.count <= 65_536,
               logo.hasPrefix("data:image/png;base64,") || logo.hasPrefix("data:image/jpeg;base64,"),
               let data = Data(base64Encoded: String(logo.split(separator: ",", maxSplits: 1).last ?? "")),
               let image = UIImage(data: data) {
                Image(uiImage: image).resizable().scaledToFit()
            } else { Text(String(name.prefix(1)).uppercased()).font(.system(size: size * 0.48, weight: .semibold)) }
        }.frame(width: size, height: size).foregroundStyle(.white).background(tint, in: RoundedRectangle(cornerRadius: size * 0.27))
    }
}

struct NativeWorkspaceSwitcher: View {
    var openProjects: () -> Void
    @AppStorage("allternit.spaces.beta") private var enabled = false
    @ObservedObject private var auth = AuthManager.shared
    @ObservedObject private var workspace = NativeWorkspaceContext.shared
    @State private var showEditor = false
    @State private var editing: NativeSpace?
    @State private var editingFor: String?
    private var current: NativeSpace? { workspace.isCurrentAccount ? workspace.spaces.first { $0.id == workspace.activeSelection } : nil }
    var body: some View {
        if enabled && auth.currentUserId != nil {
            Menu {
                ForEach(workspace.isCurrentAccount ? workspace.spaces : []) { space in
                    Button { workspace.select(space.id); openProjects() } label: {
                        Label(space.name, systemImage: workspace.selection == space.id ? "checkmark.circle.fill" : "circle")
                    }
                }
                if workspace.isCurrentAccount && workspace.spaces.isEmpty { Button("Open Private on this device") { workspace.select("private"); openProjects() } }
                if workspace.error != nil { Button("Retry workspaces") { Task { await workspace.load() } } }
                Button("New Space") { editing = nil; editingFor = auth.currentUserId; showEditor = true }.disabled(workspace.loading || workspace.error != nil)
                if let current, current.role == "owner" {
                    Button("Edit this Space") { editing = current; editingFor = auth.currentUserId; showEditor = true }.disabled(workspace.loading || workspace.error != nil)
                }
                Button("Open workspace projects", action: openProjects)
                Text("Personal bots, chats and tools stay account-wide.")
            } label: {
                HStack {
                    NativeSpaceMark(name: current?.name ?? "Workspace", logo: current?.logo, color: current?.color)
                    Text(current?.name ?? (workspace.loading ? "Loading workspace…" : "Workspace unavailable")).lineLimit(1)
                    Spacer(); Image(systemName: "chevron.down").font(.caption)
                }.frame(minHeight: 44).padding(.horizontal, 12)
            }.accessibilityLabel("Switch workspace: \(current?.name ?? "Unavailable")")
            .task(id: auth.currentUserId) {
                while !Task.isCancelled {
                    await workspace.load()
                    do { try await Task.sleep(for: .seconds(30)) } catch { return }
                }
            }
            .fullScreenCover(isPresented: $showEditor) {
                NativeWorkspaceIdentityEditor(space: editing, account: editingFor) { openProjects() }
            }
        }
    }
}

private struct NativeSpaceTone { let name: String; let value: String }

struct NativeWorkspaceIdentityEditor: View {
    let space: NativeSpace?
    let account: String?
    let onSaved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var auth = AuthManager.shared
    @State private var name: String
    @State private var color: String
    @State private var logo: String
    @State private var photo: PhotosPickerItem?
    @State private var busy = false
    @State private var reading = false
    @State private var error: String?
    private let tones: [NativeSpaceTone] = [.init(name: "Neutral", value: "#5c5c5a"), .init(name: "Ink", value: "#1f1e1d"), .init(name: "Slate", value: "#4a5260"), .init(name: "Blue", value: "#2d5bd0"), .init(name: "Green", value: "#2f7a57"), .init(name: "Plum", value: "#6a4c9c"), .init(name: "Red", value: "#b3443b")]
    private var dirty: Bool { space == nil || name.trimmingCharacters(in: .whitespacesAndNewlines) != space?.name || color.lowercased() != space?.color?.lowercased() || logo != (space?.logo ?? "") }
    private var canSave: Bool { !busy && !reading && dirty && !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    init(space: NativeSpace?, account: String?, onSaved: @escaping () -> Void) {
        self.space = space; self.account = account; self.onSaved = onSaved
        _name = State(initialValue: space?.name ?? "")
        _color = State(initialValue: space?.color ?? "#5c5c5a")
        _logo = State(initialValue: space?.logo ?? "")
    }
    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                NativeSpaceStudioDrawer(name: name.isEmpty ? "Untitled Space" : name, color: color, logo: logo)
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        (Text(space == nil ? "Name your new Space. " : space?.kind == "private" ? "Name your Personal Space. " : "Name your Space. ").foregroundColor(.primary) + Text(space?.kind == "private" ? "Only you see it." : "This is how you and its members will see it.").foregroundColor(.secondary))
                            .font(.system(size: 22, weight: .semibold)).fixedSize(horizontal: false, vertical: true)
                        HStack(spacing: 14) {
                            PhotosPicker(selection: $photo, matching: .images) { NativeSpaceMark(name: name.isEmpty ? "Space" : name, logo: logo, color: color, size: 44) }.accessibilityLabel("Upload a Space logo").disabled(busy || reading)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Space logo").font(.subheadline.weight(.medium))
                                HStack(spacing: 8) {
                                    PhotosPicker(selection: $photo, matching: .images) { Text(reading ? "Preparing logo…" : logo.isEmpty ? "Upload" : "Replace") }.disabled(reading || busy)
                                    if !logo.isEmpty { Text("·").foregroundStyle(.tertiary); Button("Remove") { logo = "" }.disabled(busy || reading) }
                                }.font(.subheadline).frame(minHeight: 44)
                            }
                        }.padding(.top, 22)
                        HStack { Text("Name").font(.subheadline.weight(.medium)); Spacer(); if name.count >= 64 { Text("\(name.count)/80").font(.caption).foregroundStyle(.secondary) } }.padding(.top, 20)
                        TextField("Name this Space", text: $name).textFieldStyle(.roundedBorder).frame(minHeight: 44).onChange(of: name) { _, value in name = String(value.prefix(80)) }.disabled(busy).accessibilityLabel("Space name")
                        (Text("Color ").foregroundColor(.primary) + Text("· used when there is no logo").foregroundColor(.secondary)).font(.subheadline).padding(.top, 20)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 44, maximum: 44), spacing: 0)], alignment: .leading, spacing: 0) {
                            ForEach(tones, id: \.value) { tone in
                                Button { color = tone.value } label: {
                                    NativeSpaceMark(name: "", logo: nil, color: tone.value, size: 28).clipShape(Circle())
                                        .frame(width: 44, height: 44).overlay { if color.lowercased() == tone.value { Circle().stroke(Color.primary, lineWidth: 1.5).padding(4) } }
                                }.buttonStyle(.plain).accessibilityLabel(tone.name).accessibilityAddTraits(color.lowercased() == tone.value ? .isSelected : []).disabled(busy)
                            }
                        }.padding(.top, 8)
                        if let error { Text(error).font(.footnote).foregroundStyle(Theme.statusError).padding(.top, 12).accessibilityAddTraits(.updatesFrequently) }
                        Text("Projects and shared artifacts live in a Space. Chats, bots, tools and settings stay with your account.").font(.footnote).foregroundStyle(.secondary).padding(.top, 20)
                    }.padding(.horizontal, 22).padding(.top, 22).padding(.bottom, 30)
                }
            }
            .background(Color("BgPrimary"))
            .navigationTitle(space == nil ? "New Space" : "Space").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) { Button(busy ? "Saving…" : space == nil ? "Create" : "Save") { save() }.disabled(!canSave) }
            }
            .interactiveDismissDisabled(busy)
            .onChange(of: auth.currentUserId) { _, _ in dismiss() }
            .task(id: photo) {
                guard let photo else { return }
                reading = true
                defer { reading = false }
                do {
                    guard let data = try await photo.loadTransferable(type: Data.self), data.count <= 5 * 1024 * 1024, let image = UIImage(data: data) else { error = "Choose an image under 5 MB."; return }
                    let format = UIGraphicsImageRendererFormat(); format.scale = 1
                    let rendered = UIGraphicsImageRenderer(size: CGSize(width: 96, height: 96), format: format).image { _ in
                        let ratio = min(96 / image.size.width, 96 / image.size.height)
                        let size = CGSize(width: image.size.width * ratio, height: image.size.height * ratio)
                        image.draw(in: CGRect(x: (96 - size.width) / 2, y: (96 - size.height) / 2, width: size.width, height: size.height))
                    }
                    if let png = rendered.pngData() {
                        let value = "data:image/png;base64," + png.base64EncodedString()
                        guard value.count <= 65_536 else { error = "Choose a simpler logo."; return }
                        guard account == auth.currentUserId, !Task.isCancelled else { return }
                        logo = value; error = nil
                    }
                } catch { self.error = FriendlyErrorMessage.from(error) }
            }
        }
    }
    private func save() {
        guard account != nil, account == auth.currentUserId else { dismiss(); return }
        guard canSave else { return }
        busy = true; error = nil
        Task {
            defer { busy = false }
            do {
                let saved = try await NativeSpacesClient().identity(space?.id, name: name.trimmingCharacters(in: .whitespacesAndNewlines), color: color, logo: logo)
                guard account == auth.currentUserId else { return }
                await NativeWorkspaceContext.shared.load()
                guard account == auth.currentUserId else { return }
                NativeWorkspaceContext.shared.select(saved.id)
                onSaved(); dismiss()
            } catch { self.error = FriendlyErrorMessage.from(error) }
        }
    }
}

/// A cropped, noninteractive projection of the actual drawer, updated by the draft.
private struct NativeSpaceStudioDrawer: View {
    let name: String
    let color: String
    let logo: String
    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.primary.opacity(0.04)
            VStack(alignment: .leading, spacing: 4) {
                ShellWordmark(mode: .home).padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 4)
                HStack(spacing: 12) { NativeSpaceMark(name: name, logo: logo, color: color, size: 26); Text(name).font(.subheadline.weight(.semibold)).lineLimit(1); Spacer(); Image(systemName: "chevron.down").font(.caption) }.frame(minHeight: 48).padding(.horizontal, 20)
                Label("Projects", systemImage: "folder").frame(minHeight: 44).padding(.horizontal, 22)
                Label("Artifacts", systemImage: "square.grid.2x2").frame(minHeight: 44).padding(.horizontal, 22)
            }.frame(width: 260, height: 320, alignment: .topLeading).background(Color("BgPrimary"), in: RoundedRectangle(cornerRadius: 26))
                .overlay(RoundedRectangle(cornerRadius: 26).stroke(Color.primary.opacity(0.08), lineWidth: 1))
                .padding(.leading, 28).padding(.top, 18)
        }.frame(maxWidth: .infinity).frame(height: 168).clipped().accessibilityHidden(true).allowsHitTesting(false)
    }
}
