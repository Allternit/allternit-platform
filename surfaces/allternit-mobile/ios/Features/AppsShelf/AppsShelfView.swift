import SwiftUI
import UIKit

/// The Apps shelf (ACI › MCP Apps › Apps, behind `apps.shelf`): two sections,
/// "Made by you / your org" and "From a connected server", then the person's
/// share links. Rows install (consent sheet first), pin, and open.
struct AppsShelfView: View {
    @StateObject private var model = AppsShelfModel()
    @StateObject private var texts = DeliveryTextsModel()
    /// `<order_id>|<message>` left by the app after a photo was added from the share sheet.
    @State private var draftNotice: String? = OutboxStore.deliveryDraftNotice
    @State private var opened: OpenedApp?
    @State private var stopping: AppsShareLink?
    @State private var settings: AppsShelfRow?
    /// Inside the MCP Apps docking page: no scroll view of its own.
    var embedded = false
    /// Search text (lowercased), the Filter's section and the View layout.
    var query = ""
    var show: Show = .all
    var grid = false

    enum Show: String, CaseIterable {
        case all, yours, servers
        var label: String {
            switch self {
            case .all: return "All apps"
            case .yours: return "Made by you / your org"
            case .servers: return "From a connected server"
            }
        }
    }

    struct OpenedApp: Identifiable {
        let url: URL
        let name: String
        var id: String { url.absoluteString }
    }

    var body: some View {
        Group {
            if embedded {
                content.padding(.vertical, 16)
            } else {
                ScrollView {
                    content
                        .padding(.horizontal, 16)
                        .padding(.vertical, 16)
                }
                .refreshable { await model.refresh() }
            }
        }
        .background(Color("BgPrimary"))
        .task { await model.refresh(); await texts.refresh() }
        .sheet(item: $texts.reviewing) { hold in
            DeliveryTextReviewSheet(hold: hold, model: texts)
                .presentationDetents([.large])
        }
        .sheet(item: $model.consent) { request in
            AppsConsentSheet(request: request,
                             onAllow: { Task { await model.confirmInstall(request) } },
                             onCancel: { model.consent = nil })
                .presentationDetents([.medium])
        }
        .sheet(item: $settings, onDismiss: { Task { await model.refresh() } }) { row in AppSettingsView(row: row) }
        .fullScreenCover(item: $opened) { app in
            AppsOpenedView(app: app) { opened = nil }
        }
        .confirmationDialog("Stop this link?", isPresented: Binding(get: { stopping != nil }, set: { if !$0 { stopping = nil } }),
                            titleVisibility: .visible, presenting: stopping) { link in
            Button("Stop link", role: .destructive) { Task { await model.revoke(link) } }
            Button("Keep it", role: .cancel) {}
        } message: { _ in
            Text("Anyone with the link loses access. You can make a new one later.")
        }
    }

    @ViewBuilder
    private var content: some View {
        if !model.loaded {
            VStack(spacing: 10) {
                ForEach(0..<4, id: \.self) { _ in
                    RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")).frame(height: 68)
                }
            }
            .accessibilityLabel("Loading apps")
        } else if let failure = model.failure, model.yours.isEmpty, model.servers.isEmpty {
            VStack(spacing: 12) {
                EmptyBox(icon: "exclamationmark.triangle", title: "Couldn’t load your apps", line: failure)
                Button("Try again") { Task { await model.refresh() } }
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minHeight: 44)
            }
        } else {
            VStack(alignment: .leading, spacing: 24) {
                if show != .servers && query.isEmpty { SiteCapabilitiesButton() }
                if let notice = model.notice {
                    HStack(spacing: 12) {
                        Text(notice).font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button("Dismiss") { model.notice = nil }
                            .font(.system(size: 13)).foregroundColor(Color.lookSecondary).underline()
                            .frame(minHeight: 44)
                    }
                    .padding(12)
                    .background(Color("FillNeutral"))
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                if let draft = draftNotice { deliveryDraftRow(draft) }
                if show == .all { CatalogShelf(model: model, query: query, launch: open) }
                if show == .all && query.isEmpty { DeliveryTextsSection(model: texts) }
                if show != .servers {
                    section("Made by you / your org", rows: matching(model.yours), art: .apps,
                            emptyTitle: "No apps yet",
                            empty: "Apps you make, or your org shares, show up here.")
                }
                if show != .yours {
                    section("From a connected server", rows: matching(model.servers), art: .network,
                            emptyTitle: "No server apps",
                            empty: "Connect an MCP server and its apps show up here.")
                }
                if show == .all && query.isEmpty { shareList }
            }
        }
    }

