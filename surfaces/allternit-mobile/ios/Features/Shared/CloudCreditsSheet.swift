import SwiftUI
import UIKit
import SafariServices

// "Allternit Cloud models need credits" on the phone
// (CONTRACT-cloud-credits-2026-11-15). Opened from a locked row in the model
// picker, from a send on a locked model (D9) and from a 402 refusal.
// Where the App Store sells credit packs (server `store.apple.enabled` and
// StoreKit products, any storefront) the packs are In-App Purchase buttons
// priced by the App Store. On the US storefront the sheet also links out to
// the web to buy (StorefrontGate). With neither, it shows the title, one
// line and OK, with no price and no link (D12).

enum CloudCreditsCopy {
    static let titleRequired = "Allternit Cloud models need credits"
    static let titleExhausted = "Your Cloud credits are used up"
    static let body = "Free accounts don't include Cloud usage. $1 buys $1 of credit. Plans and API keys you connect still work without credits."
    /// With App Store packs: store prices are higher than the credits, so no "$1 buys $1".
    static let bodyStore = "Free accounts don't include Cloud usage. Credits work on all your devices. Plans and API keys you connect still work without credits."
    static let buyWeb = "Buy on allternit.com"
    /// The one line shown where purchase links aren't allowed: no price, no link.
    static let lineRequired = "Free accounts don't include Cloud usage."
    static let lineExhausted = "Plans and API keys you connect still work without credits."
    static let packs = ["$10", "$25", "$50", "$100"]
    static let buy = "Buy credits"
    static let plan = "Choose a plan"
    static let planNote = "Plus includes monthly credits."
    static let secure = "Secure checkout by Stripe"
    static let preparing = "Preparing checkout…"
    static let done = "Done"
    static let notNow = "Not now"
    static let ok = "OK"

    static let titleAddCredits = "Add credits"
    static let titleChangePlan = "Change plan"
    static let bodyAddCredits = "$1 buys $1 of Allternit Cloud credit. Credits work on all your devices."
    static let bodyChangePlan = "Pick a plan. Checkout finishes on allternit.com, then you come back here."

    static func title(_ request: CloudCreditsRequest) -> String {
        switch request.focus {
        case .packs: return titleAddCredits
        case .plans: return titleChangePlan
        case .any: return title(request.reason)
        }
    }

    static func title(_ reason: String?) -> String {
        if OpenModelsCopy.isOpenReason(reason) { return "Open models need credits" }
        return reason == "credits_exhausted" ? titleExhausted : titleRequired
    }

    static func line(_ reason: String?) -> String {
        if let open = OpenModelsCopy.message(forReason: reason) { return open }
        return reason == "credits_exhausted" ? lineExhausted : lineRequired
    }

    /// "GLM 5.3: $0.90 per 1M input, $3.30 per 1M output"; nil without both prices.
    static func priceLine(model: String?, input: Double?, output: Double?) -> String? {
        guard let model, let input, let output else { return nil }
        return "\(model): \(money(input)) per 1M input, \(money(output)) per 1M output"
    }

    static func money(_ value: Double) -> String { String(format: "$%.2f", value) }
}

/// One showing of the sheet: why, and which model the person picked.
struct CloudCreditsRequest: Identifiable, Equatable {
    let id = UUID()
    /// `credits_required` or `credits_exhausted`.
    let reason: String?
    let modelId: String?
    let modelName: String?
    let inputPer1mUsd: Double?
    let outputPer1mUsd: Double?
    /// Which part of the checkout opens: everything (the Cloud-credits gate),
    /// or only the packs / only the plans (Settings -> Billing, item 81).
    enum Focus: Equatable { case any, packs, plans }
    let focus: Focus

    init(reason: String?, modelId: String? = nil, modelName: String? = nil,
         inputPer1mUsd: Double? = nil, outputPer1mUsd: Double? = nil, focus: Focus = .any) {
        self.focus = focus
        self.reason = reason
        self.modelId = modelId
        self.modelName = modelName
        self.inputPer1mUsd = inputPer1mUsd
        self.outputPer1mUsd = outputPer1mUsd
    }
}

/// Builds requests and remembers the locked model the person tried, so it is
/// selected once the entitlement turns allowed (contract client rules).
@MainActor
enum CloudCreditsGate {
    /// The locked model the person tried last; picked when credits arrive.
    private(set) static var pendingModelId: String? = nil

