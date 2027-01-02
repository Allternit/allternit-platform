import SwiftUI
import UIKit

/// App settings for an app the person owns (web layout B: a short list, one
/// page per setting). Access goes through the same sharing call as the Share
/// panel; updates, undo and domains are in ArtifactsV2Client "App settings".
/// Name, icon, form and widgets stay on the web setup page. Every value shown
/// is the server's last answer.
struct AppSettingsView: View {
    let row: AppsShelfRow

    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var model: AppSettingsModel
    @State private var preview: PreviewVersion?
    @State private var path: [Page] = []
    /// The version and permissions on screen in the review, so approving sends exactly what was read.
    @State private var reviewing: AppSettingsModel.Waiting?

    fileprivate enum Page: Hashable { case access, updates, domain }
    private struct PreviewVersion: Identifiable { let id: Int }

    init(row: AppsShelfRow) {
        self.row = row
        _model = StateObject(wrappedValue: AppSettingsModel(id: row.ownedArtifactId ?? row.ref))
    }

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    head
                    switch model.phase {
                    case .loading:
                        ProgressView("Loading settings").frame(maxWidth: .infinity, minHeight: 160)
                    case .failed(let text):
                        ErrorRetryRow(message: text) { Task { await model.reload() } }
                            .accessibilityIdentifier("appSettingsRetry")
                    case .ready:
                        if let notice = model.notice { SettingsNotice(text: notice).padding(.bottom, 12) }
                        linkSection
                        if model.isOwner { controls } else {
                            SettingsNote("Only the owner can change these settings.").padding(.top, 12)
                        }
                    }
                }
                .padding(16)
            }
            .refreshable { await model.load() }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("App settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(.hidden, for: .navigationBar)
            .navigationDestination(for: Page.self) { page in
                AppSettingsPage(page: page, model: model, setupURL: setupURL)
            }
        }
        .confirmationDialog(reviewing.map { "Publish version \($0.version) with these new permissions?" } ?? "",
                            isPresented: Binding(get: { reviewing != nil }, set: { if !$0 { reviewing = nil } }),
                            titleVisibility: .visible, presenting: reviewing) { item in
            Button("Approve and publish") { publish(item) }
            Button("Cancel", role: .cancel) {}
        } message: { item in
            Text(item.permissions?.added.joined(separator: "\n") ?? "")
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("appSettingsSheet")
        .task { await model.load() }
        // Back from the web setup page: show what was saved there.
        .onChange(of: scenePhase) { _, next in
            if next == .active, !model.busy { Task { await model.load() } }
        }
        .fullScreenCover(item: $preview, onDismiss: { Task { await model.load() } }) { item in
            V2ArtifactView(artifactId: model.id, initialTitle: row.name, version: item.id)
        }
    }

    // MARK: Pieces

    private var head: some View {
        HStack(spacing: 12) {
            Group {
                if let bytes = row.artwork, let image = UIImage(data: bytes) {
                    Image(uiImage: image).resizable()
                } else {
                    Image(systemName: "macwindow").font(.system(size: 18)).foregroundColor(Color("TextPrimary"))
                }
            }
            .frame(width: 40, height: 40)
            .background(Color("FillNeutral"))
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.release?.name ?? row.name)
                    .font(.headline).foregroundColor(Color("TextPrimary"))
                    .accessibilityAddTraits(.isHeader)
                if let status = model.status { SettingsNote(status).accessibilityIdentifier("appSettingsStatus") }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if model.busy { ProgressView().accessibilityLabel("Saving") }
            SettingsPill("Done") { dismiss() }
        }
        .padding(.bottom, 20)
    }

    @ViewBuilder
    private var linkSection: some View {
        if let url = AppsShelfLinks.openURL(for: row.link ?? model.release.map { "/app/\($0.slug)" }) {
            SettingsHairline()
            HStack(spacing: 12) {
                Text(url.absoluteString.replacingOccurrences(of: "https://", with: ""))
                    .font(.subheadline).foregroundColor(Color("TextPrimary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
                SettingsCopyPill(title: "Copy", value: url.absoluteString, label: "Copy app link")
            }
            .padding(.vertical, 12)
        }
    }

    @ViewBuilder
    private var controls: some View {
        Group {
            if let waiting = model.waiting {
                let next = waiting.version
                updateBlock("Version \(next) is ready", note: waiting.needsNote) {
                    SettingsPill("Preview") { preview = PreviewVersion(id: next) }
                        .accessibilityLabel("Preview version \(next)")
                    if waiting.needsNote != nil {
                        SettingsPill("Review", kind: .primary) { reviewing = waiting }
                            .accessibilityLabel("Review version \(next)")
                            .accessibilityIdentifier("appSettingsReview")
                    } else {
                        SettingsPill("Publish", kind: .primary) { publish(waiting) }
                            .accessibilityLabel("Publish version \(next)")
                            .accessibilityIdentifier("appSettingsPublish")
                    }
                }
            }
            if let previous = model.undoVersion {
                updateBlock("Updated from version \(previous)") {
                    SettingsPill("Undo") { Task { await model.undo() } }
                        .accessibilityHint("Goes back to version \(previous)")
                        .accessibilityIdentifier("appSettingsUndo")
                }
            }
        }
        .disabled(model.busy)
        push("Who can open it", model.accessLabel, .access)
        push("Updates", model.updatesLabel, .updates)
        push("Custom domain", model.domainLabel, .domain)
        web("Versions", model.versionsLabel)
        web("Name and icon", "")
        web("Website form", model.website.map { $0.formHandle == nil ? "Off" : "On" } ?? "")
    }

    /// Opens the review when the server says the permissions are not the ones approved.
    private func publish(_ waiting: AppSettingsModel.Waiting) {
        Task {
            if await model.publish(waiting), let latest = model.waiting, latest.needsNote != nil { reviewing = latest }
        }
    }

    private func updateBlock<Buttons: View>(_ text: String, note: String? = nil, @ViewBuilder buttons: () -> Buttons) -> some View {
        let label = Text(text).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
        let actions = buttons()
        return VStack(alignment: .leading, spacing: 0) {
            SettingsHairline()
            Group {
                if let note {
                    VStack(alignment: .leading, spacing: 4) {
                        label
                        SettingsNote(note)
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 8) { actions }
                            VStack(alignment: .leading, spacing: 4) { actions }
                        }
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { label.fixedSize(); Spacer(minLength: 8); actions }
                        VStack(alignment: .leading, spacing: 4) { label; HStack(spacing: 8) { actions } }
                        VStack(alignment: .leading, spacing: 4) { label; actions }
                    }
                }
            }
            .padding(.vertical, 8)
        }
    }

    private func push(_ title: String, _ value: String, _ page: Page) -> some View {
        Button { Haptics.light(); path.append(page) } label: {
            SettingsLine(title: title, value: value, icon: "chevron.right")
        }
        .buttonStyle(.plain)
    }

    private func web(_ title: String, _ value: String) -> some View {
        Link(destination: setupURL) { SettingsLine(title: title, value: value, icon: "arrow.up.right") }
            .buttonStyle(.plain)
            .accessibilityHint("Opens on ai.allternit.com")
    }

    private var setupURL: URL {
        row.setupAddress ?? ArtifactShareRules.appLink(artifactId: model.id, origin: ArtifactLiveWebView.webOrigin)
    }
}

