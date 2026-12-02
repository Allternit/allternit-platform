import SwiftUI

/// One usage meter row (the PWA's PlanUsageBars `UsageBar`): label, detail
/// and percent on top, a thin bar under it. Red at/over 100%.
struct PlanUsageBar: View {
    let label: String
    let detail: String
    /// 0…1+ (clamped for the bar, shown rounded).
    let fraction: Double
    var footnote: String? = nil

    private var percent: Int { Int((max(0, fraction) * 100).rounded()) }
    private var tone: Color {
        if fraction >= 1 { return Theme.statusError }
        if fraction >= 0.8 { return Theme.statusWarning }
        return Color("TextPrimary")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(label)
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                Spacer(minLength: 8)
                Text(detail)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                Text("\(percent)%")
                    .font(.caption.weight(.semibold))
                    .foregroundColor(fraction >= 1 ? Theme.statusError : Color("TextPrimary"))
                    .monospacedDigit()
            }
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color("BgSecondary"))
                    Capsule()
                        .fill(tone)
                        .frame(width: proxy.size.width * min(max(fraction, 0), 1))
                }
            }
            .frame(height: 6)
            .accessibilityElement()
            .accessibilityLabel(label)
            .accessibilityValue("\(percent) percent used")
            if let footnote {
                Text(footnote)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        .padding(.vertical, 4)
    }
}

/// Plan + usage + credits rows for a Settings List section. Real sources
/// only; a row whose source failed is left out. Used by Settings → Usage and
/// Settings → Billing.
struct PlanUsageRows: View {
    @ObservedObject private var plan = AccountPlanStore.shared
    @ObservedObject private var usage = UsageStore.shared

    var body: some View {
        // Allternit Cloud reports its monthly allowance only (no weekly
        // window): same window, title and reset line as Settings → Usage.
        if let window = cloudUsageWindows(usage.snapshot).first {
            PlanUsageBar(
                label: usageWindowTitle(window),
                detail: "",
                fraction: window.usedRatio,
                footnote: usageResetsText(window.resetDate)
            )
        }
        if let fraction = plan.cloudHoursFraction, let detail = plan.cloudHoursDetail {
            PlanUsageBar(
                label: "Cloud computer · this month",
                detail: detail,
                fraction: fraction,
                footnote: "Resets \(AccountPlanStore.monthlyResetLabel)"
            )
        }
        if let credits = plan.credits {
            HStack {
                Text("Credits")
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                Spacer()
                Text(String(format: "$%.2f balance · $%.2f used this month", credits.balanceUsd, credits.monthToDateUsageUsd))
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .multilineTextAlignment(.trailing)
            }
        } else if let snapshot = usage.snapshot, let credits = snapshot.credits {
            HStack {
                Text("Credits")
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                Spacer()
                Text(String(format: "%g", credits))
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        if usage.percentUsed == nil, plan.cloudHoursFraction == nil, plan.credits == nil {
            if plan.isLoading || usage.isLoading {
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Loading usage…")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                }
            } else {
                FriendlyInlineStateView(
                    style: .empty,
                    icon: "gauge.with.dots.needle.33percent",
                    title: "No usage to show",
                    message: {
                        if case .unavailable(let message) = usage.availability {
                            return FriendlyErrorMessage.from(message)
                        }
                        return plan.lastError ?? "Usage isn't metered for this account."
                    }()
                )
            }
        }
    }
}

// MARK: - Settings → Usage (phone calm I15, mirrors web PlanUsageBars, ai #1161)

/// One usage bar (web `UsageWindowBar`): title, "N% used", a bar that grows
/// once, and the reset line. Neutral fill, amber from the heads-up threshold,
/// red from the wrap-up one (`UsageThresholds`). Reduced motion shows the bar
/// at its width.
struct UsageWindowBar: View {
    let label: String
    /// 0…1 (clamped).
    let fraction: Double
    var reset: String? = nil
    var compact = false

    @ReducedMotion private var reduced
    @State private var grown = false

    private var clamped: Double { min(1, max(0, fraction)) }
    private var percent: Int { Int((clamped * 100).rounded()) }
    private var tone: Color {
        switch usageLevel(clamped) {
        case .reached: return Theme.statusError
        case .approaching: return Theme.statusWarning
        case .ok: return Color("TextPrimary")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? 5 : 7) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(label)
                    .font(.system(size: compact ? 12 : 14))
                    .foregroundColor(Color(compact ? "TextSecondary" : "TextPrimary"))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text("\(percent)% used")
                    .font(.system(size: compact ? 12 : 13))
                    .foregroundColor(Color("TextSecondary"))
                    .monospacedDigit()
            }
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color("FillNeutral"))
                    Capsule()
                        .fill(tone)
                        .frame(width: proxy.size.width * clamped)
                        .scaleEffect(x: grown || reduced ? 1 : 0.001, anchor: .leading)
                }
            }
            .frame(height: compact ? 4 : 6)
            if let reset {
                Text(reset)
                    .font(.system(size: compact ? 11 : 12))
                    .foregroundColor(Color("TextTertiary"))
            }
        }
        .padding(.vertical, compact ? 4 : 8)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(reset.map { "\(percent)% used. \($0)" } ?? "\(percent)% used")
        .onAppear {
            guard !grown, !reduced else { return }
            withAnimation(.timingCurve(0.22, 1, 0.36, 1, duration: 0.6)) { grown = true }
        }
    }
}