    static func request(modelId: String?, reason: String?) -> CloudCreditsRequest {
        let store = ModelStore.shared
        let row = store.cloudRow(for: modelId)
        pendingModelId = modelId
        return CloudCreditsRequest(
            reason: reason ?? AccountPlanStore.shared.cloudModels?.reason,
            modelId: modelId,
            modelName: row?.name ?? store.chatModels.first { $0.id == modelId }?.name,
            inputPer1mUsd: row?.inputPer1mUsd,
            outputPer1mUsd: row?.outputPer1mUsd
        )
    }

    /// Called after every plan-store load: once the tried model is no longer
    /// locked, select it.
    static func entitlementChanged(_ entitlement: CloudModelsEntitlement?) {
        guard let pending = pendingModelId, entitlement != nil, !ModelStore.shared.isCloudLocked(pending) else { return }
        pendingModelId = nil
        ModelStore.shared.userSelectedModel(pending)
    }

    static func clearPending() { pendingModelId = nil }

    /// The relayed (computer) path turns the server's 402 into prose and
    /// loses `error.code` (contract pre-check e). Recognize it from the text.
    nonisolated static func reason(inRelayedError text: String?) -> String? {
        guard let text = text?.lowercased(), !text.isEmpty else { return nil }
        if text.contains("credits_exhausted") || text.contains("credits are used up") { return "credits_exhausted" }
        if text.contains("credits_required") || text.contains("need credits") || text.contains("needs credits")
            || text.contains("payment required") || text.range(of: #"\b402\b"#, options: .regularExpression) != nil {
            return "credits_required"
        }
        return nil
    }
}

// MARK: - Web checkout that feels native (item 73, Eoj 12-01)
// No Apple In-App Purchase yet: packs and plans are chosen here, the server
// makes the Stripe Checkout session for the signed-in account, and it opens in
// an in-app Safari sheet. While it is open the credits and plan are polled;
// when they change the sheet closes itself and a native success state plays.

@MainActor
final class WebCheckoutModel: ObservableObject {
    struct Pack: Identifiable, Equatable { let id: String; let label: String; let credits: Double }
    struct Plan: Identifiable, Equatable {
        let id: String; let label: String; let price: Double; let credits: Double; let rollover: Double?
    }
    enum Item: Equatable { case pack(Pack), plan(Plan) }

    @Published private(set) var packs: [Pack] = []
    @Published private(set) var plans: [Plan] = []
    @Published var selectedPackId: String? = nil
    @Published private(set) var busyId: String? = nil
    @Published private(set) var errorText: String? = nil
    @Published var page: IdentifiableURL? = nil
    @Published private(set) var successTitle: String? = nil

    /// Any allowed allternit page; Stripe sends the buyer there when done and
    /// the sheet is already closed by the poll. cmd/allternit-cloud-api
    /// routes/billing_checkout.rs `client_return_url` (m.allternit.com is on the list).
    static let returnURL = "https://m.allternit.com/"
    private static let pollSeconds: UInt64 = 2
    private static let pollLimit = 300 // 10 minutes

    private struct PackList: Decodable { let packs: [PackRow] }
    private struct PackRow: Decodable {
        let id: String, label: String, creditsUsd: Double
        enum CodingKeys: String, CodingKey { case id, label; case creditsUsd = "credits_usd" }
    }
    private struct PlanList: Decodable { let plans: [PlanRow] }
    private struct PlanRow: Decodable {
        let id: String, label: String, priceUsd: Double, monthlyCreditsUsd: Double, rolloverCapUsd: Double?
        enum CodingKeys: String, CodingKey {
            case id, label
            case priceUsd = "price_usd", monthlyCreditsUsd = "monthly_credits_usd", rolloverCapUsd = "rollover_cap_usd"
        }
    }
    private struct PackBody: Encodable { let packId: String; let uiMode = "hosted"
        enum CodingKeys: String, CodingKey { case packId = "pack_id", uiMode = "ui_mode" } }
    private struct PlanBody: Encodable { let planId: String; let uiMode = "hosted"
        enum CodingKeys: String, CodingKey { case planId = "plan_id", uiMode = "ui_mode" } }
    private struct Reply: Decodable {
        let checkoutUrl: String
        enum CodingKeys: String, CodingKey { case checkoutUrl = "checkout_url" }
    }

    private var pollTask: Task<Void, Never>? = nil
    private var baseline: (balance: Double, planId: String, paid: Bool)? = nil
    private var pending: Item? = nil

