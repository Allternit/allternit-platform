import SwiftUI
import SafariServices

/// Delivery texts waiting for a crew tap, shown inside the Apps screen (no rail tab).
/// Contract §11: the person approves the exact text. The sheet shows the full body and the
/// recipient's last 4; "Send" posts the hash of what is on screen with surface `ios_sheet`.
/// iOS never sends the SMS: the crew's Android business phone does (§11.6).
@MainActor
final class DeliveryTextsModel: ObservableObject {
    @Published var holds: [DeliveryHold] = []
    @Published var workspaces: [DeliveryWorkspace] = []
    @Published var selectedWorkspace: String? = OutboxStore.deliveryWorkspaceId
    @Published var reviewing: DeliveryHold?
    @Published var busy = false
    @Published var error: String?
    /// The text the person just approved or refused, shown once in the list.
    @Published var notice: String?
    private var workspace: DeliveryWorkspace?
    private let client: DeliveryClient

    init(client: DeliveryClient = .shared) { self.client = client }

    func refresh() async {
        do {
            workspaces = try await client.workspaces().filter { $0.canReviewTexts }
            if let saved = selectedWorkspace, !workspaces.contains(where: { $0.id == saved }) { selectedWorkspace = nil }
            if selectedWorkspace == nil { selectedWorkspace = workspaces.count == 1 ? workspaces.first?.id : nil }
            OutboxStore.deliveryWorkspaceId = selectedWorkspace
            guard let ws = try await client.workspace(roles: ["owner", "dispatcher"]) else { holds = []; return }
            workspace = ws
            holds = try await client.heldTexts(workspace: ws).filter { !$0.body.isEmpty }
        } catch let e as DeliveryError where e.status == 403 || e.status == 404 {
            holds = []
        } catch {
            self.error = "Couldn't refresh delivery texts. Check your connection and choose a workspace."
            holds = []
            reviewing = nil
        }
        // A sheet that is open follows the newest wording, so the person never approves an old text.
        if let open = reviewing { reviewing = holds.first { $0.id == open.id } }
    }

    func approve(_ hold: DeliveryHold) async {
        guard let workspace, !busy else { return }
        busy = true; error = nil
        defer { busy = false }
        do {
            let result = try await client.approve(hold, workspace: workspace)
            if result.status == "queued" {
                notice = "Approved. Your business phone sends it."
                reviewing = nil
            } else {
                error = Self.explain(result.code)
            }
        } catch let e as DeliveryError {
            error = Self.explain(e.code, fallback: e.message)
        } catch {
            self.error = "Couldn't approve. Try again."
        }
        await refresh()
    }

    func deny(_ hold: DeliveryHold) async {
        guard let workspace, !busy else { return }
        busy = true; error = nil
        defer { busy = false }
        do {
            try await client.deny(hold, workspace: workspace)
            notice = "Not sent."
            reviewing = nil
        } catch let e as DeliveryError {
            error = e.message
        } catch {
            self.error = "Couldn't update this text. Try again."
        }
        await refresh()
    }

    static func explain(_ code: String?, fallback: String = "Couldn't approve. Try again.") -> String {
        switch code {
        case "changed": return "This text changed. Read the new wording, then approve it."
        case "expired": return "This text expired. Ask for a new one from the order."
        case "already_decided": return "This text was already approved or refused."
        case "sms_disabled": return "Texting is turned off for this workspace."
        case "opted_out": return "This customer asked not to get texts."
        case "quiet_hours": return "It is quiet hours. Send this text after they end."
        case "daily_cap": return "The daily text limit is reached."
        case "review_required": return "This text has to be approved from the review screen."
        case "forbidden": return "You don't have access to approve this text."
        default: return fallback
        }
    }
}

/// The shelf section: one row per held text.
struct DeliveryTextsSection: View {
    @ObservedObject var model: DeliveryTextsModel