// MARK: - Pages

private struct AppSettingsPage: View {
    let page: AppSettingsView.Page
    @ObservedObject var model: AppSettingsModel
    let setupURL: URL

    @State private var hostname = ""
    @State private var removing: AppDomains.Domain?
    @State private var confirmingPrivate = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let notice = model.notice { SettingsNotice(text: notice) }
                switch page {
                case .access: access
                case .updates: updates
                case .domain: domain
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .refreshable { await model.load() }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.visible, for: .navigationBar)
        .toolbar {
            if model.busy {
                ToolbarItem(placement: .topBarTrailing) { ProgressView().accessibilityLabel("Saving") }
            }
        }
        .confirmationDialog("Remove this domain?",
                            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                            titleVisibility: .visible, presenting: removing) { item in
            Button("Remove", role: .destructive) { Task { await model.remove(item) } }
            Button("Cancel", role: .cancel) {}
        } message: { item in
            Text("\(item.hostname) stops opening your app. Your Allternit link keeps working.")
        }
        .confirmationDialog("Only you will have access", isPresented: $confirmingPrivate, titleVisibility: .visible) {
            Button("Remove access", role: .destructive) { Task { await model.setAccess("private") } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Everyone you invited loses access to this app.")
        }
    }

    private var title: String {
        switch page {
        case .access: return "Who can open it"
        case .updates: return "Updates"
        case .domain: return "Custom domain"
        }
    }