    func load() async {
        if let rows: PackList = try? await APIClient.shared.get(path: "billing/packs") {
            packs = rows.packs.map { Pack(id: $0.id, label: $0.label, credits: $0.creditsUsd) }
            if selectedPackId == nil { selectedPackId = packs.count > 1 ? packs[1].id : packs.first?.id }
        }
        if let rows: PlanList = try? await APIClient.shared.get(path: "billing/plans") {
            plans = rows.plans.map { Plan(id: $0.id, label: $0.label, price: $0.priceUsd, credits: $0.monthlyCreditsUsd, rollover: $0.rolloverCapUsd) }
        }
    }

    var selectedPack: Pack? { packs.first { $0.id == selectedPackId } }

    func start(_ item: Item) async {
        guard busyId == nil else { return }
        guard AuthManager.shared.isSignedIn else { AuthManager.shared.signIn(); return }
        errorText = nil
        switch item { case .pack(let p): busyId = p.id; case .plan(let p): busyId = p.id }
        defer { busyId = nil }
        do {
            let query = "?return_url=" + (Self.returnURL.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
            let reply: Reply
            switch item {
            case .pack(let p): reply = try await APIClient.shared.post(path: "billing/checkout" + query, body: PackBody(packId: p.id))
            case .plan(let p): reply = try await APIClient.shared.post(path: "billing/subscribe" + query, body: PlanBody(planId: p.id))
            }
            guard let url = URL(string: reply.checkoutUrl), url.scheme == "https" else { throw APIError.invalidResponse }
            baseline = await snapshot()
            pending = item
            page = IdentifiableURL(url: url)
            startPolling()
        } catch {
            errorText = "Couldn't start checkout. Try again."
        }
    }

    /// The user closed the Safari sheet: look once, then return quietly.
    func safariClosed() {
        pollTask?.cancel()
        page = nil
        Task { _ = await checkChanged() }
    }

    func stop() { pollTask?.cancel() }

    private func snapshot() async -> (balance: Double, planId: String, paid: Bool)? {
        async let c: BillingCredits? = try? await APIClient.shared.get(path: "billing/credits")
        async let s: BillingSubscription? = try? await APIClient.shared.get(path: "billing/subscription")
        let (credits, sub) = await (c, s)
        guard credits != nil || sub != nil else { return nil }
        return (credits?.balanceUsd ?? baseline?.balance ?? 0, sub?.planId ?? baseline?.planId ?? "free", sub?.isPaid ?? false)
    }

    private func startPolling() {
        pollTask?.cancel()
        pollTask = Task { [weak self] in
            for _ in 0..<Self.pollLimit {
                try? await Task.sleep(nanoseconds: Self.pollSeconds * 1_000_000_000)
                if Task.isCancelled { return }
                if await self?.checkChanged() == true { return }
            }
        }
    }

    /// True (and the success state plays) when the credits or plan moved.
    private func checkChanged() async -> Bool {
        guard let base = baseline, let item = pending, let now = await snapshot() else { return false }
        let planMoved = now.planId != base.planId || (now.paid && !base.paid)
        let creditsMoved = now.balance > base.balance + 0.004
        var changed = false
        switch item {
        case .pack: changed = creditsMoved
        case .plan: changed = planMoved
        }
        guard changed else { return false }
        pollTask?.cancel()
        pending = nil
        page = nil
        switch item {
        case .pack(let p): successTitle = "\(Int(p.credits.rounded())) credits added"
        case .plan(let p): successTitle = "You're on \(p.label)"
        }
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        AccountPlanStore.shared.load(force: true)
        return true
    }
}

/// SFSafariViewController with a Close button and no reader mode; tells the
/// model when the person closes it.
private struct CheckoutSafariView: UIViewControllerRepresentable {
    let url: URL
    let onClose: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onClose: onClose) }

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let config = SFSafariViewController.Configuration()
        config.entersReaderIfAvailable = false
        let vc = SFSafariViewController(url: url, configuration: config)
        vc.dismissButtonStyle = .close
        vc.preferredControlTintColor = UIColor(SetupPalette.ink)
        vc.delegate = context.coordinator
        return vc
    }

    func updateUIViewController(_ uiViewController: SFSafariViewController, context: Context) {}

    final class Coordinator: NSObject, SFSafariViewControllerDelegate {
        let onClose: () -> Void
        init(onClose: @escaping () -> Void) { self.onClose = onClose }
        func safariViewControllerDidFinish(_ controller: SFSafariViewController) { onClose() }
    }
}