    private func matching(_ rows: [AppsShelfRow]) -> [AppsShelfRow] {
        query.isEmpty ? rows : rows.filter { $0.name.lowercased().contains(query) }
    }

    private func section(_ title: String, rows: [AppsShelfRow], art: EmptyArtKind, emptyTitle: String, empty: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(.system(size: 13, weight: .semibold)).foregroundColor(Color.lookSecondary)
                .accessibilityAddTraits(.isHeader)
            if rows.isEmpty {
                EmptyRowCard(art: art, title: emptyTitle, hint: empty)
            } else {
                LazyVGrid(columns: grid ? [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)] : [GridItem(.flexible())],
                          spacing: 10) {
                    ForEach(rows) { row in
                        AppsShelfRowView(row: row, busy: model.busy.contains(row.id),
                                         onOpen: { open(row) },
                                         onSettings: { settings = row },
                                         onInstall: { model.requestInstall(row) },
                                         onPin: { Task { await model.togglePin(row) } },
                                         onRemove: { Task { await model.uninstall(row) } })
                    }
                }
            }
        }
    }

    private var shareList: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Your links").font(.system(size: 13, weight: .semibold)).foregroundColor(Color.lookSecondary)
                .accessibilityAddTraits(.isHeader)
            if let failure = model.linksFailure, model.links.isEmpty {
                Text("Couldn’t load your links. \(failure)").font(.system(size: 14)).foregroundColor(Color.lookTertiary)
            } else if model.links.isEmpty {
                EmptyRowCard(art: .flow, title: "No links yet",
                             hint: "Share an app from Desktop and its link shows up here.")
            } else {
                ForEach(model.links) { link in
                    AppsShareLinkRow(link: link, busy: model.busy.contains(link.id),
                                     onPause: { Task { await model.togglePause(link) } },
                                     onStop: { stopping = link })
                }
            }
        }
    }

    private func deliveryDraftRow(_ raw: String) -> some View {
        let parts = raw.split(separator: "|", maxSplits: 1, omittingEmptySubsequences: false)
        let orderId = parts.first.map(String.init) ?? ""
        let message = parts.count > 1 ? String(parts[1]) : raw
        return HStack(spacing: 12) {
            Text(message).font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                .frame(maxWidth: .infinity, alignment: .leading)
            if !orderId.isEmpty {
                Button("Open draft") { DeepLinkRouter.shared.enqueue(.delivery(intake: orderId, workspace: OutboxStore.deliveryWorkspaceId)) }
                    .font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextPrimary")).frame(minHeight: 44)
            }
            Button("Dismiss") { OutboxStore.deliveryDraftNotice = nil; draftNotice = nil }
                .font(.system(size: 13)).foregroundColor(Color.lookSecondary).underline().frame(minHeight: 44)
        }
        .padding(12)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func open(_ row: AppsShelfRow) {
        if row.slug == "delivery" {
            DeepLinkRouter.shared.enqueue(.delivery(intake: nil, workspace: nil))
            return
        }
        Task {
            let link = await model.openLink(for: row)
            guard let url = AppsShelfLinks.openURL(for: link) else {
                model.notice = "\(row.name) has no link to open yet."
                return
            }
            opened = OpenedApp(url: url, name: row.name)
        }
    }
}

// MARK: - Rows