    var body: some View {
        if !model.holds.isEmpty || model.notice != nil || model.workspaces.count > 1 || model.error != nil {
            VStack(alignment: .leading, spacing: 10) {
                Text("Delivery texts to approve").font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextSecondary"))
                    .accessibilityAddTraits(.isHeader)
                if model.workspaces.count > 1 {
                    Picker("Delivery workspace", selection: $model.selectedWorkspace) {
                        Text("Choose workspace").tag(String?.none)
                        ForEach(model.workspaces) { ws in Text(ws.name).tag(Optional(ws.id)) }
                    }
                    .onChange(of: model.selectedWorkspace) { _, _ in
                        model.reviewing = nil
                        OutboxStore.deliveryWorkspaceId = model.selectedWorkspace
                        Task { await model.refresh() }
                    }
                }
                if let error = model.error { Text(error).font(.system(size: 13)) }
                if let notice = model.notice {
                    Text(notice).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                }
                ForEach(model.holds) { hold in
                    Button { model.error = nil; model.reviewing = hold } label: {
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(title(hold)).font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                                Text(hold.blockedReason ?? "Review before it is sent")
                                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                            }
                            Spacer()
                            Image(systemName: "chevron.right").font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
                        }
                        .padding(14).frame(minHeight: 56)
                        .background(Color("FillNeutral"))
                        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func title(_ hold: DeliveryHold) -> String {
        let who = hold.recipientLabel + (hold.toLast4.isEmpty ? "" : " ending \(hold.toLast4)")
        return who
    }
}

/// Shows the exact text and approves it by hash.
struct DeliveryTextReviewSheet: View {
    let hold: DeliveryHold
    @ObservedObject var model: DeliveryTextsModel

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
        VStack(alignment: .leading, spacing: 16) {
            Text("Review this text").font(.system(size: 20, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            VStack(alignment: .leading, spacing: 4) {
                Text("To").font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextSecondary"))
                Text(hold.recipientLabel + ": " + (hold.recipientE164 ?? "Exact recipient unavailable"))
                    .font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                if let order = hold.orderNo, !order.isEmpty {
                    Text("Order \(order)").font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                }
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Exact text").font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextSecondary"))
                ScrollView {
                    Text(hold.body).font(.system(size: 16)).foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                }
                .padding(14)
                .background(Color("FillNeutral"))
                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            }
            Text("Hash: \(hold.bodyHash)").font(.system(size: 11, design: .monospaced)).textSelection(.enabled)
            Text("Expires: \(hold.expiresAt ?? "Unavailable")").font(.system(size: 12))
            Text("Your business phone sends this text only after you tap Send. It sends nothing else.")
                .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
            if let reason = hold.blockedReason {
                Text(reason).font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
            }
            if let error = model.error {
                Text(error).font(.system(size: 14)).foregroundColor(Color("TextPrimary")).accessibilityLabel("Error: \(error)")
            }
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                Button { Task { await model.deny(hold) } } label: {
                    Text("Don't send").font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48).background(Color("FillNeutral")).clipShape(Capsule())
                }
                Button { Task { await model.approve(hold) } } label: {
                    Text("Send").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("OnAccent"))
                        .frame(maxWidth: .infinity, minHeight: 48).background(Color("AccentPrimary")).clipShape(Capsule())
                        .opacity(hold.isApprovable ? 1 : 0.4)
                }
                .disabled(!hold.isApprovable || model.busy)
            }
            .disabled(model.busy)
        }
        .padding(20)
        .background(Color("BgPrimary"))
        }
    }
}