struct CloudCreditsSheet: View {
    let request: CloudCreditsRequest
    /// Test and gallery seam: forces the storefront answer. nil = StorefrontGate.
    var allowsPurchaseLinksOverride: Bool? = nil

    @ObservedObject private var storefront = StorefrontGate.shared
    @ObservedObject private var store = StorePurchaseManager.shared
    @ObservedObject private var account = AccountPlanStore.shared
    @StateObject private var web = WebCheckoutModel()
    @Environment(\.dismiss) private var dismiss

    private var allowsLinks: Bool { allowsPurchaseLinksOverride ?? storefront.allowsPurchaseLinks }
    /// App Store packs can be bought here (off until Apple is switched on;
    /// DEBUG `-store-local` turns them on for the Simulator).
    private var storePacks: Bool { storefront.showsStoreButtons(for: .pack) }
    /// The web checkout is the way to buy; StoreKit stays compiled but off.
    private var webCheckout: Bool {
        #if DEBUG
        if StorefrontGate.storeLocal { return false }
        #endif
        return allowsLinks
    }
    private var canBuy: Bool { webCheckout || storePacks }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                CreditMeterView(exhausted: request.reason == "credits_exhausted", celebrate: web.successTitle != nil)
                if let done = web.successTitle {
                    Text(done)
                        .font(.title3.weight(.semibold))
                        .foregroundStyle(SetupPalette.ink)
                        .accessibilityAddTraits(.isHeader)
                    Button(CloudCreditsCopy.done) {
                        CloudCreditsGate.clearPending()
                        dismiss()
                    }
                    .buttonStyle(SetupPrimaryButtonStyle())
                } else {
                    Text(CloudCreditsCopy.title(request))
                        .font(.title3.weight(.semibold))
                        .foregroundStyle(SetupPalette.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    if canBuy {
                        purchaseContent
                    } else {
                        Text(CloudCreditsCopy.line(request.reason))
                            .font(.subheadline)
                            .foregroundStyle(SetupPalette.sub)
                            .fixedSize(horizontal: false, vertical: true)
                        Button(CloudCreditsCopy.ok) { dismiss() }
                            .buttonStyle(SetupPrimaryButtonStyle())
                            .padding(.top, 4)
                    }
                }
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(SetupPalette.bg, in: RoundedRectangle(cornerRadius: 20))
            .padding(.horizontal, 12)
            .padding(.top, 20)
            .padding(.bottom, 12)
        }
        .scrollBounceBehavior(.basedOnSize)
        .presentationBackground(SetupPalette.fill)
        .presentationDetents(canBuy ? [.large] : [.height(330)])
        .presentationDragIndicator(.visible)
        .onAppear { if !allowsLinks { storefront.refresh() } }
        .task { await store.loadCatalog() }
        .task { if webCheckout { await web.load() } }
        .onDisappear { web.stop() }
        .sheet(item: $web.page) { page in
            CheckoutSafariView(url: page.url) { web.safariClosed() }.ignoresSafeArea()
        }
    }

    /// Plans through the App Store: on, and no plan billed elsewhere.
    private var storePlans: Bool {
        storefront.showsStoreButtons(for: .plan) && StorePurchaseManager.planPurchaseAllowed(AccountPlanStore.shared.subscription)
    }

    @ViewBuilder
    private var intro: some View {
        if request.focus != .any {
            Text(request.focus == .packs ? CloudCreditsCopy.bodyAddCredits : CloudCreditsCopy.bodyChangePlan)
                .font(.subheadline)
                .foregroundStyle(SetupPalette.sub)
                .fixedSize(horizontal: false, vertical: true)
        } else {
        Text(OpenModelsCopy.isOpenReason(request.reason) ? OpenModelsCopy.message(forReason: request.reason) ?? "" : webCheckout ? CloudCreditsCopy.body : CloudCreditsCopy.bodyStore)
            .font(.subheadline)
            .foregroundStyle(SetupPalette.sub)
            .fixedSize(horizontal: false, vertical: true)
        if let price = CloudCreditsCopy.priceLine(model: request.modelName, input: request.inputPer1mUsd, output: request.outputPer1mUsd) {
            Text(price)
                .font(.footnote.weight(.semibold))
                .foregroundStyle(SetupPalette.ink)
                .fixedSize(horizontal: false, vertical: true)
        }
        }
    }

    @ViewBuilder
    private var purchaseContent: some View {
        intro
        if webCheckout { webContent } else { storeContent }
    }

    /// Packs and plans drawn here; Stripe opens in the in-app sheet.
    @ViewBuilder
    private var webContent: some View {
        let columns = [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)]
        if request.focus != .plans {
        LazyVGrid(columns: columns, spacing: 8) {
            ForEach(web.packs) { pack in
                let selected = web.selectedPackId == pack.id
                Button { web.selectedPackId = pack.id } label: {
                    VStack(spacing: 2) {
                        Text(pack.label)
                            .font(.system(size: 17, weight: .semibold))
                            .foregroundStyle(SetupPalette.ink)
                        Text("\(Int(pack.credits.rounded())) credits")
                            .font(.system(size: 11.5))
                            .foregroundStyle(SetupPalette.sub)
                    }
                    .frame(maxWidth: .infinity, minHeight: 56)
                    .background(selected ? SetupPalette.fill : SetupPalette.bg, in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(selected ? SetupPalette.ink : SetupPalette.line, lineWidth: selected ? 1.5 : 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(pack.label), \(Int(pack.credits.rounded())) credits")
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        if let pack = web.selectedPack {
            Button {
                Task { await web.start(.pack(pack)) }
            } label: {
                HStack(spacing: 8) {
                    if web.busyId == pack.id { ProgressView().controlSize(.small) }
                    Text(web.busyId == pack.id ? CloudCreditsCopy.preparing : "Buy \(pack.label) of credits")
                }
            }
            .buttonStyle(SetupPrimaryButtonStyle())
            .disabled(web.busyId != nil)
        }
        }
        if showsPlans, !web.plans.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text(CloudCreditsCopy.plan)
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(SetupPalette.sub)
                    .accessibilityAddTraits(.isHeader)
                ForEach(web.plans) { planTicket($0) }
                Text(CloudCreditsCopy.planNote)
                    .font(.caption)
                    .foregroundStyle(SetupPalette.mut)
            }
        }
        if let error = web.errorText {
            Text(error)
                .font(.footnote)
                .foregroundStyle(Color.red)
                .accessibilityLabel(error)
        }
        Text(CloudCreditsCopy.secure)
            .font(.caption)
            .foregroundStyle(SetupPalette.mut)
            .frame(maxWidth: .infinity, alignment: .center)
        Button(CloudCreditsCopy.notNow) {
            CloudCreditsGate.clearPending()
            dismiss()
        }
        .buttonStyle(SetupGhostButtonStyle())
    }

    private var showsPlans: Bool {
        switch request.focus {
        case .packs: return false
        case .plans: return true
        case .any: return account.subscription?.isPaid != true
        }
    }

    private func planTicket(_ plan: WebCheckoutModel.Plan) -> some View {
        var lines = [String(format: "$%.0f in Allternit Cloud credits each month", plan.credits)]
        if let cap = plan.rollover { lines.append(String(format: "Unused credits roll over, up to $%.0f", cap)) }
        return PlanTicketView(
            planId: plan.id, label: plan.label, price: String(format: "$%.0f", plan.price),
            lines: lines, current: account.subscription?.isPaid == true && account.subscription?.planId == plan.id,
            actionTitle: web.busyId == plan.id ? CloudCreditsCopy.preparing : "Subscribe",
            action: { Task { await web.start(.plan(plan)) } }
        )
        .disabled(web.busyId != nil)
    }

    /// StoreKit: compiled but off until Apple is switched on (or `-store-local`).
    @ViewBuilder
    private var storeContent: some View {
        StorePackGrid(store: store)
        StorePurchaseNoticeView(store: store)
        if storePlans {
            VStack(alignment: .leading, spacing: 8) {
                Text(CloudCreditsCopy.plan)
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(SetupPalette.sub)
                    .accessibilityAddTraits(.isHeader)
                ForEach(store.plans) { StorePlanTicket(item: $0, store: store) }
                Text(CloudCreditsCopy.planNote)
                    .font(.caption)
                    .foregroundStyle(SetupPalette.mut)
            }
        }
        VStack(spacing: 8) {
            StoreRestoreButton(store: store)
            StoreTermsView(store: store)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(CloudCreditsCopy.notNow) {
                CloudCreditsGate.clearPending()
                dismiss()
            }
            .buttonStyle(SetupGhostButtonStyle())
        }
        .padding(.top, 2)
    }
}

/// A stack of coins that fills in about 1.6 s, then stays still. Under
/// Reduce Motion it is drawn full. `exhausted` draws it with one coin left.
private struct CreditMeterView: View {
    let exhausted: Bool
    var celebrate = false
    @ReducedMotion private var reduceMotion
    @State private var filled = 0

    private let coins = 5

    private var target: Int { exhausted && !celebrate ? 1 : coins }
    private var shown: Int { reduceMotion ? target : filled }

    var body: some View {
        VStack(spacing: -7) {
            ForEach((0..<coins).reversed(), id: \.self) { i in
                Capsule()
                    .fill(i < shown ? SetupPalette.ink : SetupPalette.bg)
                    .overlay(Capsule().stroke(i < shown ? SetupPalette.bg.opacity(0.4) : SetupPalette.line, lineWidth: 1))
                    .frame(width: 40, height: 16)
            }
        }
        .frame(width: 56, height: 56)
        .background(SetupPalette.fill, in: RoundedRectangle(cornerRadius: 14))
        .onAppear {
            guard !reduceMotion else { return }
            filled = 0
            for step in 1...target {
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.6 * Double(step) / Double(target)) {
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.7)) { filled = step }
                }
            }
        }
        .onChange(of: celebrate) { _, on in
            guard on, !reduceMotion, filled < coins else { return }
            for step in (filled + 1)...coins {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.12 * Double(step - filled)) {
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.7)) { filled = max(filled, step) }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(celebrate ? "Credits added" : exhausted ? "Credits used up" : "Credits")
    }
}

