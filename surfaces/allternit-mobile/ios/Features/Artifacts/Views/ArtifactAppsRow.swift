import SwiftUI
import UIKit
import WidgetKit

/// "Your apps" shelf on the Artifacts page (web src/views/library/parts/YourAppsRow.tsx;
/// look R2-C-phone.png): one card per app from the apps shelf client. Artifact
/// apps read "Updated <time> · shared with a link / private" from the artifact
/// list; vendor rows keep their provenance. States: loading, error with Retry;
/// with no apps the row hides, since "Make an app" (MakeAnAppView) sits above
/// it (FEEDBACK 71 replaced the dashed Make card with that hero). Signed out
/// hides the row.
struct ArtifactAppsRow: View {
    @ObservedObject var model: AppsShelfModel
    /// updated date and visibility by artifact id, from the artifact list.
    let meta: [String: (updated: Date?, visibility: String)]
    let onOpen: (AppsShelfRow) -> Void

    @State private var settings: AppsShelfRow?
    private static let cardWidth: CGFloat = 232

    var body: some View {
        // A real container (an empty Group never runs .task), so the shelf
        // loads even while it is hidden (no apps yet).
        VStack(alignment: .leading, spacing: 0) {
            SiteCapabilitiesButton()
            if let notice = model.notice {
                Text(notice).font(.footnote).onTapGesture { model.notice = nil }
            }
            if !model.loaded || model.failure != nil || !model.artifactShelf.isEmpty { shelf }
        }
        .task { await model.refresh() }
        .sheet(item: $settings) { row in AccountWorkspaceSettings(row: row) }
    }

    private var shelf: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Your apps")
                .font(.system(size: 13, weight: .medium))
                .foregroundColor(Color.lookTertiary)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 10) {
                    if !model.loaded && model.failure == nil {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(Color("FillNeutral"))
                            .frame(width: Self.cardWidth, height: 64)
                            .accessibilityLabel("Loading your apps")
                    }
                    ForEach(model.artifactShelf) { row in
                        VStack(alignment: .leading, spacing: 0) {
                            appCard(row)
                            if row.kind == "artifact", row.provenance == "you",
                               let id = row.artifactRef,
                               id.range(of: "^[A-Za-z0-9_-]+$", options: .regularExpression) != nil,
                               let url = URL(string: "https://ai.allternit.com/publish/\(id)/domains") {
                                Link("Domains & publishing", destination: url)
                                    .font(.subheadline)
                                    .frame(minHeight: 44)
                                    .accessibilityLabel("Manage domains for \(row.name)")
                            }
                        }
                    }
                }
            }
            if let failure = model.failure, model.artifactShelf.isEmpty {
                HStack(spacing: 6) {
                    Text("Couldn’t load your apps.")
                        .font(.system(size: 12)).foregroundColor(Color.lookSecondary)
                    Button("Retry") { Task { await model.refresh() } }
                        .font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextPrimary")).underline()
                        .frame(minHeight: 44)
                }
                .accessibilityLabel("Couldn’t load your apps. \(failure)")
            }
        }
    }

    private func appCard(_ row: AppsShelfRow) -> some View {
        Button { Haptics.light(); onOpen(row) } label: {
            HStack(spacing: 12) {
                if let bytes = row.artwork, let image = UIImage(data: bytes) {
                    Image(uiImage: image).resizable().frame(width: 34, height: 34)
                        .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                } else {
                    Text(String(row.name.prefix(1)).uppercased())
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 34, height: 34)
                        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(Color("FillNeutral")))
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name).font(.system(size: 14, weight: .medium)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text(Self.subtitle(row, meta: meta)).font(.system(size: 12)).foregroundColor(Color.lookSecondary).lineLimit(1)
                }
                Spacer(minLength: 0)
                if row.navigationPinned { Image(systemName: "pin.fill").foregroundColor(Color.lookSecondary) }
            }
            .padding(.horizontal, 12)
            .frame(width: Self.cardWidth, height: 64)
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Open \(row.name)")
        .contextMenu {
            if row.kind == "artifact" {
                Button { settings = row } label: { Label("App settings", systemImage: "slider.horizontal.3") }
            }
            if row.installed || row.provenance == "you" {
                Button { Task { await model.toggleNavigation(row) } } label: {
                    Label(row.navigationPinned ? "Unpin from navigation" : "Pin to navigation",
                          systemImage: row.navigationPinned ? "pin.slash" : "pin")
                }.disabled(model.busy.contains(row.id))
            }
        }
    }

    static func visibilityLabel(_ visibility: String) -> String {
        switch visibility {
        case "link": return "shared with a link"
        case "people": return "shared"
        case "org": return "shared with your org"
        default: return "private"
        }
    }

    /// "Updated 2 days ago · shared with a link"; vendor rows (or an app not yet in the list) keep their provenance.
    static func subtitle(_ row: AppsShelfRow, meta: [String: (updated: Date?, visibility: String)]) -> String {
        if row.kind == "artifact", let m = meta[row.ref] {
            let when = m.updated.map { "Updated \($0.formatted(.relative(presentation: .named)))" } ?? "Updated"
            return "\(when) · \(visibilityLabel(m.visibility))"
        }
        return [row.provenanceLabel, row.appTier.label].compactMap { $0 }.joined(separator: " · ")
    }
}