private struct AppsShelfRowView: View {
    let row: AppsShelfRow
    let busy: Bool
    let onOpen: () -> Void
    let onSettings: () -> Void
    let onInstall: () -> Void
    let onPin: () -> Void
    let onRemove: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                icon
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text([row.provenanceLabel, row.appTier.label].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 12)).foregroundColor(Color.lookSecondary).lineLimit(1)
                }
                Spacer(minLength: 0)
                if busy { ProgressView() }
                if row.ownedArtifactId != nil {
                    Button { Haptics.light(); onSettings() } label: {
                        Image(systemName: "slider.horizontal.3").frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityLabel("App settings for " + row.name)
                } else if let url = row.setupAddress {
                    Link(destination: url) {
                        Image(systemName: "slider.horizontal.3").frame(width: 44, height: 44)
                    }
                    .accessibilityLabel("App setup for " + row.name)
                }
            }
            HStack(spacing: 8) {
                if row.installed {
                    pill("Open", filled: true, action: onOpen)
                    if row.kind == "artifact" { pill(row.pinned ? "Unlock version" : "Lock version", filled: false, action: onPin) }
                    pill("Remove", filled: false, action: onRemove)
                } else {
                    pill("Install", filled: true, action: onInstall)
                    if row.link != nil { pill("Open", filled: false, action: onOpen) }
                }
            }
            .disabled(busy)
        }
        .padding(12)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .contain)
    }

    private var icon: some View {
        Group {
            if let bytes = row.artwork, let image = UIImage(data: bytes) {
                Image(uiImage: image).resizable()
            } else {
                let initial = String(row.name.prefix(1)).uppercased()
                let glyph = row.icon ?? ""
                Text(!glyph.isEmpty && glyph.utf8.count <= 8 && glyph.count <= 2 ? glyph : initial)
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
            }
        }
        .frame(width: 40, height: 40)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityHidden(true)
    }

    private func pill(_ title: String, filled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(filled ? Color("OnAccent") : Color("TextPrimary"))
                .padding(.horizontal, 14)
                .frame(minHeight: 44)
                .background(filled ? Color("AccentPrimary") : Color("BgPanel"))
                .clipShape(Capsule())
                .overlay(Capsule().stroke(filled ? Color.clear : Color("BorderSubtle"), lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(title) \(row.name)")
    }
}

private struct AppsShareLinkRow: View {
    let link: AppsShareLink
    let busy: Bool
    let onPause: () -> Void
    let onStop: () -> Void
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(link.title).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text(status).font(.system(size: 12)).foregroundColor(Color.lookSecondary)
                    if let url = link.url {
                        Text(url).font(.system(size: 12)).foregroundColor(Color.lookTertiary).lineLimit(1).truncationMode(.middle)
                    }
                }
                Spacer(minLength: 0)
                if busy { ProgressView() }
            }
            HStack(spacing: 8) {
                if let url = link.url {
                    button(copied ? "Copied" : "Copy link") {
                        UIPasteboard.general.string = url
                        copied = true
                        Haptics.light()
                        Task { try? await Task.sleep(nanoseconds: 1_500_000_000); copied = false }
                    }
                }
                button(link.paused ? "Resume" : "Pause", action: onPause)
                button("Stop", action: onStop)
            }
            .disabled(busy)
        }
        .padding(12)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private var status: String {
        let kind = link.isLive ? "Live from your computer" : "Hosted"
        return link.paused ? "\(kind) · Paused" : kind
    }

    private func button(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.system(size: 14, weight: .medium)).foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 14).frame(minHeight: 44)
                .background(Color("BgPanel")).clipShape(Capsule())
                .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Consent sheet

/// Says what the app may do before it installs. Tier names match the web sheet.
struct AppsConsentSheet: View {
    let request: AppsShelfModel.ConsentRequest
    let onAllow: () -> Void
    let onCancel: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(request.raised ? "\(request.row.name) wants more access" : "Install \(request.row.name)?")
                .font(.system(size: 20, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    ForEach(AppsTier.allCases, id: \.self) { tier in
                        Text(tier.label)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(tier == request.tier ? Color("OnAccent") : Color.lookSecondary)
                            .padding(.horizontal, 12).padding(.vertical, 6)
                            .background(tier == request.tier ? Color("AccentPrimary") : Color("FillNeutral"))
                            .clipShape(Capsule())
                    }
                }
                Text(request.tier.detail).font(.system(size: 14)).foregroundColor(Color.lookSecondary)
            }
            if !request.added.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("New access").font(.system(size: 13, weight: .semibold)).foregroundColor(Color.lookSecondary)
                    ForEach(request.added, id: \.self) { name in
                        Text("• \(name)").font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
                    }
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                Button(action: onCancel) {
                    Text("Cancel").font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Color("FillNeutral")).clipShape(Capsule())
                }
                Button(action: onAllow) {
                    Text(request.raised ? "Allow" : "Install").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("OnAccent"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Color("AccentPrimary")).clipShape(Capsule())
                }
            }
        }
        .padding(20)
        .background(Color("BgPrimary"))
    }
}

// MARK: - Opened app

/// An app's hosted page, full screen, inside the app (no Safari hand-off).
/// Also used by the Artifacts library when an app card is opened.
struct AppsOpenedView: View {
    let app: AppsShelfView.OpenedApp
    let onClose: () -> Void
    @State private var failed = false
    @State private var reload = 0

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(app.name).font(.system(size: 16, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                Spacer()
                Button("Done", action: onClose)
                    .font(.system(size: 16, weight: .medium)).foregroundColor(Color("TextPrimary")).frame(minHeight: 44)
            }
            .padding(.horizontal, 16)
            .background(Color("BgPrimary"))
            ZStack {
                AppScreenWebView(url: app.url, scrolls: true, reloadToken: reload, onMessage: { _ in }, onFail: { failed = true })
                if failed {
                    VStack(spacing: 8) {
                        Text("Couldn’t load \(app.name).").font(.system(size: 14)).foregroundColor(Color.lookSecondary)
                        Button("Try again") { failed = false; reload += 1 }
                            .font(.system(size: 14, weight: .medium)).foregroundColor(Color("TextPrimary")).frame(minHeight: 44)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color("BgPrimary"))
                }
            }
        }
        .background(Color("BgPrimary").ignoresSafeArea())
    }
}

