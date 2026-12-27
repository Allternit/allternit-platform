import Foundation
import UIKit
import WidgetKit

/// `GET /api/v1/hosted-runtimes/entitlement` (cloud-api hosted_runtimes.rs,
/// camelCase on the wire): the plan name and the cloud computer hours.
struct HostedEntitlement: Decodable, Equatable, Sendable {
    let planTierId: String
    let planDisplayName: String
    let maxHoursMonthly: Int
    let usedSecondsMonthly: Int
    let remainingSecondsMonthly: Int
    let upgradeUrl: String?
    let billingPortalUrl: String?
}

/// `cloud_models` on `GET /api/v1/billing/credits` and `/me/usage`
/// (CONTRACT-cloud-credits-2026-11-15): may this account run Allternit Cloud
/// models. Every field but `allowed` is optional on the wire.
struct CloudModelsEntitlement: Decodable, Equatable, Sendable {
    let allowed: Bool
    /// nil when allowed, else `credits_required` or `credits_exhausted`.
    let reason: String?
    let balanceUsd: Double?
    /// Catalog provider ids the account has its own key for: rows served by
    /// them are never locked (D5).
    let byokProviders: [String]

    init(allowed: Bool, reason: String? = nil, balanceUsd: Double? = nil, byokProviders: [String] = []) {
        self.allowed = allowed
        self.reason = reason
        self.balanceUsd = balanceUsd
        self.byokProviders = byokProviders
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        allowed = try c.decodeIfPresent(Bool.self, forKey: .allowed) ?? true
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        balanceUsd = try c.decodeIfPresent(Double.self, forKey: .balanceUsd)
        byokProviders = try c.decodeIfPresent([String].self, forKey: .byokProviders) ?? []
    }

    enum CodingKeys: String, CodingKey {
        case allowed, reason
        case balanceUsd = "balance_usd"
        case byokProviders = "byok_providers"
    }

    /// Whether a Cloud row served by `provider` is locked. An absent
    /// entitlement (older backend) means not locked (D10). A row whose
    /// provider is not known yet stays locked while the account is not allowed.
    static func isLocked(_ entitlement: CloudModelsEntitlement?, provider: String?) -> Bool {
        guard let entitlement, !entitlement.allowed else { return false }
        if let provider, entitlement.byokProviders.contains(provider) { return false }
        return true
    }
}

/// `open_models` on the same two routes (CONTRACT-open-tier-2026-11-26 §3).
/// Absent = a backend from before Allternit Open: open rows stay as today.
struct OpenModelsEntitlement: Decodable, Equatable, Sendable {
    var allowed: Bool = false
    /// `terms_required`, `plan_required`, `allowance_used`,
    /// `bought_credits_required`, or nil when allowed.
    var reason: String? = nil
    var termsAccepted: Bool = false
    var plan: String? = nil
    var planAllowanceUsd: Double = 0
    var usedUsd: Double = 0
    var planRemainingUsd: Double = 0
    var boughtBalanceUsd: Double = 0
    /// RFC 3339; nil without a plan.
    var periodEnd: String? = nil
    var research: Bool = false

    init(allowed: Bool = false, reason: String? = nil, termsAccepted: Bool = false, plan: String? = nil,
         planAllowanceUsd: Double = 0, usedUsd: Double = 0, planRemainingUsd: Double = 0,
         boughtBalanceUsd: Double = 0, periodEnd: String? = nil, research: Bool = false) {
        self.allowed = allowed; self.reason = reason; self.termsAccepted = termsAccepted; self.plan = plan
        self.planAllowanceUsd = planAllowanceUsd; self.usedUsd = usedUsd; self.planRemainingUsd = planRemainingUsd
        self.boughtBalanceUsd = boughtBalanceUsd; self.periodEnd = periodEnd; self.research = research
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        allowed = try c.decodeIfPresent(Bool.self, forKey: .allowed) ?? false
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        termsAccepted = try c.decodeIfPresent(Bool.self, forKey: .termsAccepted) ?? false
        plan = try c.decodeIfPresent(String.self, forKey: .plan)
        planAllowanceUsd = try c.decodeIfPresent(Double.self, forKey: .planAllowanceUsd) ?? 0
        usedUsd = try c.decodeIfPresent(Double.self, forKey: .usedUsd) ?? 0
        planRemainingUsd = try c.decodeIfPresent(Double.self, forKey: .planRemainingUsd) ?? 0
        boughtBalanceUsd = try c.decodeIfPresent(Double.self, forKey: .boughtBalanceUsd) ?? 0
        periodEnd = try c.decodeIfPresent(String.self, forKey: .periodEnd)
        research = try c.decodeIfPresent(Bool.self, forKey: .research) ?? false
    }

