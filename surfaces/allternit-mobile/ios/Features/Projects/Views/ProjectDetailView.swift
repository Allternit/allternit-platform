import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Project detail in the desktop project page's layout (allternit-ai
/// ChatProjectDetail → BaseProjectView + ProjectCoordinatorWorkspace): a
/// "Projects / name" breadcrumb, the hero band (folder mark, serif name,
/// description, the actions, section tabs) following the theme, then Overview
/// (the project intro, "Start a thread", the coordinator conversation and the
/// threads), Delegate and Board (the project pane, full screen as on the web's
/// phone) or Details (status page, memory, "Add files" / "Add instructions",
/// the instructions editor → PUT …/projects/:id, the attached files), and the
/// composer at the bottom, which sends to the project's coordinator.
///
/// The old live backend has no files routes and doesn't persist
/// `metadata.projectId` on session create, so the files list renders its
/// error state and the chats section its empty state there; both light up on
/// a backend with the Phase-3 routes.
struct ProjectDetailView: View {
    let project: CoworkProject
    /// "+ New chat": selects this project and starts a fresh conversation
    /// stamped with it (handled by the sidebar, which owns the session id).
    let onNewChat: (CoworkProject) -> Void
    /// Tapping a chat row opens it in Home.
    let onOpenChat: (AgentSession) -> Void
    /// A new project made with "Cover and pad": opens the cover editor on arrival.
    var opensLook = false

    @StateObject private var projectStore = ProjectStore.shared
    @ObservedObject private var library = ProjectsLibraryStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @Environment(\.dismiss) private var dismiss
    @StateObject private var dictation = DictationController()
    @StateObject private var composerAttachments = AttachmentStore()

    @State private var instructions: String
    /// Holds the model that runs a runtime send until it finishes (its task keeps only a weak reference).
    @State private var runtimeThread: ChatViewModel?
    @State private var isEditingInstructions = false
    @State private var isSavingInstructions = false
    @State private var files: [CoworkProjectFile] = []
    @State private var filesError: String? = nil
    @State private var chats: [AgentSession] = []
    @State private var actionError: String? = nil

    @State private var isAddFilesDialogPresented = false
    @State private var isPhotosPickerPresented = false
    @State private var isFilePickerPresented = false
    @State private var selectedPhotoItems: [PhotosPickerItem] = []

    @State private var isDeleteConfirmPresented = false
    @State private var section: Section = .overview
    @State private var sheet: DetailSheet? = nil
    @State private var statusRecord: ProjectStatusRecord? = nil
    @StateObject private var looks: ProjectLookStore
    @ObservedObject private var backdrops = StageBackdropStore.shared
    // The project pad (tab card, Pad | List, edit sheet). `looks` stays for
    // projects that still draw an old Style, and for the Customize sheet.
    @StateObject private var padStore: ProjectPadStore
    @ObservedObject private var padTemplates = PadTemplatesStore.shared
    @State private var folderAppearance: Appearance? = nil

    // The project's coordinator (project-workspaces): registered on first use.
    @State private var coordinatorId: String? = nil
    @State private var messages: [ProjectMessage] = []
    @State private var projectArtifacts: [ArtifactV2Summary] = []
    @State private var artifactsError: String?
    @State private var serverThreads: [BotThread] = []
    @State private var draft = ""
    @State private var isSending = false
    @State private var composerError: String? = nil
    @State private var dictationBase = ""
    @State private var isDictating = false

    /// The hero band's tabs the phone has (desktop: Overview · Delegate ·
    /// Board · Details · Browser). Delegate and Board open the pane.
    private enum Section: String, CaseIterable {
        case overview, delegate, board, details
        var label: String { rawValue.capitalized }
        var icon: String? {
            switch self {
            case .overview: return "list.bullet"
            case .delegate: return "checklist"
            case .board: return "square.grid.2x2"
            case .details: return nil
            }
        }
    }

    private enum DetailSheet: String, Identifiable {
        case customize, settings, edit, memory, status, padEdit
        var id: String { rawValue }
    }

    private let projectsClient = ProjectsClient()
    private let chatClient = AgentChatClient()

    init(project: CoworkProject,
         onNewChat: @escaping (CoworkProject) -> Void,
         onOpenChat: @escaping (AgentSession) -> Void,
         opensLook: Bool = false) {
        self.project = project
        self.opensLook = opensLook
        _looks = StateObject(wrappedValue: ProjectLookStore(scope: "project:chat:\(project.id)"))
        // Chat projects are the web's cowork projects (`project:cowork:<id>`);
        // a look an older build saved under `project:chat:<id>` is converted once.
        _padStore = StateObject(wrappedValue: ProjectPadStore(
            scope: ProjectPadStore.scope(mode: "cowork", id: project.id),
            mode: .chat,
            legacyLookScopes: ["project:chat:\(project.id)"],
            defaultTemplate: PadTemplatesStore.shared.loaded ? PadTemplatesStore.shared.defaultTemplate(for: .chat) : nil))
        self.onNewChat = onNewChat
        self.onOpenChat = onOpenChat
        _instructions = State(initialValue: project.instructions ?? "")
        _isEditingInstructions = State(initialValue: (project.instructions ?? "").isEmpty)
    }