/// Full-width secondary button: white with a hairline border.
private struct OutlineButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13.5, weight: .semibold))
            .foregroundStyle(SetupPalette.ink)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(configuration.isPressed ? SetupPalette.fill : SetupPalette.bg, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(SetupPalette.line, lineWidth: 1))
            .contentShape(Rectangle())
    }
}

/// Title then a small trailing icon (the link-out arrow).
private struct TrailingIconLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 6) {
            configuration.title
            configuration.icon.font(.caption.weight(.semibold))
        }
    }
}

#if DEBUG
/// Debug only: shows the credits sheet or the locked picker with fixtures for
/// screenshots (`-cloud-credits-gallery us|intl|us-exhausted|picker`).
@MainActor enum CloudCreditsGallery {
    private static var window: UIWindow?

    static func installIfRequested() {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "-cloud-credits-gallery"), i + 1 < args.count else { return }
        let page = args[i + 1]
        let locked = CloudModelsEntitlement(allowed: false, reason: page == "us-exhausted" ? "credits_exhausted" : "credits_required",
                                            balanceUsd: 0, byokProviders: ["deepseek"])
        AccountPlanStore.shared.setFixture(credits: BillingCredits(balanceUsd: 0, monthToDateUsageUsd: 0, cloudModels: locked))
        ModelStore.shared.setFixtures(models: [], cloudCatalog: [
            SetupModelRow(id: "glm-5.3", name: "GLM 5.3", provider: "deepinfra", isDefault: true, lane: "standard", inputPer1mUsd: 0.9, outputPer1mUsd: 3.3),
            SetupModelRow(id: "kimi-k2.7", name: "Kimi K2.7", provider: "deepinfra", lane: "standard", inputPer1mUsd: 0.6, outputPer1mUsd: 2.5),
            SetupModelRow(id: "deepseek-v4", name: "DeepSeek V4", provider: "deepseek", lane: "standard", inputPer1mUsd: 0.3, outputPer1mUsd: 1.1),
            SetupModelRow(id: "open-llama", name: "Open lane model", provider: "open", lane: "open"),
        ])
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
            guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            w.rootViewController = UIHostingController(rootView: GalleryHost(page: page))
            w.makeKeyAndVisible()
            window = w
        }
    }

    private struct GalleryHost: View {
        let page: String
        @State private var shown = true

        var body: some View {
            Color("BgSecondary")
                .ignoresSafeArea()
                .overlay(alignment: .top) {
                    Text("Fixture gallery · \(page)").font(.caption.weight(.semibold)).foregroundColor(Color("TextSecondary")).padding(.top, 60)
                }
                .sheet(isPresented: $shown) {
                    if page == "picker" {
                        ModelPickerSheet(modelStore: .shared)
                    } else {
                        CloudCreditsSheet(
                            request: CloudCreditsGate.request(modelId: "allternit/glm-5.3", reason: nil),
                            allowsPurchaseLinksOverride: page != "intl"
                        )
                    }
                }
        }
    }
}
#endif