/// Delivery stays in Apps / a deep-link sheet. The same trusted MCP document opens a shared intake draft.
struct DeliveryNativeAppView: View {
    let intake: String?
    let requestedWorkspace: String?
    @State private var workspaces: [DeliveryWorkspace] = []
    @State private var selected: String?
    @State private var loaded = false
    @State private var error: String?
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text("Delivery").font(.title2)
                if let error { Text(error) }
                if !loaded && error == nil { ProgressView() }
                if workspaces.count > 1 {
                    Picker("Delivery workspace", selection: $selected) {
                        Text("Choose workspace").tag(String?.none)
                        ForEach(workspaces) { ws in Text(ws.name).tag(Optional(ws.id)) }
                    }
                }
                if loaded && (selected != nil || workspaces.isEmpty) {
                    let scopedOrder = requestedWorkspace == nil || requestedWorkspace == selected ? intake : nil
                    if let selected {
                        DeliveryServicePanel(workspace: selected, initialOrder: scopedOrder)
                            .id([selected, scopedOrder ?? ""])
                    }
                    DeliveryNativeDocument(intake: scopedOrder, workspace: selected).id([selected, scopedOrder])
                }
                Text("Shared photos need a selected workspace. iPhone reviews texts; the enrolled Android business phone submits them.")
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            }.padding()
        }
        .task {
            do {
                workspaces = try await DeliveryClient.shared.workspaces()
                if let requestedWorkspace, !workspaces.contains(where: { $0.id == requestedWorkspace }) {
                    error = "This Delivery workspace is unavailable for your account."
                    return
                }
                let preferred = requestedWorkspace ?? OutboxStore.deliveryWorkspaceId
                selected = workspaces.first(where: { $0.id == preferred })?.id ?? (workspaces.count == 1 ? workspaces.first?.id : nil)
                OutboxStore.deliveryWorkspaceId = selected
                loaded = true
            } catch { self.error = "Couldn't open Delivery. Check sign-in and connection." }
        }
        .onChange(of: selected) { _, id in
            OutboxStore.deliveryWorkspaceId = id
            if id != nil { Task { await ShareOutboxDrainer.shared.drain() } }
        }
    }
}

private struct DeliveryNativeDocument: View {
    @StateObject private var state: AnswerCardState
    init(intake: String?, workspace: String?) {
        var input: [String: JSONValue] = [:]
        if let intake { input["intake"] = .string(intake) }
        if let workspace { input["workspace_id"] = .string(workspace) }
        let app = AnswerAppRegion(serverId: AnswerAppRegion.deliveryConnectorId, resourceUri: AnswerAppRegion.deliveryResourceUri,
                                  title: "Delivery", toolInput: input, height: 480)
        _state = StateObject(wrappedValue: AnswerCardState(card: AnswerCardEnvelope(template: "delivery", title: "Delivery", payload: .other, app: app)))
    }
    var body: some View {
        VStack {
            if let app = state.app { McpAppRegionView(controller: app) }
            AnswerCardFoot(state: state)
        }
    }
}

private struct DeliveryServicePanel: View {
    let workspace: String
    @State private var order: String
    @State private var loading = false
    @State private var result: String?
    @State private var browser = false

    init(workspace: String, initialOrder: String?) {
        self.workspace = workspace
        _order = State(initialValue: initialOrder ?? "")
    }

    var body: some View {
        let url = DeliveryService.appURL(workspace: workspace, order: order.isEmpty ? nil : order)
        DisclosureGroup("Service summary and links") {
            VStack(alignment: .leading, spacing: 10) {
                TextField("Order ID (dlo_…)", text: $order)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    .textFieldStyle(.roundedBorder).disabled(loading)
                    .onChange(of: order) { _, _ in result = nil }
                if url == nil { Text("Enter a valid Delivery order ID.") }
                Button("Load summary") { loading = true }
                    .disabled(loading || order.isEmpty || url == nil)
                if loading { ProgressView() }
                if let result { Text(result) }
                Button(order.isEmpty ? "Open signed-in Delivery" : "Open order and links") { browser = true }
                    .disabled(url == nil)
                Text("Sign in as owner or dispatcher to manage customer and rep links.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            .padding(.vertical, 8)
        }
        .sheet(isPresented: $browser) {
            if let url { DeliveryBrowser(url: url) }
        }
        .task(id: loading) {
            guard loading else { return }
            defer { loading = false }
            result = nil
            do { result = try await DeliveryService.summary(workspace: workspace, order: order) }
            catch { result = "Summary unavailable. Check service setup, order ID and workspace access." }
        }
    }
}

private struct DeliveryBrowser: UIViewControllerRepresentable {
    let url: URL
    func makeUIViewController(context: Context) -> SFSafariViewController { SFSafariViewController(url: url) }
    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}
