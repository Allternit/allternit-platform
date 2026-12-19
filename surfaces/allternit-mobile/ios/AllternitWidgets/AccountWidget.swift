import SwiftUI
import WidgetKit
import AppIntents

private struct AccountEntry: TimelineEntry {
    let date = Date()
    let data: [String: Any]
    var id: String { data["id"] as? String ?? "" }
    var version: Int { data["state_version"] as? Int ?? 0 }
    var kind: String { data["kind"] as? String ?? "" }
}

private enum AccountWidgetAPI {
    static func request(id: String? = nil, version: Int = 0) async throws -> Data {
        guard let bytes = SharedAccess.widgetGrant(),
              let grant = try? JSONDecoder().decode([String: String].self, from: bytes),
              let widget = grant["id"], let token = grant["token"], let device = grant["device"],
              id == nil || id == widget, AppGroupStore.cloudBaseURL.scheme == "https"
        else { throw URLError(.userAuthenticationRequired) }
        let path = "api/v1/widgets/" + widget + (id == nil ? "/snapshot" : "/actions/change")
        var req = URLRequest(url: AppGroupStore.cloudBaseURL.appendingPathComponent(path),
                             cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 12)
        req.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        req.setValue(device, forHTTPHeaderField: "X-Widget-Device")
        if id != nil {
            req.httpMethod = "POST"
            req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONEncoder().encode(["state_version": version])
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        guard (response as? HTTPURLResponse)?.statusCode == 200, SharedAccess.widgetGrant() == bytes
        else { throw URLError(.badServerResponse) }
        return data
    }
}

struct ChangeAccountWidget: AppIntent {
    static let title: LocalizedStringResource = "Update app widget"
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication
    @Parameter(title: "Widget") var widget: String
    @Parameter(title: "Revision") var revision: Int
    init() {}
    init(id: String, version: Int) { widget = id; revision = version }
    func perform() async throws -> some IntentResult {
        defer { WidgetCenter.shared.reloadTimelines(ofKind: "AllternitAccountWidget") }
        _ = try await AccountWidgetAPI.request(id: widget, version: revision)
        return .result()
    }
}

private struct AccountProvider: TimelineProvider {
    func placeholder(in context: Context) -> AccountEntry { AccountEntry(data: [:]) }
    func getSnapshot(in context: Context, completion: @escaping @Sendable (AccountEntry) -> Void) {
        completion(placeholder(in: context))
    }
    func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<AccountEntry>) -> Void) {
        Task {
            var entry = AccountEntry(data: [:])
            if let raw = try? await AccountWidgetAPI.request(),
               let json = try? JSONSerialization.jsonObject(with: raw) as? [String: Any],
               let summary = json["summary"] as? [String: Any] { entry = AccountEntry(data: summary) }
            completion(Timeline(entries: [entry], policy: .after(Date().addingTimeInterval(1800))))
        }
    }
}

struct AccountWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AllternitAccountWidget", provider: AccountProvider()) { entry in
            VStack(alignment: .leading, spacing: 8) {
                if entry.id.isEmpty {
                    Text("App widget").font(.headline)
                    Text("Unlock or connect a widget in App settings.").font(.caption)
                } else {
                    Text(entry.data["name"] as? String ?? "App").font(.headline).lineLimit(2)
                    if let status = entry.data["status"] as? String, !status.isEmpty {
                        Text(status).font(.headline.monospacedDigit()).lineLimit(1)
                    }
                    if let metric = entry.data["metric"] as? [String: Any] {
                        Text(metric["display"] as? String ?? "").font(.headline).lineLimit(1)
                        if let chart = metric["chart"] as? String {
                            Text(chart).font(.caption.monospaced()).lineLimit(1).minimumScaleFactor(0.5)
                        }
                    }
                    if let lines = entry.data["lines"] as? [String] {
                        ForEach(lines.indices, id: \.self) { index in
                            Text(lines[index]).font(.caption).lineLimit(1)
                        }
                    }
                    if let progress = entry.data["progress"] as? Double {
                        ProgressView(value: progress).progressViewStyle(.linear)
                    }
                    if entry.kind != "shortcut" {
                        Button(intent: ChangeAccountWidget(id: entry.id, version: entry.version)) {
                            Text(entry.data["button"] as? String ?? "Change").lineLimit(1)
                        }
                    }
                }
            }
            .privacySensitive()
            .widgetURL((entry.data["app_artifact_id"] as? String).flatMap { URL(string: "allternit://account-app/" + $0) })
            .containerBackground(Color("BgPanel"), for: .widget)
        }
        .configurationDisplayName("App widget")
        .description("Your connected counter, toggle or shortcut.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}