private struct CatalogShelf: View {
    @ObservedObject var model: AppsShelfModel
    let query: String
    let launch: (AppsShelfRow) -> Void
    @State private var entries: [AppShelfCatalogEntry]?
    @State private var detail: AppShelfCatalogEntry?
    @State private var jobs: [String:String] = [:]
    @State private var message: String?
    @State private var busy = false
    @State private var retry = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Allternit apps").font(.headline)
            if let message {
                Text(message).font(.callout)
                Button("Retry") { retry += 1 }
            }
            if let entries {
                if entries.isEmpty { Text("No apps are available for this account yet.").foregroundStyle(.secondary) }
                ForEach(entries.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }) { entry in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(entry.name).font(.body.bold())
                            Text(entry.blurb).font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if let job = jobs[entry.slug] {
                            ProgressView().accessibilityLabel("Adding")
                                .task(id: job) { await observe(job, slug: entry.slug) }
                            Button("Cancel") {
                                Task {
                                    do {
                                        let _: CatalogAPI.Progress = try await APIClient.shared.post(path: "apps/install-jobs/\(job)/cancel", body: [String:String]())
                                        jobs[entry.slug] = nil
                                        retry += 1
                                    } catch { message = "Check the latest install status." }
                                }
                            }
                        } else if let copy = entry.installed {
                            Button("Open") {
                                Task {
                                    await model.refresh()
                                    if let row = model.yours.first(where: { $0.ref == copy.artifact_id && !$0.slug.isEmpty }) {
                                        launch(row)
                                    } else { message = "Couldn’t open your copy." }
                                }
                            }
                        } else {
                            Button("Add") {
                                Task {
                                    busy = true
                                    defer { busy = false }
                                    do {
                                        let item: AppShelfCatalogEntry = try await APIClient.shared.get(path: "apps/catalog/\(AppsShelfClient.escape(entry.slug))")
                                        guard item.release != nil, item.consent != nil else { throw URLError(.badServerResponse) }
                                        detail = item
                                    } catch { message = "Couldn’t load permissions." }
                                }
                            }.disabled(busy || entry.release == nil)
                        }
                    }.frame(minHeight: 44)
                }
            } else if message == nil { ProgressView() }
        }
        .task(id: retry) {
            message = nil
            do {
                let page: CatalogAPI.Page = try await APIClient.shared.get(path: "apps/catalog")
                try Task.checkCancellation()
                entries = page.items
                jobs = Dictionary(uniqueKeysWithValues: page.items.compactMap { entry in
                    entry.installed?.install_job.map { (entry.slug, $0.id) }
                })
            } catch { if !Task.isCancelled { message = "Allternit apps aren’t available right now." } }
        }
        .sheet(item: $detail) { item in
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Text(item.name).font(.title2.bold())
                    Text(item.blurb)
                    if let release = item.release { Text("Version \(release.version) · \(release.tier)") }
                    ForEach(item.consent?.lines ?? [], id: \.id) { line in Text(line.text) }
                    Button("Allow and add") {
                        detail = nil
                        busy = true
                        Task {
                            defer { busy = false }
                            do { jobs[item.slug] = try await CatalogAPI.install(item) }
                            catch { message = "Couldn’t start the install. Refresh to check its status." }
                        }
                    }.buttonStyle(.borderedProminent).disabled(busy)
                    Button("Not now") { detail = nil }
                }.padding()
            }
        }
    }

    private func observe(_ job: String, slug: String) async {
        do {
            while !Task.isCancelled {
                let progress: CatalogAPI.Progress = try await APIClient.shared.get(path: "apps/install-jobs/\(job)")
                guard jobs[slug] == job else { return }
                if progress.state == "queued" || progress.state == "copying" {
                    try await Task.sleep(nanoseconds: 1_000_000_000)
                    continue
                }
                jobs[slug] = nil
                if progress.state == "failed" { message = "Installation failed. Retry to refresh the catalog." }
                else { retry += 1 }
                await model.refresh()
                return
            }
        } catch {
            if !Task.isCancelled {
                jobs[slug] = nil
                message = "Couldn’t check the install. Retry to reconnect."
            }
        }
    }
}