    // MARK: Who can open it

    @ViewBuilder
    private var access: some View {
        if let sharing = model.sharing {
            VStack(spacing: 0) {
                ForEach(AppSettingsModel.accessChoices, id: \.self) { value in
                    // Apps are never docs; "page" only skips the docs-only rule.
                    let blocked = ArtifactShareRules.visibilityBlockReason(value, kind: "page", policy: sharing.policy) != nil
                    choice(AppSettingsModel.accessName(value), on: sharing.visibility == value) {
                        // Invited people keep access while they are on the list, so "Only me" removes them.
                        if value == "private", !sharing.shares.isEmpty { confirmingPrivate = true } else { await model.setAccess(value) }
                    }
                        .disabled(model.busy || blocked)
                        .opacity(blocked ? 0.5 : 1)
                }
            }
            if sharing.visibility == "people" { SettingsNote("This app is shared with specific people now.") }
            if let reason = ArtifactShareRules.visibilityBlockReason("link", kind: "page", policy: sharing.policy) {
                SettingsNote(reason)
            }
        }
    }

    // MARK: Updates

    @ViewBuilder
    private var updates: some View {
        if let mode = model.release?.updateMode {
            VStack(spacing: 0) {
                ForEach(AppSettingsModel.modes, id: \.self) { value in
                    choice(AppSettingsModel.modeName(value), on: mode == value) { await model.setMode(value) }
                        .disabled(model.busy)
                }
            }
            SettingsNote(AppSettingsModel.modeNote(mode))
        } else {
            SettingsNote(AppSettingsModel.notYet)
        }
    }

