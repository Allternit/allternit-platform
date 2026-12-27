import SwiftUI
import UIKit

/// One code project (allternit-ai CodeProjectView, phone sizes): a "Projects /
/// name" breadcrumb, the description and folder, New session, and the
/// project's sessions (`metadata.workspaceId`). A session opens in the Code
/// thread view; a new one is stamped with the workspace once it exists, the
/// way the web's createCodeSession does. The folder is on the connected
/// computer; a project made here asks for it once, and Cancel skips it.
struct CodeProjectDetailView: View {
    let project: WorkspaceLibraryProject
    var asksForFolder = false

    @ObservedObject private var library = ProjectsLibraryStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var thread: CodeThreadTarget? = nil
    @State private var isLoading = false
    @State private var picksFolder = false
    @State private var didAskForFolder = false
    @State private var folderError: String? = nil
    @State private var customizing = false
    @State private var editingPad = false
    @State private var showsDetails = false
    @State private var managing = false
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @Environment(\.activeLook) private var activeLook
    private var lookPage: LookScreen {
        LookScreen(surface: .project, scope: .project(mode: "code", id: project.nativeId, oldId: project.id))
    }
    @State private var statusOpen = false
    @State private var appearance: Appearance?
    @StateObject private var pad: ProjectPadStore
    @StateObject private var looks: ProjectLookStore

    init(project: WorkspaceLibraryProject, asksForFolder: Bool = false) {
        self.project = project
        self.asksForFolder = asksForFolder
        _pad = StateObject(wrappedValue: ProjectPadStore(scope: ProjectPadStore.scope(mode: "code", id: project.nativeId), mode: .code))
        _looks = StateObject(wrappedValue: ProjectLookStore(scope: "project:code:\(project.nativeId)"))
    }

    private var board: ProjectBoardData {
        var data = ProjectBoardData()
        data.work = sessions.map { session in
            ProjectBoardWork(id: session.id, title: session.displayTitle, column: session.needsInput ? .needsYou : .queued,
                             owner: nil, at: ProjectBoardData.date(session.updatedAt), open: { openNativeProjectSession(session) })
        }
        return data
    }

    /// The row as the store has it now, with a folder just picked.
    private var live: WorkspaceLibraryProject {
        library.codeProjects.first { $0.id == project.id } ?? project
    }