    /// The live store record (rename/instructions saves land here); falls
    /// back to the value captured on push.
    private var liveProject: CoworkProject {
        projectStore.project(withId: project.id) ?? project
    }

    private var libraryRow: LibraryProject? {
        library.projects(from: [liveProject]).first { $0.mode == .chat && $0.nativeId == project.id }
    }
    private var scope: BackdropScope { .project(project.id) }
    @Environment(\.activeLook) private var activeLook
    private var lookPage: LookScreen {
        LookScreen(surface: .project, scope: .project(mode: "cowork", id: project.id))
    }
    private var workspaceKey: String { "chat-\(project.id)" }
    private var memorySessionIds: Set<String> {
        Set(chats.map(\.id)).union(serverThreads.compactMap(\.currentSessionId))
    }

    var body: some View {
        VStack(spacing: 0) {
            breadcrumb
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    hero
                    VStack(alignment: .leading, spacing: 24) {
                        if let actionError {
                            Text(actionError)
                                .font(.caption)
                                .foregroundColor(Theme.statusWarning)
                        }
                        if section == .overview {
                            projectPadCard
                        } else {
                            ProjectStatusCard(projectId: coordinatorId ?? project.id) { sheet = .status }
                            ProjectCard(title: "Memory") {
                                ProjectTextButton("View memory") { sheet = .memory }
                            } content: {
                                ProjectCardNote("Project memory will show here after a few chats.")
                            }
                            addButtonsRow
                            instructionsSection
                            filesSection
                            ProjectFolderCard(projectId: project.id, title: liveProject.title) { saveFolder($0) }
                        }
                    }
                    .padding(.horizontal, 20)
                    .padding(.top, 28)
                    .padding(.bottom, 24)
                }
            }
            composerCard
        }
        .background {
            let variant = backdrops.variant(for: .project, scope: scope)
            if activeLook != nil {
                LookPageBackground(today: .clear)
            } else if variant == "plain" {
                Color("BgPrimary").edgesIgnoringSafeArea(.all)
            } else {
                StageBackdropView(variant: variant, colors: StageBackdrops.sampleColors)
                    .ignoresSafeArea()
                    .allowsHitTesting(false)
            }
        }
        .lookOnGlass()
        .lookScreen(lookPage)
        .toolbar(.hidden, for: .navigationBar)
        .fullScreenCover(isPresented: Binding(get: { sheet?.id == DetailSheet.customize.id }, set: { if !$0 { sheet = nil } })) {
            sheetContent(.customize)
        }
        .sheet(item: Binding(get: { sheet?.id == DetailSheet.customize.id ? nil : sheet }, set: { sheet = $0 })) { which in
            sheetContent(which)
        }
        .onChange(of: dictation.transcript) { _, transcript in
            if isDictating { draft = dictationBase + transcript }
        }
        .onChange(of: dictation.isRecording) { _, recording in
            if !recording && isDictating {
                draft = dictationBase + dictation.transcript
                isDictating = false
            }
        }
        .alert("Delete this project?", isPresented: $isDeleteConfirmPresented) {
            Button(holdTitle: "Delete", role: .destructive) { deleteProject() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Supported projects and captured children move to Recently deleted for up to 30 days. Older runtimes may delete permanently.")
        }
        .confirmationDialog("Add files", isPresented: $isAddFilesDialogPresented, titleVisibility: .visible) {
            Button("Photos") { isPhotosPickerPresented = true }
            Button("Files") { isFilePickerPresented = true }
            Button("Cancel", role: .cancel) {}
        }
        .photosPicker(
            isPresented: $isPhotosPickerPresented,
            selection: $selectedPhotoItems,
            maxSelectionCount: 5,
            matching: .images
        )
        .sheet(isPresented: $isFilePickerPresented) {
            DocumentPicker { url in stagePickedFile(url) }
        }
        .onChange(of: selectedPhotoItems) { _, items in
            guard !items.isEmpty else { return }
            stagePickedPhotos(items)
            selectedPhotoItems = []
        }
        .task {
            padStore.load()
            if opensLook, sheet == nil { Haptics.light(); sheet = .customize }
            if !padTemplates.loaded && !padTemplates.loading { padTemplates.load() }
            folderAppearance = try? await AppearanceClient(client: .shared).appearance(key: AppearanceClient.projectKey(mode: "cowork", id: project.id))
        }
        .onChange(of: padTemplates.doc) { _, _ in
            padStore.setDefaultTemplate(padTemplates.loaded ? padTemplates.defaultTemplate(for: .chat) : nil)
        }
        .onDisappear { Task { await padStore.flush() } }
        .task {
            await loadFiles()
            await loadChats()
            coordinatorId = try? await BotProjectClient.shared.workspaceProjectId(key: workspaceKey)
            while !Task.isCancelled {
                await refreshCoordinator()
                statusRecord = try? await BotProjectClient.shared.status(projectId: coordinatorId ?? project.id)
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    // MARK: - Sheets

    @ViewBuilder
    private func sheetContent(_ which: DetailSheet) -> some View {
        switch which {
        case .customize:
            ProjectCustomizeView(
                title: liveProject.title, mode: "chat",
                key: AppearanceClient.projectKey(mode: "cowork", id: project.id),
                initial: folderAppearance,
                screen: lookPage, pad: padStore,
                onSaved: { folderAppearance = $0 }
            ) {
                NativeProjectDetailsView(projectId: project.id, title: liveProject.title, description: liveProject.description ?? "") { projectStore.fetchProjectsIfNeeded(force: true) }
            } manage: {
                if let libraryRow {
                    Button(libraryRow.isArchived ? "Unarchive" : "Archive") { library.toggleArchive(libraryRow) }.frame(minHeight: 44)
                }
                Button("Delete", role: .destructive) { sheet = nil; isDeleteConfirmPresented = true }.frame(minHeight: 44)
            }
        case .settings:
            ProjectSettingsSheet(projectId: project.id, screen: lookPage, colors: StageBackdrops.sampleColors,
                                 note: "Appearance is saved on this device. Instructions are saved with the project.",
                                 placeholder: "How should the coordinator manage this project?")
                .onDisappear { projectStore.fetchProjectsIfNeeded(force: true) }
        case .edit:
            ProjectDetailSettingsSheet(
                title: liveProject.title, details: liveProject.description ?? "",
                appearance: folderAppearance,
                onCoverAndPad: { sheet = .customize }
            ) { title, details in
                try await BotProjectClient.shared.saveDetails(projectId: project.id, title: title, description: details)
                projectStore.fetchProjectsIfNeeded(force: true)
            }
        case .memory:
            ProjectMemorySheet(sessionIds: memorySessionIds)
        case .padEdit:
            PadEditSheet(store: padStore, templates: padTemplates, isStyle: padStore.pad.layout.style != nil)
        case .status:
            ProjectStatusSheet(projectId: coordinatorId ?? project.id) { projectStore.fetchProjectsIfNeeded(force: true) }
        }
    }

    // MARK: - Desktop chrome

    /// "Projects / name".
    private var breadcrumb: some View {
        HStack(spacing: 8) {
            Button { dismiss() } label: {
                HStack(spacing: 4) {
                    Image(systemName: "chevron.left").font(.system(size: 13, weight: .semibold))
                    Text("Projects")
                }
                .foregroundColor(Color.lookSecondary)
                .frame(height: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Back to Projects")
            Text("/").foregroundColor(Color.lookTertiary)
            Text(liveProject.title)
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .font(.system(size: 14))
        .padding(.horizontal, 16)
        .background(activeLook == nil ? Color("BgPrimary") : Color.clear)
    }

    /// The hero band: folder mark, serif name, description, section tabs.
    private var hero: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(alignment: .top, spacing: 16) {
                Image(systemName: "folder")
                    .font(.system(size: 46, weight: .regular))
                    .foregroundColor(Color("TextPrimary"))
                VStack(alignment: .leading, spacing: 6) {
                    Button { sheet = .edit } label: {
                        Text(liveProject.title)
                            .font(.system(size: 28, design: .serif))
                            .foregroundColor(Color("TextPrimary"))
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint("Rename project")
                    if let description = liveProject.description, !description.isEmpty {
                        Text(description)
                            .font(.system(size: 14))
                            .foregroundColor(Color.lookSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            actionsRow
            HStack(spacing: 4) {
                ForEach(Section.allCases, id: \.self) { tab in
                    let on = section == tab
                    Button { select(tab) } label: {
                        HStack(spacing: 6) {
                            if let icon = tab.icon { Image(systemName: icon).font(.system(size: 12)) }
                            Text(tab.label)
                        }
                        .font(.system(size: 13, weight: on ? .medium : .regular))
                        .foregroundColor(on ? Color("TextPrimary") : Color.lookSecondary)
                        .padding(.horizontal, 8)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(on ? Color("BgPanel").opacity(0.7) : Color.clear).padding(.vertical, 6))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 24)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            // The project's own look when it has one, else a quiet band in the theme.
            if activeLook != nil {
                Color.clear
            } else if let own = backdrops.own(scope) {
                StageBackdropView(variant: own, colors: [], size: .compact)
                    .allowsHitTesting(false)
                    .clipped()
            } else {
                ZStack {
                    Color("BgTertiary")
                    RadialGradient(colors: [Color("FillNeutral"), .clear],
                                   center: .init(x: 0.62, y: 0.9), startRadius: 4, endRadius: 260)
                }
            }
        }
        // A solid band with a crisp 1 px edge, no fade into the page (Desktop R64).
        .overlay(alignment: .bottom) {
            Rectangle().fill(Color.black.opacity(0.10)).frame(height: 1)
        }
    }

    /// Customize appearance · settings · pin · ⋮ (BaseProjectView headerActions).
    private var actionsRow: some View {
        HStack(spacing: 2) {
            Spacer(minLength: 4)
            if let libraryRow {
                ProjectIconButton(systemName: libraryRow.isFavorite ? "pin.fill" : "pin",
                                  label: libraryRow.isFavorite ? "Unpin project" : "Pin project") {
                    library.toggleFavorite(libraryRow)
                }
            }
            Button { sheet = .customize } label: {
                Image(systemName: "slider.horizontal.3")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 44, height: 44)
                    .background(Circle().fill(Color("BgPanel")))
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Catalog")
        }
    }

    // MARK: - Pad

    private var padThreads: [PadThread] {
        let fromChats = chats.map { chat in
            PadThread(id: chat.id, title: chat.name ?? "Chat", at: ProjectBoardData.date(chat.updatedAt), open: { onOpenChat(chat) })
        }
        let fromBot = serverThreads.filter { !$0.incognito }.map { t in
            PadThread(id: t.id, title: t.title, at: ProjectBoardData.date(t.lastActivityAt), open: { navigator.openThread(t) })
        }
        return fromChats + fromBot
    }

    /// The tab card (folder tab, mode, Needs-you bar, Pad | List, Edit).
    private var projectPadCard: some View {
        let data = boardData
        return ProjectPadCard(
            store: padStore,
            looks: looks,
            data: data,
            threads: padThreads,
            title: liveProject.title,
            modeLabel: "Chat project",
            colorHex: folderAppearance?.color ?? Appearance.defaultColor,
            onEdit: { sheet = .padEdit },
            onNeeds: { (data.needsYou.first?.open ?? { sheet = .status })() },
            onStatus: { sheet = .status },
            alContent: AnyView(VStack(alignment: .leading, spacing: 16) {
                if chats.isEmpty && serverThreads.isEmpty { overviewIntro }
                ProjectStatusCard(projectId: coordinatorId ?? project.id) { sheet = .status }
                NativeProjectStatusTable(data: data)
                ProjectConversationView(messages: messages, threads: serverThreads, onOpenThread: { navigator.openThread($0) })
            }),
            threadsContent: AnyView(VStack(alignment: .leading, spacing: 12) {
                if let artifactsError { Text(artifactsError).font(.footnote).foregroundStyle(Theme.statusWarning) }
                NativeProjectThreadsView(scope: "cowork:\(project.id)", threads: serverThreads, artifacts: projectArtifacts,
                    extra: AnyView(chatsSection), onChanged: { await refreshCoordinator() })
                NavigationLink("Drive · read only") { NativeDriveView(targetKind: "project", targetId: project.id) }
            })
        )
    }

    private var boardData: ProjectBoardData {
        let columns: [String: ProjectBoardWork.Column] = ["waiting": .needsYou, "working": .working, "queued": .queued, "idle": .queued, "resolved": .done]
        var work = chats.map { chat in
            ProjectBoardWork(id: chat.id, title: chat.name ?? "Chat", column: .working, owner: nil,
                             at: ProjectBoardData.date(chat.updatedAt), open: { onOpenChat(chat) })
        }
        work += serverThreads.filter { !$0.incognito }.map { t in
            ProjectBoardWork(id: t.id, title: t.title, column: columns[t.group] ?? .queued, owner: nil,
                             at: ProjectBoardData.date(t.lastActivityAt), open: { navigator.openThread(t) })
        }
        let made = files.map { ProjectBoardMade(id: $0.id, name: $0.name, kind: "File", open: nil) }
        return ProjectBoardData(status: statusRecord, work: work, people: [], made: made)
    }

    private func select(_ tab: Section) {
        switch tab {
        case .overview, .details:
            section = tab
        case .delegate:
            openPane(.delegate)
        case .board:
            openPane(.board)
        }
    }

    /// The pane works on the coordinator's project, registered on first use.
    private func openPane(_ kind: ProjectPaneKind) {
        Task {
            do {
                let id = try await ensureCoordinator()
                navigator.open(.projectPane(ProjectPaneContext(id: id, title: liveProject.title, botIds: []), kind))
            } catch {
                actionError = "Couldn't open \(kind.label): \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    /// The project intro over its threads (BaseProjectView empty header).
    private var overviewIntro: some View {
        VStack(alignment: .leading, spacing: 8) {
            Image(systemName: "folder")
                .font(.system(size: 20))
                .foregroundColor(Color("TextPrimary"))
            Text(liveProject.title)
                .font(.system(size: 26, design: .serif))
                .foregroundColor(Color("TextPrimary"))
            if let description = liveProject.description, !description.isEmpty {
                Text(description)
                    .font(.system(size: 15))
                    .foregroundColor(Color.lookSecondary)
            }
            Text("Keep goals, decisions, and updates here with your project coordinator. Open a thread alongside this conversation for a specific task.")
                .font(.system(size: 15))
                .foregroundColor(Color.lookSecondary)
                .fixedSize(horizontal: false, vertical: true)
            Button { onNewChat(liveProject) } label: {
                HStack(spacing: 8) {
                    Image(systemName: "plus").font(.system(size: 13))
                    Text("Start a thread")
                }
                .font(.system(size: 15))
                .foregroundColor(Color.lookSecondary)
                .padding(.leading, 12)
                .frame(height: 36)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }

    /// The composer at the bottom: sends to the project's coordinator
    /// (ProjectCoordinatorWorkspace `sendCoordinator`), with Threads (N) under it.
    private var composerCard: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let composerError {
                Text(composerError)
                    .font(.system(size: 12))
                    .foregroundColor(Theme.statusError)
                    .padding(.horizontal, 4)
            }
            ComposerView(
                inputText: $draft,
                attachmentStore: composerAttachments,
                isStreaming: false,
                isSendDisabled: isSending,
                hasActiveSession: false,
                // The thread deck, bottom row only (item 64).
                deck: .compact,
                onSend: { staged in sendToCoordinator(staged) },
                onStop: {},
                onVoiceMode: toggleDictation,
                placeholderOverride: "Ask your coordinator a question or start work…",
                showsAttach: true
            )
            .onAppear { BotAttachmentUpload.bind(composerAttachments) }
            HStack {
                Spacer()
                Button {
                    if let coordinatorId {
                        navigator.open(.projectPane(ProjectPaneContext(id: coordinatorId, title: liveProject.title, botIds: []), .threads))
                    } else {
                        section = .overview
                    }
                } label: {
                    Text("Threads (\(chats.count + serverThreads.count))")
                        .font(.system(size: 13))
                        .foregroundColor(Color.lookSecondary)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 6)
        // Desktop R64: solid only up to ~52 pt above the bottom, transparent by
        // ~96 pt, so the page never sits under a tall fog.
        .background(alignment: .bottom) {
            LinearGradient(stops: [
                .init(color: Color("BgPrimary"), location: 0),
                .init(color: Color("BgPrimary"), location: 52.0 / 96.0),
                .init(color: Color("BgPrimary").opacity(0), location: 1),
            ], startPoint: .bottom, endPoint: .top)
            .frame(height: 96)
            .allowsHitTesting(false)
        }
        .background(alignment: .bottom) {
            (activeLook == nil ? Color("BgPrimary") : Color.clear).frame(height: 52).ignoresSafeArea(edges: .bottom)
        }
    }

    /// Files upload first and ride the send. The composer empties its strip as
    /// this returns, so a send that fails (or never starts) puts them back.
    private func sendToCoordinator(_ staged: [StagedAttachment]) {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isSending else { Task { composerAttachments.restore(staged) }; return }
        // Contract E: a "To: <runtime>" chip sends this project's message to that runtime
        // (the same picker, chip and `sendToRuntime` path as chat), in a new thread of the project.
        if staged.isEmpty, let runtimeId = RuntimeTargetStore.shared.target?.id {
            isSending = true
            composerError = nil
            draft = ""
            let model = ChatViewModel()
            runtimeThread = model
            model.sessionContext.originSurface = "cowork"
            model.sessionContext.projectId = project.id
            model.sendToRuntime(
                text, runtimeId: runtimeId,
                onStarted: { session in
                    isSending = false
                    runtimeThread = nil
                    if let session { onOpenChat(session) }
                },
                onFailed: { message in
                    isSending = false
                    runtimeThread = nil
                    draft = text
                    composerError = FriendlyErrorMessage.from(message)
                }
            )
            return
        }
        isSending = true
        composerError = nil
        draft = ""
        Task {
            defer { isSending = false }
            do {
                let refs = try await BotAttachmentUpload.refs(for: staged, store: composerAttachments)
                let id = try await ensureCoordinator()
                try await BotModeClient.shared.sendToCoordinator(projectId: id, text: text, attachments: refs)
                composerAttachments.release(staged.map(\.id))
                section = .overview
                await refreshCoordinator()
            } catch {
                draft = text
                composerAttachments.restore(staged)
                composerError = (error as? BotAttachmentUpload.Failure)?.errorDescription
                    ?? "Your coordinator didn't get that. Try sending it again."
            }
        }
    }

    private func ensureCoordinator() async throws -> String {
        if let coordinatorId { return coordinatorId }
        let id = try await BotProjectClient.shared.registerWorkspace(
            key: workspaceKey, nativeId: project.id, mode: "chat",
            title: liveProject.title, description: liveProject.description,
            directory: ProjectFolderStore.shared.folder(for: project.id)?.path
        )
        coordinatorId = id
        return id
    }

    /// The folder reaches the project's worker sessions through the workspace
    /// settings. Not registered yet: `ensureCoordinator` sends it on first use.
    private func saveFolder(_ path: String?) {
        guard coordinatorId != nil else { return }
        Task {
            do {
                try await BotProjectClient.shared.setWorkspaceDirectory(
                    key: workspaceKey, nativeId: project.id, mode: "chat",
                    title: liveProject.title, description: liveProject.description, directory: path
                )
            } catch {
                actionError = "Couldn't save the folder: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private func refreshCoordinator() async {
        guard let coordinatorId else { return }
        if let loaded = try? await BotProjectClient.shared.messages(projectId: coordinatorId) { messages = loaded }
        do {
            serverThreads = try await BotModeClient.shared.listProjectThreads(projectId: coordinatorId)
            let ids = memorySessionIds
            var query = ArtifactV2ListQuery(); query.limit = 100
            var found: [ArtifactV2Summary] = []
            repeat {
                let page = try await ArtifactsV2Client.shared.list(query)
                found += page.items.filter { $0.origin?.sessionId.map(ids.contains) ?? false }
                query.cursor = page.nextCursor
            } while query.cursor != nil && !Task.isCancelled
            projectArtifacts = found; artifactsError = nil
        } catch { artifactsError = "Couldn't refresh threads or artifacts. \(FriendlyErrorMessage.from(error))" }
    }

    private func toggleDictation() {
        if isDictating {
            dictation.stop()
            return
        }
        var base = draft
        if !base.isEmpty, !base.hasSuffix(" ") { base += " " }
        dictationBase = base
        isDictating = true
        Task { await dictation.start() }
    }

    // MARK: - Sections

    /// Claude's project page leads with these two affordances.
    private var addButtonsRow: some View {
        HStack(spacing: 12) {
            addButton(icon: "doc.badge.plus", label: "Add files") {
                isAddFilesDialogPresented = true
            }
            addButton(icon: "text.badge.plus", label: "Add instructions") {
                isEditingInstructions = true
            }
        }
    }

    private func addButton(icon: String, label: String, action: @escaping () -> Void) -> some View {
        Button(action: {
            Haptics.light()
            action()
        }) {
            VStack(spacing: 8) {
                Image(systemName: icon)
                    .font(.system(size: 22, weight: .medium))
                Text(label)
                    .font(.system(size: 12, weight: .medium))
            }
            .foregroundColor(Color("TextPrimary"))
            .frame(maxWidth: .infinity)
            .frame(height: 76)
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusLG)
                    .stroke(Theme.borderWarmDefault, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    // MARK: Instructions

    private var instructionsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Instructions")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color.lookSecondary)

            if isEditingInstructions {
                TextEditor(text: $instructions)
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .scrollContentBackground(.hidden)
                    .frame(minHeight: 120)
                    .padding(10)
                    .background(Color("BgPanel"))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                    .overlay(
                        RoundedRectangle(cornerRadius: Theme.radiusMD)
                            .stroke(Theme.borderWarmDefault, lineWidth: 1)
                    )

                HStack(spacing: 12) {
                    Button(action: saveInstructions) {
                        Text(isSavingInstructions ? "Saving…" : "Save")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(Color("BgPrimary"))
                            .padding(.horizontal, 14)
                            .frame(height: 32)
                            .background(Color("AccentPrimary"))
                            .clipShape(Capsule())
                    }
                    .disabled(isSavingInstructions)

                    if !(liveProject.instructions ?? "").isEmpty {
                        Button("Cancel") {
                            instructions = liveProject.instructions ?? ""
                            isEditingInstructions = false
                        }
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color.lookSecondary)
                    }
                }
            } else {
                Button(action: {
                    Haptics.light()
                    isEditingInstructions = true
                }) {
                    Text(liveProject.instructions ?? "")
                        .font(.subheadline)
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(Color("BgPanel"))
                        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                        .overlay(
                            RoundedRectangle(cornerRadius: Theme.radiusMD)
                                .stroke(Theme.borderWarmDefault, lineWidth: 1)
                        )
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: Files

    private var filesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Files")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color.lookSecondary)

            if let filesError {
                FriendlyInlineStateView(
                    style: .error,
                    icon: "exclamationmark.triangle",
                    title: "Couldn't load files",
                    message: FriendlyErrorMessage.from(filesError),
                    actionTitle: "Retry",
                    action: {
                        Task { await loadFiles() }
                    }
                )
            } else if files.isEmpty {
                FriendlyInlineStateView(
                    style: .empty,
                    title: "No files yet",
                    message: "Add files to give every chat in this project the same context.",
                    art: .sheets
                )
            } else {
                VStack(spacing: 8) {
                    ForEach(files) { file in
                        fileRow(file)
                    }
                }
            }
        }
    }

    private func fileRow(_ file: CoworkProjectFile) -> some View {
        HStack(spacing: 12) {
            Image(systemName: Self.icon(for: file.mediaType))
                .font(.system(size: 15, weight: .medium))
                .foregroundColor(Color("AccentPrimary"))
                .frame(width: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(file.name)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                if let mediaType = file.mediaType {
                    Text(mediaType)
                        .font(.caption)
                        .foregroundColor(Color.lookSecondary)
                }
            }
            Spacer()
            Button(holdRole: .destructive, action: { deleteFile(file) }) {
                Image(systemName: "trash")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color.lookSecondary)
                    .frame(width: 32, height: 32)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusMD)
                .stroke(Theme.borderWarmDefault, lineWidth: 1)
        )
    }

    private static func icon(for mediaType: String?) -> String {
        guard let mediaType else { return "doc" }
        if mediaType.hasPrefix("image/") { return "photo" }
        if mediaType == "application/pdf" { return "doc.richtext" }
        if mediaType.hasPrefix("text/") { return "doc.text" }
        return "doc"
    }

    // MARK: Chats

    private var chatsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Threads (\(chats.count))")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color.lookSecondary)
                Spacer()
                Button(action: {
                    Haptics.light()
                    onNewChat(liveProject)
                }) {
                    HStack(spacing: 6) {
                        Image(systemName: "plus")
                            .font(.system(size: 12, weight: .semibold))
                        Text("New chat")
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 14)
                    .frame(height: 32)
                    .background(Color("BgSecondary"))
                    .clipShape(Capsule())
                    .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                }
            }

            ProjectMembershipView(projectId: project.id, onOpen: onOpenChat)

            if chats.isEmpty {
                FriendlyInlineStateView(
                    style: .empty,
                    title: "No threads yet",
                    message: "Start one from the composer.",
                    art: .envelope
                )
            } else {
                VStack(spacing: 8) {
                    ForEach(chats) { session in
                        Button(action: {
                            Haptics.light()
                            onOpenChat(session)
                        }) {
                            HStack(spacing: 12) {
                                Image(systemName: "bubble.left")
                                    .font(.subheadline)
                                    .foregroundColor(Color.lookSecondary)
                                Text(session.displayTitle)
                                    .font(.system(size: 14, weight: .medium))
                                    .foregroundColor(Color("TextPrimary"))
                                    .lineLimit(1)
                                Spacer()
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundColor(Color.lookSecondary)
                            }
                            .padding(.horizontal, 14)
                            .frame(height: 48)
                            .background(Color("BgPanel"))
                            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                            .overlay(
                                RoundedRectangle(cornerRadius: Theme.radiusMD)
                                    .stroke(Theme.borderWarmDefault, lineWidth: 1)
                            )
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    // MARK: - Actions

    private func deleteProject() {
        Task {
            do {
                try await projectStore.deleteProject(id: project.id)
                dismiss()
            } catch {
                actionError = "Couldn't delete the project: \(error.localizedDescription)"
            }
        }
    }

    private func saveInstructions() {
        isSavingInstructions = true
        Task {
            do {
                try await projectStore.saveInstructions(id: project.id, instructions: instructions)
                isEditingInstructions = instructions.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            } catch {
                actionError = "Couldn't save instructions: \(error.localizedDescription)"
            }
            isSavingInstructions = false
        }
    }

    private func loadFiles() async {
        do {
            files = try await projectsClient.listFiles(projectId: project.id)
            filesError = nil
        } catch is CancellationError {
            // View went away mid-flight — keep current state.
        } catch {
            filesError = error.localizedDescription
        }
    }

    /// Chats stamped with this project's id — filtered client-side on
    /// `metadata.project_id` (AgentSession.projectId).
    private func loadChats() async {
        do {
            let envelope: AgentSessionListResponse = try await APIClient.shared.get(path: "agent-sessions")
            chats = envelope.sessions
                .filter { $0.projectId == project.id }
                .sorted { $0.updatedAt > $1.updatedAt }
        } catch {
            // The section falls back to its empty state; the banner above
            // already carries the failure when it's actionable.
        }
    }

    // MARK: - File staging (Add files)

    private func stagePickedPhotos(_ items: [PhotosPickerItem]) {
        Task {
            for (index, item) in items.enumerated() {
                guard let data = try? await item.loadTransferable(type: Data.self) else { continue }
                let mediaType = item.supportedContentTypes.first?.preferredMIMEType ?? "image/jpeg"
                await attachFile(data: data, filename: "photo-\(index + 1).jpg", mediaType: mediaType)
            }
        }
    }

    private func stagePickedFile(_ url: URL) {
        guard let data = try? Data(contentsOf: url) else {
            filesError = "Couldn't read that file."
            return
        }
        let mediaType = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType
            ?? "application/octet-stream"
        Task { await attachFile(data: data, filename: url.lastPathComponent, mediaType: mediaType) }
    }

    /// Uploads the blob (POST /api/v1/uploads), then records the metadata
    /// row on the project. A failure on either call surfaces under the Files
    /// section.
    private func attachFile(data: Data, filename: String, mediaType: String) async {
        do {
            let upload = try await chatClient.upload(
                name: filename,
                mediaType: mediaType,
                dataBase64: data.base64EncodedString()
            )
            try await projectsClient.addFile(
                projectId: project.id,
                name: filename,
                url: upload.url,
                uploadId: upload.uploadId,
                mediaType: mediaType
            )
            await loadFiles()
        } catch {
            filesError = "Couldn't attach \(filename): \(error.localizedDescription)"
        }
    }

    private func deleteFile(_ file: CoworkProjectFile) {
        Task {
            do {
                try await projectsClient.deleteFile(projectId: project.id, fileId: file.id)
                files.removeAll { $0.id == file.id }
            } catch {
                filesError = "Couldn't remove \(file.name): \(error.localizedDescription)"
            }
        }
    }
}


// MARK: - Project settings sheet (phone calm step 27)

/// Name and description with the folder cover on top, ✕ left / ✓ right, and a
/// "Cover and pad" row that opens the existing cover and pad editor.
private struct ProjectDetailSettingsSheet: View {
    let appearance: Appearance?
    let onCoverAndPad: () -> Void
    let onSave: @MainActor (String, String) async throws -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var title: String
    @State private var details: String
    @State private var saving = false
    @State private var error: String?

    init(title: String, details: String, appearance: Appearance?,
         onCoverAndPad: @escaping () -> Void,
         onSave: @escaping @MainActor (String, String) async throws -> Void) {
        self.appearance = appearance
        self.onCoverAndPad = onCoverAndPad
        self.onSave = onSave
        _title = State(initialValue: title)
        _details = State(initialValue: details)
    }

    private var trimmedTitle: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            DockingTitleList(title: "Project settings", grouped: true) {
                Section {
                    HStack {
                        Spacer()
                        FolderCoverView(title: trimmedTitle.isEmpty ? "Project" : trimmedTitle, mode: "chat",
                                        appearance: appearance, width: 110, flat: true)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel("Folder cover for \(trimmedTitle)")
                        Spacer()
                    }
                    .listRowBackground(Color.clear)
                }
                Section {
                    Button {
                        Haptics.light()
                        onCoverAndPad()
                    } label: {
                        HStack {
                            Text("Cover and pad")
                            Spacer()
                            Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold))
                        }
                        .frame(minHeight: 44)
                    }
                    .foregroundColor(Color("TextPrimary"))
                }
                Section("Name") {
                    TextField("Name this project", text: $title)
                }
                Section("Description") {
                    TextField("What is this project about?", text: $details, axis: .vertical)
                        .lineLimit(3...8)
                }
                if let error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .navigationTitle("Project settings")
            .navigationBarTitleDisplayMode(.inline)
            .dockSheetBar()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: { Image(systemName: "xmark") }
                        .accessibilityLabel("Close")
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button { save() } label: { Image(systemName: "checkmark") }
                        .accessibilityLabel("Save")
                        .disabled(saving || trimmedTitle.isEmpty)
                }
            }
        }
        .onAppear { Haptics.light() }
        .presentationDetents([.large])
    }

    private func save() {
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                try await onSave(trimmedTitle, details.trimmingCharacters(in: .whitespacesAndNewlines))
                dismiss()
            } catch {
                self.error = "Couldn't save the project details. Try again."
            }
        }
    }
}
