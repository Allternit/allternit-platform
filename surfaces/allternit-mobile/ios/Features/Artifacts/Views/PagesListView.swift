import SwiftUI
import WebKit

/// One answer page on the person's computer (platform `GET /api/v1/answer-pages`).
struct AnswerPage: Decodable, Identifiable, Equatable {
    let id: String
    let title: String
    let file: String?
    let publishedAt: String?
    let updatedAt: String?
    let url: String?
    let local: Bool?
    let unlisted: Bool?
    let kind: String?
    let lead: String?
    let size: Int?

    /// Past this a live preview is skipped; the card falls back to the public url.
    static let heavyBytes = 1_500_000

    var publicURL: URL? { url.flatMap { URL(string: $0) } }
    var isHeavy: Bool { (size ?? 0) > Self.heavyBytes }
    var date: Date? {
        guard let s = updatedAt ?? publishedAt else { return nil }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: s) ?? ISO8601DateFormatter().date(from: s)
    }
}

struct AnswerPagesPage: Decodable {
    let pages: [AnswerPage]
    let nextCursor: String?
    let total: Int?
}

/// Calls go through `InstanceConnection.runtimeAPIData` like the other computer routes.
enum AnswerPagesClient {
    static func list(cursor: String? = nil, limit: Int = 30) async throws -> AnswerPagesPage {
        var path = "answer-pages?limit=\(limit)"
        if let cursor, let enc = cursor.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) {
            path += "&cursor=\(enc)"
        }
        let client = APIClient.shared
        let request = try await client.authorizedRequest(path: path)
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        if let http = response as? HTTPURLResponse, http.statusCode == 404 {
            return AnswerPagesPage(pages: [], nextCursor: nil, total: 0)
        }
        try client.validate(response, data: data)
        return try JSONDecoder().decode(AnswerPagesPage.self, from: data)
    }

    static func html(id: String) async throws -> String {
        let encoded = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
        let client = APIClient.shared
        let request = try await client.authorizedRequest(path: "answer-pages/\(encoded)/html")
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        return String(decoding: data, as: UTF8.self)
    }
}

@MainActor
final class PagesModel: ObservableObject {
    enum Phase: Equatable { case loading, loaded, noComputer, failed }
    @Published private(set) var pages: [AnswerPage] = []
    @Published private(set) var phase: Phase = .loading
    private var cursor: String?
    private var loadingMore = false

    func load() async {
        if pages.isEmpty { phase = .loading }
        do {
            let page = try await AnswerPagesClient.list()
            pages = page.pages
            cursor = page.nextCursor
            phase = .loaded
        } catch is CancellationError {
            return
        } catch RuntimeRelayError.noComputer {
            pages = []
            phase = .noComputer
        } catch {
            phase = pages.isEmpty ? .failed : .loaded
        }
    }

    func loadMoreIfNeeded(after page: AnswerPage) async {
        guard page.id == pages.last?.id, let next = cursor, !loadingMore else { return }
        loadingMore = true
        defer { loadingMore = false }
        if let more = try? await AnswerPagesClient.list(cursor: next) {
            pages += more.pages.filter { n in !pages.contains { $0.id == n.id } }
            cursor = more.nextCursor
        }
    }
}

/// A real page, rendered once and not interactive (preview) or interactive (full view).
struct AnswerPageWebView: UIViewRepresentable {
    let html: String?
    let url: URL?
    var interactive = false

    func makeUIView(context: Context) -> WKWebView {
        let view = WKWebView(frame: .zero)
        view.isOpaque = false
        view.backgroundColor = .clear
        view.scrollView.isScrollEnabled = interactive
        view.isUserInteractionEnabled = interactive
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        let key = html ?? url?.absoluteString ?? ""
        guard context.coordinator.loaded != key else { return }
        context.coordinator.loaded = key
        if let html { view.loadHTMLString(html, baseURL: nil) }
        else if let url { view.load(URLRequest(url: url)) }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { var loaded = "" }
}

struct PagesListView: View {
    @StateObject private var model = PagesModel()
    @State private var open: AnswerPage?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .task { await model.load() }
        .refreshable { await model.load() }
        .sheet(item: $open) { PageDetailView(page: $0) }
    }