    private var sessions: [AgentSession] { library.codeSessions[project.nativeId] ?? [] }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            breadcrumb
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    FolderCoverView(title: live.title, mode: "code", appearance: appearance, width: 100, flat: true)
                    hero
                    ProjectPadCard(store: pad, looks: looks, data: board, threads: sessions.map { session in
                        PadThread(id: session.id, title: session.displayTitle, at: ProjectBoardData.date(session.updatedAt), open: { openNativeProjectSession(session) })
                    }, title: live.title,
                                   modeLabel: "Project", colorHex: appearance?.color ?? Appearance.defaultColor,
                                   onEdit: { editingPad = true }, onNeeds: { statusOpen = true }, onStatus: { statusOpen = true },
                                   alContent: AnyView(VStack(alignment: .leading, spacing: 12) { NativeProjectStatusTable(data: board); NativeProjectCoordinatorView(projectId: live.id) }),
                                   threadsContent: AnyView(NativeWorkspaceThreadsView(projectId: live.id, extra: AnyView(VStack(alignment: .leading, spacing: 14) {
                                       ProjectMembershipView(projectId: live.id, onOpen: openNativeProjectSession)
                                       newSessionButton
                                       sessionList
                                   }))))
                    NavigationLink("Drive · read only") { NativeDriveView(targetKind: "project", targetId: live.id) }
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .padding(.bottom, 32)
            }
            .refreshable { await reload() }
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
        .toolbar(.hidden, for: .navigationBar)
        .fullScreenCover(item: $thread) { target in
            NavigationStack {
                CodeProjectThreadScreen(target: target, project: live)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { thread = nil } } }
            }
        }
        .sheet(isPresented: $picksFolder) {
            ProjectFolderPickerSheet(title: live.title) { folder in
                picksFolder = false
                saveFolder(folder.path)
            }
        }
        .sheet(isPresented: $statusOpen) {
            ProjectStatusSheet(projectId: live.id) {}
        }
        .onDisappear { Task { await pad.flush() } }
        .projectCustomize(isPresented: $customizing, project: CustomizeProject(
            title: live.title, mode: "code", key: AppearanceClient.projectKey(mode: "code", id: project.nativeId), screen: lookPage, pad: pad), cover: $appearance)
        .sheet(isPresented: $editingPad) {
            PadEditSheet(store: pad, templates: PadTemplatesStore.shared, isStyle: pad.pad.layout.style != nil)
        }
        .sheet(isPresented: $showsDetails) {
            NativeProjectDetailsView(projectId: live.id, title: live.title, description: live.description ?? "") { Task { await library.loadWorkspaceProjects() } }
        }
        .sheet(isPresented: $managing) {
            ProjectManageSheet(projectId: live.id) { managing = false; dismiss() }
        }
        .task {
            pad.load()
            appearance = try? await AppearanceClient(client: .shared).appearance(key: AppearanceClient.projectKey(mode: "code", id: project.nativeId))
            if asksForFolder, !didAskForFolder {
                didAskForFolder = true
                picksFolder = true
            }
            await reload()
        }
        // Back from a thread: a new session or a new name shows here.
        .onChange(of: thread) { _, open in
            if open == nil { Task { await reload() } }
        }
    }

    private func saveFolder(_ path: String) {
        Task {
            do {
                folderError = nil
                try await library.setDirectory(path, for: live)
            } catch {
                folderError = "Couldn't save the folder. \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private func reload() async {
        isLoading = true
        await library.loadThreadCounts()
        isLoading = false
    }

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
            Text(project.title)
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            Spacer(minLength: 0)
            ProjectMoreMenu(onCustomize: { customizing = true }, onDetails: { showsDetails = true }) {
                Button { managing = true } label: { Label("Manage project", systemImage: "archivebox") }
            }
        }
        .font(.system(size: 14))
        .padding(.horizontal, 16)
    }

    private var hero: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(project.title)
                .font(.system(size: 24, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            if let description = project.description, !description.isEmpty {
                Text(description)
                    .font(.system(size: 14))
                    .foregroundColor(Color.lookSecondary)
            }
            Button { picksFolder = true } label: {
                Label(live.directory ?? "Choose a folder", systemImage: "folder")
                    .font(.system(size: 12.5, design: live.directory == nil ? .default : .monospaced))
                    .foregroundColor(Color.lookNamed(live.directory == nil ? "TextSecondary" : "TextTertiary"))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(live.directory.map { "Folder \($0). Change" } ?? "Choose a folder")
            if let folderError {
                Text(folderError)
                    .font(.system(size: 12.5))
                    .foregroundColor(Theme.statusError)
            }
        }
    }

    private var newSessionButton: some View {
        Button {
            Haptics.light()
            thread = CodeThreadTarget(sessionId: nil)
        } label: {
            Label("New session", systemImage: "plus")
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("BgPrimary"))
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(Color("TextPrimary"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private var sessionList: some View {
        if sessions.isEmpty {
            if isLoading {
                ProgressView()
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 32)
            } else {
                EmptyBox(title: "No sessions yet",
                         line: "Start one to work on this project.",
                         art: .sheets,
                         actionTitle: "New session",
                         action: { thread = CodeThreadTarget(sessionId: nil) })
                    .padding(.vertical, 12)
            }
        } else {
            Text("Sessions")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color.lookSecondary)
                .padding(.top, 6)
            LazyVStack(spacing: 8) {
                ForEach(sessions) { session in
                    Button {
                        if session.originSurface == "code" { thread = CodeThreadTarget(sessionId: session.id) }
                        else { openNativeProjectSession(session) }
                    } label: {
                        row(session)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func row(_ session: AgentSession) -> some View {
        HStack(spacing: 10) {
            Text(session.displayTitle)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            Spacer(minLength: 0)
            Text(libraryShortAgo(libraryParseDate(session.updatedAt)))
                .font(.system(size: 12).monospacedDigit())
                .foregroundColor(Color.lookTertiary)
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 48)
        .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .contentShape(Rectangle())
    }
}

/// A code session opened from its project. The chat stamps and draws a thread
/// by the app's mode, so the mode is Code while this is on screen and goes back
/// after; the section stays Projects, so Back returns here.
private struct CodeProjectThreadScreen: View {
    let target: CodeThreadTarget
    let project: WorkspaceLibraryProject

    @EnvironmentObject private var modeStore: AppModeStore
    @State private var previousMode: AppMode? = nil
    @State private var terminal = false
    @State private var linked = false
    @State private var linkError: String? = nil

    var body: some View {
        Group {
            // The first render must already see Code.
            if previousMode != nil {
                CodeThreadChatView(
                    target: target,
                    folder: target.sessionId == nil ? project.directory.map { CodeFolderInfo(directory: $0, branch: nil) } : nil,
                    onSessionChanged: link,
                    terminal: terminal,
                    onLeaveTerminal: { terminal = false },
                    onEnterTerminal: { terminal = true }
                )
            } else {
                Color("BgPrimary")
            }
        }
        .navigationTitle(project.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.visible, for: .navigationBar)
        .onAppear {
            guard previousMode == nil else { return }
            previousMode = modeStore.mode
            modeStore.mode = .code
        }
        .onDisappear {
            if let previousMode { modeStore.mode = previousMode }
            previousMode = nil
        }
        .alert("Couldn't add the session to this project", isPresented: Binding(
            get: { linkError != nil },
            set: { if !$0 { linkError = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(linkError ?? "")
        }
    }

    /// A new session joins the project as soon as it exists.
    private func link(_ sessionId: String?) {
        guard target.sessionId == nil, let sessionId, !linked else { return }
        linked = true
        Task {
            do {
                _ = try await ProjectsClient().attach(projectId: project.id, sessionId: sessionId, expectedProjectId: nil)
            } catch {
                linked = false
                linkError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }
}