/// A window with no limit (`limit_usd` null): title, spend, reset line, no
/// bar.
struct UsageSpendRow: View {
    let label: String
    let usedUsd: Double
    var reset: String? = nil

    private var spent: String { String(format: "$%.2f used", usedUsd) }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(label)
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(spent)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .monospacedDigit()
            }
            if let reset {
                Text(reset)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
            }
        }
        .padding(.vertical, 8)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(reset.map { "\(spent). \($0)" } ?? spent)
    }
}

/// A Usage page card: white (graphite in dark) with a hairline, like the
/// web phone layout's plan and credits cards. Never tan.
struct UsageCard<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(EdgeInsets(top: 8, leading: 14, bottom: 8, trailing: 14))
            .background(Color("BgPrimary"), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }
}

/// A section label with an optional muted detail ("Allternit Cloud  Plus").
struct UsageSectionLabel: View {
    let title: String
    var detail: String? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title)
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            if let detail {
                Text(detail)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(EdgeInsets(top: 18, leading: 4, bottom: 8, trailing: 4))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// One calm line for an empty or failed section (no status numbers).
struct UsageNote: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 13))
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 8)
    }
}

/// Settings → Usage (Claude polish i3, web frame `M1-usage-phone`, plan
/// decision 5): Allternit usage first (the pace line, the 5-hour / 7-day /
/// month rows, cloud computer hours, credits), then Connected accounts as
/// before (the Cloud card, then every subscription or key account that
/// reports limits), then the real thresholds. Sources:
/// - Windows and pace: `GET /api/v1/me/usage` `windows` / `pace`
///   (cloud-api #3101, snake_case). A window with `limit_usd` null shows its
///   spend with no bar. The pace line shows only when `pace.runs_out_at`
///   exists. An older server without `windows` falls back to the monthly
///   window from `UsageStore` (`cloudUsageWindows`).
/// - Cloud computer hours: `GET /api/v1/hosted-runtimes/entitlement`.
/// - Connected accounts: `GET /api/v1/providers/:id/quota` (`ProviderQuotaStore`).
/// - Credits: `GET /api/v1/billing/credits` (`AccountPlanStore`).
/// - Buy credits: `StorePurchaseSheet(focus: .pack)` where the App Store
///   sells packs, else hidden. No link out to pay (App Store 3.1.1).
/// Calm states: placeholder bars while loading, one plain line when there is
/// nothing; a compute-gate refusal on a read is an empty state, not an error.
struct UsagePageView: View {
    @ObservedObject private var usage = UsageStore.shared
    @ObservedObject private var plan = AccountPlanStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @StateObject private var hybrid = UsageHybridModel()
    private var limits: CloudUsageLimits? { hybrid.limits }

    var body: some View {
        PhoneSettingsPage(title: "Usage") {
            UsageSectionLabel(title: "Your usage", detail: auth.isSignedIn ? plan.planName ?? usage.planLabel : nil)
            if auth.isSignedIn, let line = usagePaceLine(limits) {
                Text(line)
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(EdgeInsets(top: 2, leading: 4, bottom: 10, trailing: 4))
                    .accessibilityAddTraits(.isHeader)
            }
            // C-H: the C1 card (credits, meters, breakdown, telemetry); tap for the rings.
            UsageHybridCard(model: hybrid)

            // Kept and visible (plan decision 5).
            UsageSectionLabel(title: "Connected accounts")
            AccountUsageCardsView()

        }
        .refreshable { await reload(force: true) }
        .task { await reload(force: true) }
    }

    private func reload(force: Bool) async {
        await hybrid.load()
        if force { ProviderQuotaStore.shared.refreshAll() }
        StorefrontGate.shared.refresh()
        // Sets which items the App Store sells here (Buy credits route).
        await StorePurchaseManager.shared.loadCatalog()
    }
}