    @ViewBuilder private var content: some View {
        switch model.phase {
        case .loading:
            HStack(spacing: 8) {
                ProgressView()
                Text("Loading pages…").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
            .padding(.vertical, 24)
            .accessibilityElement(children: .combine)
        case .noComputer:
            VStack(spacing: 6) {
                Image(systemName: "desktopcomputer").font(.system(size: 22)).foregroundColor(Color("TextTertiary"))
                Text("Pages live on your computer").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Text("Connect a computer and the answer pages it publishes show up here.")
                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary")).multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 28).padding(.horizontal, 20)
            .accessibilityElement(children: .combine)
        case .failed:
            VStack(spacing: 10) {
                Text("Couldn't load your pages.").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                Button("Retry") { Task { await model.load() } }
                    .font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 14).padding(.vertical, 6)
                    .background(Capsule().fill(Color("FillNeutral")))
            }
            .frame(maxWidth: .infinity).padding(.vertical, 24)
        case .loaded:
            if model.pages.isEmpty {
                Text("No pages yet. Answer pages your agent publishes show up here.")
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity).multilineTextAlignment(.center).padding(.vertical, 24)
            } else {
                LazyVStack(spacing: 12) {
                    ForEach(model.pages) { page in
                        card(page)
                            .task { await model.loadMoreIfNeeded(after: page) }
                    }
                }
            }
        }
    }

    private func card(_ page: AnswerPage) -> some View {
        Button {
            Haptics.light()
            open = page
        } label: {
            VStack(alignment: .leading, spacing: 0) {
                PagePreview(page: page)
                    .frame(height: 150)
                    .frame(maxWidth: .infinity)
                    .clipped()
                VStack(alignment: .leading, spacing: 3) {
                    Text(page.title).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(2)
                    if let lead = page.lead, !lead.isEmpty {
                        Text(lead).font(.system(size: 13)).foregroundColor(Color("TextSecondary")).lineLimit(2)
                    }
                    HStack(spacing: 8) {
                        if let kind = page.kind, !kind.isEmpty { Text(kind.capitalized) }
                        if page.local == true { Text("On this computer only") }
                        if page.date != nil { Text(PlansGrouping.relative(page.date)) }
                    }
                    .font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
            }
            .background(RoundedRectangle(cornerRadius: 16).fill(Color("BgPanel")))
            .clipShape(RoundedRectangle(cornerRadius: 16))
            .overlay(RoundedRectangle(cornerRadius: 16).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 16))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(page.title)
        .accessibilityHint("Opens the page")
    }
}

/// The real page, scaled down. Fetched and loaded only once the card is on screen.
private struct PagePreview: View {
    let page: AnswerPage
    @State private var html: String?
    @State private var failed = false
    private let designWidth: CGFloat = 900

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                Color("FillNeutral")
                if html != nil || (failed || page.isHeavy) && page.publicURL != nil {
                    AnswerPageWebView(html: html, url: html == nil ? page.publicURL : nil)
                        .frame(width: designWidth, height: 150 / (geo.size.width / designWidth))
                        .scaleEffect(geo.size.width / designWidth, anchor: .topLeading)
                        .frame(width: geo.size.width, height: 150, alignment: .topLeading)
                } else if failed || page.isHeavy {
                    Image(systemName: "doc.richtext").font(.system(size: 24)).foregroundColor(Color("TextTertiary"))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: page.id) {
            guard html == nil, !page.isHeavy else { return }
            do { html = try await AnswerPagesClient.html(id: page.id) } catch is CancellationError {} catch { failed = true }
        }
    }
}

struct PageDetailView: View {
    let page: AnswerPage
    @Environment(\.dismiss) private var dismiss
    @State private var html: String?
    @State private var failed = false
    @State private var copied = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text(page.title).font(.system(size: 16, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                Spacer(minLength: 0)
                if let url = page.publicURL {
                    Button { UIApplication.shared.open(url) } label: { Image(systemName: "safari") }
                        .accessibilityLabel("Open in Safari")
                    Button {
                        UIPasteboard.general.string = url.absoluteString
                        Haptics.light()
                        copied = true
                    } label: { Image(systemName: copied ? "checkmark" : "link") }
                        .accessibilityLabel("Copy link")
                }
                Button("Done") { dismiss() }.font(.system(size: 15, weight: .medium))
            }
            .font(.system(size: 17))
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 16).frame(minHeight: 52)
            Divider().overlay(Color("BorderSubtle"))
            if html != nil || ((failed || page.isHeavy) && page.publicURL != nil) {
                AnswerPageWebView(html: html, url: html == nil ? page.publicURL : nil, interactive: true)
            } else if failed || page.isHeavy {
                Text("This page is too large or unavailable here. Open it on your computer.")
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    .multilineTextAlignment(.center).padding(24).frame(maxHeight: .infinity)
            } else {
                ProgressView().frame(maxHeight: .infinity)
            }
        }
        .background(Color("BgPanel"))
        .task {
            guard html == nil, !page.isHeavy else { return }
            do { html = try await AnswerPagesClient.html(id: page.id) } catch is CancellationError {} catch { failed = true }
        }
    }
}