    private func choice(_ title: String, on: Bool, action: @escaping () async -> Void) -> some View {
        Button {
            guard !on else { return }
            Haptics.selection()
            Task { await action() }
        } label: {
            SettingsLine(title: title, value: "", icon: on ? "checkmark" : nil)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    // MARK: Custom domain

    @ViewBuilder
    private var domain: some View {
        if let domains = model.domains {
            let linked = model.sharing?.visibility == "link"
            // Off comes first: nobody should open up an app for a domain they can't add yet.
            if domains.target == nil {
                SettingsNote(AppSettingsModel.domainsOff)
            } else if !linked {
                SettingsNote("To use your own domain, set access to Anyone with the link.")
            } else if !domains.ready {
                SettingsNote(AppSettingsModel.noWebsite)
                Link(destination: setupURL) {
                    SettingsLine(title: "Website form", value: "", icon: "arrow.up.right")
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens on ai.allternit.com")
            }
            ForEach(domains.domains) { item in
                card(item, target: domains.target, usable: linked && domains.ready && domains.target != nil)
            }
            if linked, domains.ready, domains.target != nil, domains.domains.count < 5 { connect }
        } else {
            ErrorRetryRow(message: model.domainsError ?? "Couldn’t load your domains.") { Task { await model.load() } }
        }
    }

    private var connect: some View {
        let host = hostname.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let submit = {
            guard !host.isEmpty, !model.busy else { return }
            Task { if await model.connect(host) { hostname = "" } }
        }
        return VStack(alignment: .leading, spacing: 8) {
            TextField("www.example.com", text: $hostname)
                .font(.body)
                .keyboardType(.URL)
                .textContentType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { submit() }
                .padding(.horizontal, 12)
                .frame(minHeight: 48)
                .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")))
                .accessibilityLabel("Domain")
            SettingsPill("Connect", kind: .primary) { submit() }
                .disabled(host.isEmpty || model.busy)
                .opacity(host.isEmpty ? 0.5 : 1)
                .accessibilityIdentifier("appSettingsConnectDomain")
            SettingsNote(AppSettingsModel.switchNote)
        }
    }

    private func card(_ item: AppDomains.Domain, target: String?, usable: Bool) -> some View {
        let connected = item.status == "active"
        let waiting = usable && !connected && item.status != "conflict"
        return VStack(alignment: .leading, spacing: 10) {
            SettingsHairline()
            VStack(alignment: .leading, spacing: 4) {
                Text(item.hostname).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                HStack(spacing: 6) {
                    Circle().fill(connected ? Theme.statusSuccess : Theme.statusWarning).frame(width: 7, height: 7)
                        .accessibilityHidden(true)
                    SettingsNote(AppSettingsModel.domainStatus(item.status))
                }
            }
            .accessibilityElement(children: .combine)
            if waiting, let target {
                SettingsNote("Add these two records where you bought the domain. Leave your email records alone.")
                record("TXT", name: item.txtName, value: item.txtValue)
                record("CNAME", name: item.hostname, value: target)
                SettingsNote(AppSettingsModel.switchNote)
                if let check = model.checks[item.id] {
                    VStack(alignment: .leading, spacing: 2) {
                        SettingsNote("TXT: \(AppSettingsModel.recordStatus(check.txt))")
                        SettingsNote("CNAME: \(AppSettingsModel.recordStatus(check.cname))")
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            HStack(spacing: 8) {
                if waiting {
                    SettingsPill("Check DNS") { Task { await model.check(item) } }
                        .accessibilityIdentifier("appSettingsCheckDNS")
                } else if connected {
                    SettingsCopyPill(title: "Copy link", value: "https://\(item.hostname)", label: "Copy link to \(item.hostname)")
                }
                SettingsPill("Remove", kind: .destructive) { removing = item }
                    .accessibilityLabel("Remove \(item.hostname)")
            }
            .disabled(model.busy)
        }
    }

    private func record(_ type: String, name: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            SettingsNote("Type").accessibilityHidden(true)
            Text(type).font(.footnote.monospaced()).foregroundColor(Color("TextPrimary"))
                .accessibilityLabel("\(type) record")
            recordValue("Name", name, type: type)
            recordValue("Value", value, type: type)
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")))
    }

    private func recordValue(_ label: String, _ value: String, type: String) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                SettingsNote(label)
                Text(value).font(.footnote.monospaced()).foregroundColor(Color("TextPrimary"))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
            SettingsCopyIcon(value: value, label: "Copy \(type) \(label.lowercased())")
        }
    }
}

// MARK: - Parts

private struct SettingsHairline: View {
    var body: some View { Rectangle().fill(Color("BorderSubtle")).frame(height: 1).accessibilityHidden(true) }
}

private struct SettingsNote: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text).font(.footnote).foregroundColor(Color.lookSecondary).fixedSize(horizontal: false, vertical: true)
    }
}

/// What went wrong with the last change.
private struct SettingsNotice: View {
    let text: String
    var body: some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Color("TextPrimary"))
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
            .accessibilityIdentifier("appSettingsNotice")
    }
}