    enum CodingKeys: String, CodingKey {
        case allowed, reason, plan, research
        case termsAccepted = "terms_accepted"
        case planAllowanceUsd = "plan_allowance_usd"
        case usedUsd = "used_usd"
        case planRemainingUsd = "plan_remaining_usd"
        case boughtBalanceUsd = "bought_balance_usd"
        case periodEnd = "period_end"
    }
}

/// `GET /api/v1/billing/credits` (cloud-api billing_credits.rs, snake_case).
struct BillingCredits: Decodable, Equatable, Sendable {
    let balanceUsd: Double
    let monthToDateUsageUsd: Double
    /// Absent on a backend from before credits were required (D10).
    var cloudModels: CloudModelsEntitlement? = nil
    /// Absent before Allternit Open (contract §3).
    var openModels: OpenModelsEntitlement? = nil

    enum CodingKeys: String, CodingKey {
        case balanceUsd = "balance_usd"
        case monthToDateUsageUsd = "month_to_date_usage_usd"
        case cloudModels = "cloud_models"
        case openModels = "open_models"
    }
}

/// `GET /api/v1/billing/subscription` (cloud-api billing_subscriptions.rs).
/// `status` is "none" with plan "free" when there's no paid plan.
struct BillingSubscription: Decodable, Equatable, Sendable {
    let planId: String
    let label: String
    let planTier: String
    let status: String
    /// When the plan renews (RFC 3339), once Stripe has reported it.
    var renewsAt: String? = nil
    /// Who bills the plan: `stripe`, `apple`, `google`, or nil on Free and on
    /// servers from before store billing.
    var billingProvider: String? = nil
    /// Where to change or cancel it (App Store / Play subscriptions, or the
    /// web billing page).
    var manageUrl: String? = nil
    /// The account has two open plans (e.g. web and App Store): "Cancel one".
    var conflict: Bool = false
    /// A cancel is pending: the plan ends at `renewsAt` instead of renewing.
    /// The server knows this for plans billed on the web only.
    var cancelAtPeriodEnd: Bool = false

    enum CodingKeys: String, CodingKey {
        case planId = "plan_id"
        case label
        case planTier = "plan_tier"
        case status
        case renewsAt = "renews_at"
        case billingProvider = "billing_provider"
        case manageUrl = "manage_url"
        case conflict
        case cancelAtPeriodEnd = "cancel_at_period_end"
    }

    init(planId: String, label: String, planTier: String, status: String, renewsAt: String? = nil,
         billingProvider: String? = nil, manageUrl: String? = nil, conflict: Bool = false,
         cancelAtPeriodEnd: Bool = false) {
        self.planId = planId
        self.label = label
        self.planTier = planTier
        self.status = status
        self.renewsAt = renewsAt
        self.billingProvider = billingProvider
        self.manageUrl = manageUrl
        self.conflict = conflict
        self.cancelAtPeriodEnd = cancelAtPeriodEnd
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        planId = try c.decode(String.self, forKey: .planId)
        label = try c.decode(String.self, forKey: .label)
        planTier = try c.decode(String.self, forKey: .planTier)
        status = try c.decode(String.self, forKey: .status)
        renewsAt = try c.decodeIfPresent(String.self, forKey: .renewsAt)
        billingProvider = try c.decodeIfPresent(String.self, forKey: .billingProvider)
        manageUrl = try c.decodeIfPresent(String.self, forKey: .manageUrl)
        conflict = try c.decodeIfPresent(Bool.self, forKey: .conflict) ?? false
        cancelAtPeriodEnd = try c.decodeIfPresent(Bool.self, forKey: .cancelAtPeriodEnd) ?? false
    }