struct SiteCapabilityCatalog: Decodable {
    struct Entry: Decodable, Identifiable {
        let id, title, description, example: String
        let requires, operations: [String]
    }
    let capabilities: [Entry]

    static func decode(_ data: Data) throws -> [Entry] {
        let rows = try JSONDecoder().decode(Self.self, from: data).capabilities
        guard Set(rows.map(\.id)).count == rows.count,
              rows.allSatisfy({ row in
                  let fields = [row.id, row.title, row.description, row.example] + row.requires + row.operations
                  return fields.allSatisfy { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
              }) else { throw URLError(.cannotParseResponse) }
        return rows
    }

    static func load() async throws -> [Entry] {
        let url = AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v2/public/site-capabilities")
        let session = URLSession(configuration: .ephemeral)
        defer { session.finishTasksAndInvalidate() }
        let (data, response) = try await session.data(for: URLRequest(url: url, timeoutInterval: 20))
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            throw URLError(.badServerResponse)
        }
        return try decode(data)
    }
}

struct SiteCapabilitiesButton: View {
    @State private var showing = false

    var body: some View {
        Button { showing = true } label: {
            Label("Public site capabilities", systemImage: "chevron.left.forwardslash.chevron.right")
                .font(.subheadline.weight(.medium)).frame(minHeight: 44)
        }
        .accessibilityIdentifier("siteCapabilities")
        .sheet(isPresented: $showing) { SiteCapabilitiesSheet() }
    }
}

private struct SiteCapabilitiesSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var rows: [SiteCapabilityCatalog.Entry]?
    @State private var failed = false
    @State private var attempt = 0
    @State private var copied: String?

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Text("Copy an example into your HTML. Access stays off until the owner connects and enables the capability in Make App.")
                    Link("Open Artifacts in the workspace", destination: ArtifactLiveWebView.webOrigin.appending(queryItems: [URLQueryItem(name: "view", value: "library")]))
                    Text("Sign in and open your HTML artifact in Artifacts → Make App.")
                }
                if failed {
                    Text("Couldn’t load the catalog. Check your connection.")
                    Button("Try again") { attempt += 1 }
                } else if let rows {
                    if rows.isEmpty { Text("No public site capabilities are available.") }
                    ForEach(rows) { row in
                        Section {
                            Text(verbatim: row.description)
                            Text("Requires: \(row.requires.isEmpty ? "none listed" : row.requires.joined(separator: ", "))")
                            Text("Service operations: \(row.operations.isEmpty ? "none" : row.operations.joined(separator: ", "))")
                            Text(verbatim: row.example).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
                            Button(copied == row.id ? "Copied" : "Copy example") {
                                UIPasteboard.general.string = row.example
                                copied = row.id
                            }
                        } header: {
                            Text("\(row.title) · \(row.id)").textCase(nil)
                        }
                    }
                } else {
                    ProgressView("Loading capabilities…")
                }
            }
            .navigationTitle("Site capabilities")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .task(id: attempt) {
                failed = false
                do {
                    let loaded = try await SiteCapabilityCatalog.load()
                    if !Task.isCancelled { rows = loaded }
                } catch {
                    if !Task.isCancelled { failed = true }
                }
            }
        }
    }
}

private struct AccountWorkspaceSettings: View {
    let row: AppsShelfRow
    @Environment(\.dismiss) private var dismiss
    @State private var current: AppWorkspaceSettings?
    @State private var defaults = AppWorkspaceSettings.Defaults()
    @State private var mine = AppWorkspaceSettings.Preferences()
    @State private var busy = false
    @State private var failure: String?
    @State private var ownerMode = false
    @State private var retryOffline = false
    @State private var pendingMessage: String?
    @State private var widgetMessage: String?
    @State private var widgetChoices: [ArtifactsV2Client.WidgetChoice] = []
    @State private var showingReach = false

    private func picker(_ name: String, _ selection: Binding<String>, _ choices: [String]) -> some View {
        Picker(name, selection: selection) {
            ForEach(choices, id: \.self) { Text($0.capitalized).tag($0) }
        }
    }

    private var choices: [String] {
        ["app"] + (defaults.chat ? ["chat"] : []) + (defaults.browser ? ["browser"] : [])
            + (defaults.computer ? ["computer"] : [])
    }