/// One row: title, current value, trailing icon. Stacks at the largest text sizes.
private struct SettingsLine: View {
    let title: String
    let value: String
    let icon: String?
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(spacing: 10))
        VStack(spacing: 0) {
            SettingsHairline()
            HStack(spacing: 10) {
                layout {
                    Text(title).font(.subheadline).foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !value.isEmpty {
                        Text(value).font(.footnote).foregroundColor(Color.lookSecondary)
                            .multilineTextAlignment(typeSize.isAccessibilitySize ? .leading : .trailing)
                    }
                }
                if let icon {
                    Image(systemName: icon).font(.footnote.weight(.semibold))
                        .foregroundColor(icon == "checkmark" ? Color("TextPrimary") : Color.lookSecondary)
                        .accessibilityHidden(true)
                }
            }
            .padding(.vertical, 8)
            .frame(minHeight: 52)
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

private struct SettingsPill: View {
    let title: String
    let kind: QuestionCardButtonStyle.Kind
    let action: () -> Void

    init(_ title: String, kind: QuestionCardButtonStyle.Kind = .quiet, action: @escaping () -> Void) {
        self.title = title
        self.kind = kind
        self.action = action
    }

    var body: some View {
        Button { Haptics.light(); action() } label: { Text(title).frame(minHeight: 44) }
            .buttonStyle(QuestionCardButtonStyle(kind: kind))
    }
}

private struct SettingsCopyPill: View {
    let title: String
    let value: String
    let label: String
    @State private var copied = false

    var body: some View {
        SettingsPill(copied ? "Copied" : title) { copySetting(value, $copied) }
            .accessibilityLabel(copied ? "Copied" : label)
    }
}

private struct SettingsCopyIcon: View {
    let value: String
    let label: String
    @State private var copied = false

    var body: some View {
        Button { Haptics.light(); copySetting(value, $copied) } label: {
            Image(systemName: copied ? "checkmark" : "doc.on.doc")
                .font(.footnote)
                .foregroundColor(Color.lookSecondary)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(copied ? "Copied" : label)
    }
}

@MainActor
private func copySetting(_ value: String, _ copied: Binding<Bool>) {
    UIPasteboard.general.string = value
    copied.wrappedValue = true
    Task {
        try? await Task.sleep(nanoseconds: 1_500_000_000)
        copied.wrappedValue = false
    }
}

// MARK: - Model

@MainActor
final class AppSettingsModel: ObservableObject {
    enum Phase: Equatable { case loading, ready, failed(String) }

    /// The version waiting for the owner, with the permission changes it brings.
    struct Waiting: Equatable {
        let version: Int
        let permissions: AppRelease.PendingPermissions?

        /// Set when the owner has to review permissions before publishing.
        var needsNote: String? {
            guard let permissions, permissions.needsReview else { return nil }
            return permissions.added.isEmpty ? "Needs new permissions."
                : "Needs new permissions: \(permissions.added.joined(separator: ", "))."
        }
    }

    let id: String
    @Published private(set) var phase = Phase.loading
    @Published private(set) var release: AppRelease?
    /// Owner only, so nil means someone else's app.
    @Published private(set) var sharing: ArtifactV2Sharing?
    @Published private(set) var website: AppWebsite?
    @Published private(set) var domains: AppDomains?
    @Published private(set) var domainsError: String?
    @Published private(set) var checks: [String: AppDomainCheck] = [:]
    @Published private(set) var busy = false
    @Published private(set) var notice: String?
    /// The version the last Undo went back to.
    @Published private var backOn: Int?
    /// The newest version, asked for separately on a server without `update_mode`.
    private var olderServerLatest: Int?
    /// Drops an answer that a later load or change has replaced.
    private var generation = 0
    private let client = ArtifactsV2Client.shared

    init(id: String) { self.id = id }

    var isOwner: Bool { sharing != nil }
    private var live: Int? { release?.pinnedVersion }

    var status: String? {
        guard let live else { return nil }
        return backOn == live ? "Back on version \(live)" : "Version \(live) is live"
    }

    /// The saved version waiting for the owner's OK.
    var pending: Int? {
        guard let release, let live else { return nil }
        if release.updateMode != nil { return release.pendingVersion }
        guard let latest = olderServerLatest, latest > live else { return nil }
        return latest
    }

    var waiting: Waiting? { pending.map { Waiting(version: $0, permissions: release?.pendingPermissions) } }

    var undoVersion: Int? {
        guard let release, release.canUndo == true, backOn != live, release.lastUpdate?.version == live else { return nil }
        return release.lastUpdate?.previousVersion
    }

    // MARK: Row values

    var accessLabel: String { sharing.map { Self.accessName($0.visibility) } ?? "" }

    var updatesLabel: String {
        switch release?.updateMode {
        case "ask": return "Ask me first"
        case "mine": return "My edits"
        case "bots": return "Me and my bots"
        default: return "Not available yet"
        }
    }

    var domainLabel: String {
        guard let domains else { return "" }
        if domains.target == nil, domains.domains.isEmpty { return "Not available yet" }
        if sharing?.visibility != "link" { return "Needs link access" }
        if let host = domains.domains.first(where: { $0.status == "active" })?.hostname { return host }
        if let first = domains.domains.first { return Self.domainStatus(first.status) }
        return "Not set"
    }

    var versionsLabel: String {
        [live.map { "\($0) live" }, pending.map { "\($0) draft" }].compactMap { $0 }.joined(separator: " · ")
    }

    // MARK: Loading

    func reload() async {
        phase = .loading
        await load()
    }

    func load() async {
        generation += 1
        let mine = generation
        let client = client, id = id
        async let releaseCall = client.appRelease(id: id)
        async let sharingCall = client.sharing(id: id)
        async let websiteCall = client.appWebsite(id: id)
        async let domainsCall = client.appDomains(id: id)
        do {
            guard let nextRelease = try await releaseCall else {
                if mine == generation { phase = .failed("This isn’t an app anymore.") }
                return
            }
            var nextSharing: ArtifactV2Sharing?
            do { nextSharing = try await sharingCall } catch let error as APIError where error.httpStatus == 403 {}
            var latest: Int?
            if nextRelease.updateMode == nil, nextSharing != nil {
                latest = try await client.versions(id: id).first?.version
            }
            let nextWebsite = try? await websiteCall
            var nextDomains: AppDomains?
            var failure: String?
            do { nextDomains = try await domainsCall } catch { failure = Self.describe(error) }
            guard mine == generation, !Task.isCancelled else { return }
            release = nextRelease
            sharing = nextSharing
            olderServerLatest = latest
            website = nextWebsite
            domains = nextDomains
            domainsError = failure
            phase = .ready
            notice = nil
        } catch {
            guard mine == generation, !Task.isCancelled else { return }
            // Keep a screen that already loaded; say why it is not fresh.
            if phase == .ready { notice = Self.describe(error) } else { phase = .failed(Self.describe(error)) }
        }
    }

    // MARK: Changes

    /// Publishes what the owner saw, with its permissions. True when the server
    /// answered that the permissions still need a review.
    func publish(_ waiting: Waiting) async -> Bool {
        guard let release, let live else { return false }
        let change = AppReleaseChange(expectedVersion: live, version: waiting.version,
                                      autoPublish: release.updateMode == nil ? release.autoPublish ?? false : nil,
                                      approveCapabilities: waiting.permissions?.capabilities)
        var needsReview = false
        let done = await run {
            do { try await $0.changeAppRelease(id: $1, change) } catch let error as AppDataAccessFailure {
                needsReview = error.code?.lowercased() == "permissions_changed"
                throw error
            }
        }
        if done {
            backOn = nil
            announceStatus()
        }
        return needsReview
    }

    func undo() async {
        guard let live, let previous = undoVersion else { return }
        let change = AppReleaseChange(expectedVersion: live, version: previous)
        if await run({ try await $0.changeAppRelease(id: $1, change) }) {
            backOn = previous
            announceStatus()
        }
    }

    func setMode(_ mode: String) async {
        guard let live else { return }
        let change = AppReleaseChange(expectedVersion: live, updateMode: mode)
        await run { try await $0.changeAppRelease(id: $1, change) }
    }

    /// The Share panel's own call. It replaces the whole list, so read the list
    /// again first. "Only me" sends none: a listed person keeps access.
    func setAccess(_ visibility: String) async {
        await run {
            let shares = visibility == "private" ? [] : try await $0.sharing(id: $1).shares.map(\.input)
            _ = try await $0.setSharing(id: $1, visibility: visibility, shares: shares)
        }
    }

    func connect(_ hostname: String) async -> Bool {
        await run { try await $0.connectAppDomain(id: $1, hostname: hostname) }
    }

    func remove(_ domain: AppDomains.Domain) async {
        if await run({ try await $0.removeAppDomain(id: $1, domain: domain.id) }) { checks[domain.id] = nil }
    }

    func check(_ domain: AppDomains.Domain) async {
        var answer: AppDomainCheck?
        await run { answer = try await $0.checkAppDomain(id: $1, domain: domain.id) }
        if let answer { checks[domain.id] = answer }
    }

    /// One change at a time. The screen is read again afterwards either way: a
    /// lost connection or a 409 can mean the server holds something newer.
    @discardableResult
    private func run(_ work: (ArtifactsV2Client, String) async throws -> Void) async -> Bool {
        guard !busy else { return false }
        busy = true
        notice = nil
        generation += 1
        defer { busy = false }
        do {
            try await work(client, id)
            Haptics.success()
            await load()
            return true
        } catch {
            Haptics.warning()
            let before = release
            await load()
            if (error as? AppDataAccessFailure)?.code?.lowercased() == "release_conflict" {
                notice = release == before
                    ? "This version can’t go live from here. Open Versions to check its content and permissions."
                    : "This app changed. Check the version and try again."
            } else {
                notice = Self.describe(error)
            }
            if let notice { UIAccessibility.post(notification: .announcement, argument: notice) }
            return false
        }
    }

    private func announceStatus() {
        if let status { UIAccessibility.post(notification: .announcement, argument: status) }
    }

    // MARK: Words (same on every surface)

    static let accessChoices = ["private", "org", "link"]
    static let modes = ["ask", "mine", "bots"]
    static let domainsOff = "Custom domains are not available yet."
    static let noWebsite = "To use your own domain, turn on this app’s public website first."
    static let switchNote = "If this address already shows a website, it will switch to your app."
    static let notYet = "This isn’t available yet. Try again after the next Allternit update."

    static func accessName(_ visibility: String) -> String {
        switch visibility {
        case "private": return "Only me"
        case "org": return "My organization"
        case "link": return "Anyone with the link"
        default: return "Specific people"
        }
    }

    static func modeName(_ mode: String) -> String {
        switch mode {
        case "mine": return "Publish my edits"
        case "bots": return "Publish my edits and my bots’ edits"
        default: return "Ask me first"
        }
    }

    static func modeNote(_ mode: String) -> String {
        switch mode {
        case "mine": return "Your saves go live. Bot edits wait for your OK."
        case "bots": return "Bots publish without asking. You can undo each update. New permissions, access and domains still need your OK."
        default: return "Every update waits for your OK."
        }
    }

    static func domainStatus(_ status: String) -> String {
        switch status {
        case "active": return "Connected"
        case "paused": return "Paused. Check that the app is published and the DNS records are in place."
        case "conflict": return "Already connected to another app."
        default: return "Waiting for DNS"
        }
    }

    static func recordStatus(_ value: String) -> String {
        switch value {
        case "found": return "Found"
        case "missing": return "Not found yet"
        case "wrong": return "Found, but the value is different"
        default: return "Couldn’t check"
        }
    }

    static func describe(_ error: Error) -> String {
        let signIn = "Sign in to change this app’s settings."
        guard let failure = error as? AppDataAccessFailure else {
            return (error as? APIError)?.httpStatus == 401 ? signIn : plainErrorText(error, fallback: "That didn’t work. Try again.")
        }
        if failure.offline { return "You appear to be offline." }
        switch failure.code?.lowercased() {
        case "session_required":
            return "Only you can change this, and this device can’t prove it’s you. Sign in at ai.allternit.com and change it there."
        case "permissions_changed": return "This version asks for new permissions. Review them first."
        case "link_not_allowed":
            return "This app can’t be opened by anyone with the link, because of its permissions. Choose Only me or My organization."
        case "domain_invalid": return "Enter a full address, like www.example.com."
        case "domain_limit": return "That domain is already added, or this app has five."
        case "domains_off": return domainsOff
        case "site_unavailable": return noWebsite
        case "check_too_soon": return "You just checked. Try again in 20 seconds."
        default: break
        }
        switch failure.status {
        case 401: return signIn
        case 403: return "Only the owner can change these settings."
        // No error code: the route itself is missing on an older server.
        case 404: return failure.code == nil ? notYet : "That isn’t there anymore."
        default: return "That didn’t work. Try again."
        }
    }
}