    /// A paid plan that still bills (or is trying to).
    var isPaid: Bool {
        planId != "free" && ["active", "trialing", "past_due", "unpaid"].contains(status)
    }

    /// "Billed by Apple. Manage in App Store." for the plan card; nil on Free.
    var billedByLine: String? {
        guard isPaid else { return nil }
        switch billingProvider {
        case "apple": return "Billed by Apple. Manage it in App Store subscriptions."
        case "google": return "Billed by Google Play. Manage it in Play Store subscriptions."
        case "stripe": return "Billed on the web."
        default: return nil
        }
    }
}

/// The account's plan, credits and cloud hours for Settings (the PWA's
/// useAllternitPlan + PlanUsageBars). Real sources only: each field stays nil
/// when its route fails (self-hosted, signed out, offline) and the UI omits
/// it instead of showing placeholder numbers. `/me/usage` stays in UsageStore.
@MainActor
final class AccountPlanStore: ObservableObject {
    static let shared = AccountPlanStore()

    @Published private(set) var entitlement: HostedEntitlement? = nil
    @Published private(set) var credits: BillingCredits? = nil
    @Published private(set) var subscription: BillingSubscription? = nil
    @Published private(set) var isLoading = false
    /// Set when every source failed, so the UI can say why.
    @Published private(set) var lastError: String? = nil

    private var loadTask: Task<Void, Never>? = nil
    private var foregroundObserver: NSObjectProtocol? = nil

    private init() {
        // Credits bought on the web land while the app is in the background:
        // re-read them on return so a locked Cloud model unlocks.
        foregroundObserver = NotificationCenter.default.addObserver(
            forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main
        ) { _ in
            Task { @MainActor in
                let store = AccountPlanStore.shared
                guard store.entitlement != nil || store.credits != nil || store.subscription != nil else { return }
                store.load(force: true)
            }
        }
    }

    /// Allternit Cloud entitlement; nil when unknown (not locked, D10).
    var cloudModels: CloudModelsEntitlement? { credits?.cloudModels }
    var openModels: OpenModelsEntitlement? { credits?.openModels }

    /// Plan display name: the subscription's label, else the entitlement's.
    var planName: String? {
        if let subscription, subscription.planId != "free" { return subscription.label }
        return entitlement?.planDisplayName ?? subscription?.label
    }

    /// Cloud computer hours used this month, 0…1; nil when the plan has none.
    var cloudHoursFraction: Double? {
        guard let entitlement, entitlement.maxHoursMonthly > 0 else { return nil }
        let used = Double(entitlement.usedSecondsMonthly) / 3600
        return used / Double(entitlement.maxHoursMonthly)
    }

    var cloudHoursDetail: String? {
        guard let entitlement, entitlement.maxHoursMonthly > 0 else { return nil }
        let used = Double(entitlement.usedSecondsMonthly) / 3600
        return String(format: "%.1f of %d h", used, entitlement.maxHoursMonthly)
    }

    /// "Choose a plan" target: the backend's upgradeUrl, else allternit.com/pricing.
    var upgradeURL: URL {
        if let raw = entitlement?.upgradeUrl, !raw.isEmpty, let url = URL(string: raw) { return url }
        return StorefrontGate.upgradeURL
    }

    /// First day of next month, for "Resets Nov 1".
    static var monthlyResetLabel: String {
        let calendar = Calendar.current
        let now = Date()
        let start = calendar.date(from: calendar.dateComponents([.year, .month], from: now)) ?? now
        let next = calendar.date(byAdding: .month, value: 1, to: start) ?? now
        let formatter = DateFormatter()
        formatter.dateFormat = "MMM d"
        return formatter.string(from: next)
    }

    #if DEBUG
    private var isFixture = false
    /// Debug gallery fixtures; network loads stop replacing them.
    func setFixture(credits: BillingCredits) {
        isFixture = true
        self.credits = credits
    }
    #endif

