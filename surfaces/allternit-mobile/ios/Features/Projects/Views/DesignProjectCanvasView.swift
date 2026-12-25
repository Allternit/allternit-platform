import SwiftUI

/// One design project on the phone: the web's Design canvas
/// (`/editor/design/:projectId`), the page an artifact session's Design pane
/// uses, under a Close that saves first.
struct DesignProjectCanvasView: View {
    let project: WorkspaceLibraryProject
    /// Just made here, so there's no canvas elsewhere to wait for.
    var createdHere = false

    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var library = ProjectsLibraryStore.shared
    private var live: WorkspaceLibraryProject { library.designProjects.first { $0.id == project.id } ?? project }
    @State private var members: [AgentSession] = []
    @State private var showsCanvas = false
    @State private var customizing = false
    @State private var editingPad = false
    @State private var showsDetails = false
    @State private var managing = false
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @Environment(\.activeLook) private var activeLook
    private var lookPage: LookScreen {
        LookScreen(surface: .project, scope: .project(mode: "design", id: project.nativeId, oldId: project.id), solid: showsCanvas)
    }
    @State private var statusOpen = false
    @State private var appearance: Appearance?
    @StateObject private var pad: ProjectPadStore
    @StateObject private var looks: ProjectLookStore

    init(project: WorkspaceLibraryProject, createdHere: Bool = false) {
        self.project = project; self.createdHere = createdHere
        _pad = StateObject(wrappedValue: ProjectPadStore(scope: ProjectPadStore.scope(mode: "design", id: project.nativeId), mode: .design))
        _looks = StateObject(wrappedValue: ProjectLookStore(scope: "project:design:\(project.nativeId)"))
    }

    @State private var saveHandle = EditorSaveHandle()
    @State private var isSaving = false
    @State private var saveFailed = false

    private var board: ProjectBoardData {
        var data = ProjectBoardData()
        data.work = members.map { session in
            ProjectBoardWork(id: session.id, title: session.displayTitle, column: session.needsInput ? .needsYou : .queued,
                             owner: nil, at: ProjectBoardData.date(session.updatedAt), open: { openNativeProjectSession(session) })
        }
        return data
    }
    private var padThreads: [PadThread] {
        members.map { session in
            PadThread(id: session.id, title: session.displayTitle, at: ProjectBoardData.date(session.updatedAt), open: { openNativeProjectSession(session) })
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button(action: close) {
                    if isSaving {
                        ProgressView()
                    } else {
                        Text("Close")
                            .font(.system(size: 15, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                    }
                }
                .buttonStyle(.plain)
                .disabled(isSaving)
                .frame(minWidth: 44, minHeight: 44)
                Text(live.title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Spacer(minLength: 0)
                if !showsCanvas {
                    ProjectMoreMenu(onCustomize: { customizing = true }, onDetails: { showsDetails = true }) {
                        Button { managing = true } label: { Label("Manage project", systemImage: "archivebox") }
                    }
                }
            }
            .padding(.horizontal, 16)
            if !showsCanvas {
                ScrollView {
                    VStack(spacing: 16) {
                        FolderCoverView(title: live.title, mode: "design", appearance: appearance, width: 100, flat: true)
                        ProjectPadCard(store: pad, looks: looks, data: board, threads: padThreads, title: live.title,
                                       modeLabel: "Project", colorHex: appearance?.color ?? Appearance.defaultColor,
                                       onEdit: { editingPad = true }, onNeeds: { statusOpen = true }, onStatus: { statusOpen = true },
                                       alContent: AnyView(VStack(alignment: .leading, spacing: 12) { NativeProjectStatusTable(data: board); NativeProjectCoordinatorView(projectId: project.id) }),
                                       threadsContent: AnyView(NativeWorkspaceThreadsView(projectId: project.id,
                                           extra: AnyView(ProjectMembershipView(projectId: project.id, onOpen: openNativeProjectSession)))))
                        NavigationLink("Drive · read only") { NativeDriveView(targetKind: "project", targetId: project.id) }
                        Button("Open design canvas") { showsCanvas = true }.frame(minHeight: 44)
                    }.padding(16)
                }
            } else {
            ArtifactLiveWebView(
                route: .design(projectId: project.nativeId, title: live.title, fromProject: !createdHere),
                onClose: { close() },
                saveHandle: saveHandle
            )
            }
        }
        .background {
            if activeLook != nil {
                LookPageBackground(today: .clear)
            } else {
                ZStack {
                    Color("BgPrimary").ignoresSafeArea()
                    StageBackdropView(variant: backdrops.variant(for: .project, scope: .project(project.id), shared: lookPage.scope), colors: StageBackdrops.sampleColors)
                }
            }
        }
        .lookOnGlass()
        .lookScreen(lookPage)
        .task {
            pad.load()
            if let membership = try? await ProjectsClient().sessions(projectId: project.id),
               let all = try? await AgentChatClient().listSessions() {
                let ids = Set(membership.map(\.sessionId))
                members = all.filter { ids.contains($0.id) }
            }
            appearance = try? await AppearanceClient(client: .shared).appearance(key: AppearanceClient.projectKey(mode: "design", id: project.nativeId))
        }
        .sheet(isPresented: $statusOpen) {
            ProjectStatusSheet(projectId: project.id) {}
        }
        .onDisappear { Task { await pad.flush() } }
        .projectCustomize(isPresented: $customizing, project: CustomizeProject(
            title: live.title, mode: "design", key: AppearanceClient.projectKey(mode: "design", id: project.nativeId), screen: lookPage, pad: pad), cover: $appearance)
        .sheet(isPresented: $editingPad) {
            PadEditSheet(store: pad, templates: PadTemplatesStore.shared, isStyle: pad.pad.layout.style != nil)
        }
        .sheet(isPresented: $showsDetails) {
            NativeProjectDetailsView(projectId: project.id, title: live.title, description: live.description ?? "") { Task { await library.loadWorkspaceProjects() } }
        }
        .sheet(isPresented: $managing) {
            ProjectManageSheet(projectId: project.id) { managing = false; dismiss() }
        }
        .alert("Couldn't save the canvas", isPresented: $saveFailed) {
            Button("Keep editing", role: .cancel) {}
            Button("Close anyway", role: .destructive) { dismiss() }
        } message: {
            Text("Your latest changes may not be saved. Check the connection and try again.")
        }
    }

    private func close() {
        guard !isSaving else { return }
        guard showsCanvas else { dismiss(); return }
        isSaving = true
        Task {
            let saved = await saveHandle.save()
            isSaving = false
            if saved { dismiss() } else { saveFailed = true }
        }
    }
}