    var body: some View {
        NavigationStack {
            Form {
                if let failure {
                    Text(failure)
                    Button("Reload settings") { Task { await load() } }
                } else if let current {
                    Section {
                        if current.owner {
                            Button { showingReach = true } label: {
                                Label("Who can reach this", systemImage: "checkmark.shield")
                                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            }
                            .accessibilityIdentifier("artifactAppWhoCanReach")
                        }
                        Text("Panes open here. Design, docking and chat resume apply on web and desktop.")
                        if current.owner {
                            Picker("Settings", selection: $ownerMode) {
                                Text("My preferences").tag(false)
                                Text("Customize app").tag(true)
                            }.pickerStyle(.segmented)
                            .onChange(of: ownerMode) { _ in reset(current) }
                        }
                    }
                    Section("Home screen widget") {
                        if let url = row.setupAddress {
                            Link(current.owner ? "App setup, widgets and publishing" : "Create or edit a widget", destination: url)
                        }
                        Text("Choose one widget. This replaces the current selection on this phone for 30 days.")
                        Button("Load my widgets") {
                            busy = true
                            Task {
                                defer { busy = false }
                                do {
                                    widgetChoices = try await ArtifactsV2Client.shared.widgetChoices(id: row.ref)
                                    widgetMessage = widgetChoices.isEmpty ? "Create a widget in the web workspace first." : nil
                                } catch { widgetChoices = []; widgetMessage = "Could not load widgets. Try again." }
                            }
                        }.disabled(busy)
                        ForEach(widgetChoices) { widget in
                            Button("Connect " + widget.name) {
                                busy = true
                                Task {
                                    defer { busy = false }
                                    do {
                                        let name = try await ArtifactsV2Client.shared.connectWidget(id: row.ref, widget: widget.id)
                                        WidgetCenter.shared.reloadTimelines(ofKind: "AllternitAccountWidget")
                                        widgetMessage = "Connected " + name + ". Add App widget from the widget picker."
                                    } catch {
                                        widgetMessage = "Could not connect. Create a widget in app settings on the web, then try again."
                                    }
                                }
                            }.disabled(busy)
                        }
                        if let widgetMessage { Text(widgetMessage) }
                    }
                    if current.owner && ownerMode {
                        Section("Workspace") {
                            Toggle("Allternit chat session", isOn: $defaults.chat)
                            Toggle("Browser pane", isOn: $defaults.browser)
                            Toggle("Computer pane", isOn: $defaults.computer)
                            picker("Desktop placement", $defaults.dock, ["right", "bottom"])
                        }
                        Section("Design system") {
                            picker("Accent", $defaults.accent, ["system", "clay", "forest", "graphite", "indigo"])
                            picker("Layout", $defaults.layout, ["list", "grid", "deck"])
                            picker("Spacing", $defaults.spacing, ["comfortable", "compact"])
                            picker("Corners", $defaults.corners, ["rounded", "square"])
                        }
                    } else {
                        picker("Open to", $mine.start, choices)
                        if current.binding != nil {
                            Toggle("Retry this preference save if offline", isOn: $retryOffline)
                            if let pendingMessage { Text(pendingMessage) }
                            if WorkspaceRetry.pending(current.binding) {
                                Button("Discard pending preferences", role: .destructive) {
                                    WorkspaceRetry.discard(current.binding)
                                    pendingMessage = "Removed from this device."
                                }
                            }
                        }
                        if defaults.chat { Toggle("Resume my chat", isOn: $mine.resume) }
                    }
                    Button("Save settings") { Task { await save(current) } }
                } else { ProgressView("Loading settings") }
            }
            .disabled(busy)
            .navigationTitle(row.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Close") { dismiss() }.disabled(busy) }
        }
        .interactiveDismissDisabled(busy)
        .sheet(isPresented: $showingReach) { WhoCanReachSheet(artifactId: row.ref, name: row.name) }
        .task { await load() }
    }

    private func reset(_ snapshot: AppWorkspaceSettings) {
        defaults = snapshot.defaults?.settings ?? .init()
        mine = snapshot.preferences?.settings ?? .init()
        if !choices.contains(mine.start) { mine.start = "app" }
    }

    private func load() async {
        failure = nil
        current = nil
        do {
            await WorkspaceRetry.flush(only: row.ref)
            let snapshot = try await ArtifactsV2Client.shared.appWorkspace(id: row.ref)
            pendingMessage = WorkspaceRetry.pending(snapshot.binding) ? "Pending changes could not be synced. Review the current version before saving." : nil
            reset(snapshot)
            current = snapshot
        } catch { failure = "Workspace settings are unavailable. Check your connection or access." }
    }

    private func save(_ snapshot: AppWorkspaceSettings) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        do {
            if snapshot.owner && ownerMode {
                try await ArtifactsV2Client.shared.saveWorkspace(id: row.ref, scope: "defaults",
                    revision: snapshot.defaults?.revision ?? 0, settings: defaults)
            } else {
                try await ArtifactsV2Client.shared.saveWorkspace(id: row.ref, scope: "preferences",
                    revision: snapshot.preferences?.revision ?? 0, settings: mine, binding: snapshot.binding)
                WorkspaceRetry.discard(snapshot.binding)
            }
            dismiss()
        } catch APIError.transport(_) where retryOffline && !ownerMode {
            if let binding = snapshot.binding, WorkspaceRetry.keep(id: row.ref, binding: binding,
                revision: snapshot.preferences?.revision ?? 0, settings: mine) {
                pendingMessage = "Saved on this device. Will retry for 24 hours when iOS allows."
            } else { failure = "Local storage unavailable. Keep this screen open and retry." }
        } catch { failure = "Could not save. Reload to review the latest settings." }
    }
}