    func load(force: Bool = false) {
        #if DEBUG
        if isFixture { return }
        #endif
        guard loadTask == nil else { return }
        if !force, entitlement != nil || credits != nil || subscription != nil { return }
        isLoading = true
        RenewalsWidgetWriter.noteRead()
        loadTask = Task { [weak self] in
            async let e: HostedEntitlement? = Self.fetch("hosted-runtimes/entitlement")
            async let c: BillingCredits? = Self.fetch("billing/credits")
            async let s: BillingSubscription? = Self.fetch("billing/subscription")
            let (entitlement, credits, subscription) = await (e, c, s)
            // `reset()` cancelled this load: the answer belongs to the account that left.
            guard let self, !Task.isCancelled else { return }
            self.entitlement = entitlement
            self.credits = credits
            self.subscription = subscription
            self.lastError = (entitlement == nil && credits == nil && subscription == nil)
                ? "Plan details aren't available right now."
                : nil
            self.isLoading = false
            self.loadTask = nil
            CloudCreditsGate.entitlementChanged(credits?.cloudModels)
            // A failed read keeps the widget's last real date.
            if let subscription { RenewalsWidgetWriter.write(subscription) }
        }
    }

    /// One source; nil on any failure (the UI omits what's missing).
    private nonisolated static func fetch<T: Decodable & Sendable>(_ path: String) async -> T? {
        try? await APIClient.shared.get(path: path)
    }

    /// Drop everything (sign-out, account switch, delete).
    func reset() {
        loadTask?.cancel()
        loadTask = nil
        entitlement = nil
        credits = nil
        subscription = nil
        lastError = nil
        isLoading = false
        RenewalsWidgetWriter.clear()
    }
}

/// App side of the Renewals widget: the account's plan, in the App Group.
@MainActor
enum RenewalsWidgetWriter {
    /// When the plan was last asked for, by this widget or by Settings.
    private static var lastRead: Date?
    /// Goes up when an account leaves, so an answer on its way is thrown away.
    private static var generation = 0

    /// Reads the plan when the app comes to the front, only while the widget is on the Home Screen.
    /// The server asks Stripe on every read: at most one per 5 minutes, or 30 seconds while there is no plan yet.
    static func refresh() async {
        if SampleWorkspace.isEnabled { return }
        let gap: TimeInterval = AppGroupStore.renewals == nil ? 30 : 5 * 60
        if let lastRead, Date().timeIntervalSince(lastRead) < gap { return }
        let started = generation
        guard await isPlaced(), started == generation else { return }
        noteRead()
        // A failed read keeps the last real plan; it never turns into Free.
        guard let plan: BillingSubscription = try? await APIClient.shared.get(path: "billing/subscription"),
              started == generation else { return }
        write(plan)
    }

    static func noteRead() { lastRead = Date() }

    static func write(_ plan: BillingSubscription) {
        if SampleWorkspace.isEnabled { return }
        store(RenewalsSnapshot(items: [item(plan)]))
    }

    /// Sign-out and account switch: the plan and its date leave the Home Screen.
    static func clear() {
        generation += 1
        lastRead = nil
        store(nil)
    }

    private static func store(_ snapshot: RenewalsSnapshot?) {
        guard AppGroupStore.renewals != snapshot else { return }
        AppGroupStore.renewals = snapshot
        WidgetCenter.shared.reloadTimelines(ofKind: RenewalsSnapshot.widgetKind)
    }

    private static func isPlaced() async -> Bool {
        await withCheckedContinuation { done in
            WidgetCenter.shared.getCurrentConfigurations { result in
                done.resume(returning: (try? result.get())?.contains { $0.kind == RenewalsSnapshot.widgetKind } ?? false)
            }
        }
    }

    static func item(_ plan: BillingSubscription) -> RenewalsSnapshot.Item {
        guard plan.isPaid else {
            return .init(id: "allternit", name: "Free", on: nil, state: .free, source: "allternit")
        }
        let state: RenewalsSnapshot.State = switch plan.status {
        case "unpaid": .unpaid
        case "past_due": .pastDue
        case _ where plan.cancelAtPeriodEnd: .ends
        case "trialing": .trial
        // App Store and Google Play plans always arrive as "not cancelled": the server knows a
        // pending cancel only for Stripe, so only a Stripe plan may say it renews.
        default: plan.billingProvider == "stripe" ? .renews : .paid
        }
        return .init(id: "allternit", name: plan.label, on: plan.renewsAt.flatMap(ArtifactV2Dates.parse),
                     state: state, source: plan.billingProvider ?? "allternit")
    }
}
