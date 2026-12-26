import SwiftUI

// C-H hybrid (design hybrids 2026-12-01): the C1 "meters first" card is the
// Usage page and the Code mode usage sheet; tapping the card (or Details)
// opens the C2 rings detail as a sheet. Real fields only:
//   GET /api/v1/me/usage            windows[] + pace (CloudUsageLimits)
//   GET /api/v1/me/usage/report     rows[] {group, requests, prompt_tokens,
//                                   completion_tokens, cost_usd}, group_by =
//                                   model | client | day
//   GET /api/v1/billing/credits     AccountPlanStore.credits
// Telemetry (per window `runs` and `avgLatencyMs` on /me/usage) renders only
// where present; nothing is faked.

// MARK: - Report model

struct UsageReportRow: Decodable, Equatable, Identifiable {
    let group: String
    let requests: Int
    let promptTokens: Int
    let completionTokens: Int
    let costUsd: Double
    var id: String { group }

    enum CodingKeys: String, CodingKey {
        case group, requests
        case promptTokens = "prompt_tokens"
        case completionTokens = "completion_tokens"
        case costUsd = "cost_usd"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        group = ((try? c.decodeIfPresent(String.self, forKey: .group)) ?? nil) ?? "unknown"
        requests = (try? c.decode(Int.self, forKey: .requests)) ?? 0
        promptTokens = (try? c.decode(Int.self, forKey: .promptTokens)) ?? 0
        completionTokens = (try? c.decode(Int.self, forKey: .completionTokens)) ?? 0
        costUsd = (try? c.decode(Double.self, forKey: .costUsd)) ?? 0
    }

    init(group: String, requests: Int, promptTokens: Int, completionTokens: Int, costUsd: Double) {
        self.group = group; self.requests = requests; self.promptTokens = promptTokens
        self.completionTokens = completionTokens; self.costUsd = costUsd
    }

    /// "anthropic/claude-sonnet-5.5" shows as "claude-sonnet-5.5".
    var shortName: String { group.split(separator: "/").last.map(String.init) ?? group }
}

struct UsageReportReply: Decodable {
    let rows: [UsageReportRow]

    enum CodingKeys: String, CodingKey { case rows }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        rows = (try? c.decode([UsageReportRow].self, forKey: .rows)) ?? []
    }
}

/// Per-window telemetry text; nil when the window carries neither field.
func usageLatencyText(_ ms: Double) -> String {
    ms >= 1000 ? String(format: "%.1f s", ms / 1000) : "\(Int(ms.rounded())) ms"
}

func usageCount(_ n: Int) -> String {
    let f = NumberFormatter()
    f.numberStyle = .decimal
    return f.string(from: NSNumber(value: n)) ?? "\(n)"
}

func usageUsd(_ value: Double) -> String { String(format: "$%.2f", value) }

func usageTokens(_ n: Int) -> String {
    n >= 1_000_000 ? String(format: "%.2fM", Double(n) / 1_000_000) : "\(Int((Double(n) / 1000).rounded()))k"
}

/// Last seven UTC days ending today, oldest first, zero-filled. Pure.
func usageLastSevenDays(_ rows: [UsageReportRow], now: Date = Date()) -> [(day: String, cost: Double)] {
    var cal = Calendar(identifier: .gregorian)
    cal.timeZone = TimeZone(identifier: "UTC")!
    let f = DateFormatter()
    f.calendar = cal; f.timeZone = cal.timeZone; f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd"
    var byDay: [String: Double] = [:]
    for r in rows { byDay[String(r.group.prefix(10)), default: 0] += r.costUsd }
    return (0..<7).reversed().map { back in
        let d = cal.date(byAdding: .day, value: -back, to: now) ?? now
        let key = f.string(from: d)
        return (key, byDay[key] ?? 0)
    }
}

// MARK: - Model

@MainActor
final class UsageHybridModel: ObservableObject {
    @Published var limits: CloudUsageLimits?
    @Published var models: [UsageReportRow] = []
    @Published var clients: [UsageReportRow] = []
    @Published var days: [UsageReportRow] = []
    @Published var didLoad = false

    var windows: [CloudUsageWindow] { sortCloudWindows(limits?.windows ?? []) }

    func load() async {
        UsageStore.shared.fetchUsageIfNeeded(force: true)
        if AuthManager.shared.isSignedIn {
            AccountPlanStore.shared.load(force: true)
            if let fetched: CloudUsageLimits = try? await APIClient.shared.get(path: "me/usage") { limits = fetched }
            async let m: UsageReportReply? = try? await APIClient.shared.get(path: "me/usage/report?group_by=model")
            async let c: UsageReportReply? = try? await APIClient.shared.get(path: "me/usage/report?group_by=client")
            async let d: UsageReportReply? = try? await APIClient.shared.get(path: "me/usage/report?group_by=day")
            let (mr, cr, dr) = await (m, c, d)
            models = (mr?.rows ?? []).sorted { $0.costUsd > $1.costUsd }
            clients = (cr?.rows ?? []).sorted { $0.costUsd > $1.costUsd }
            days = dr?.rows ?? []
        } else {
            limits = nil; models = []; clients = []; days = []
        }
        didLoad = true
    }
}

// MARK: - Pieces

/// Meter with ticks at 80% and 95%; grows once, amber at 80%, red at 95%.
struct UsageTickMeter: View {
    let fraction: Double
    var thin = false
    @ReducedMotion private var reduced
    @State private var grown = false

    private var clamped: Double { min(1, max(0, fraction)) }

    static func tone(_ r: Double) -> Color {
        r >= UsageThresholds.landAt ? Theme.statusError : r >= UsageThresholds.warnAt ? Theme.statusWarning : Color("TextPrimary")
    }

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(Color("FillNeutral"))
                Capsule().fill(Self.tone(clamped))
                    .frame(width: proxy.size.width * clamped)
                    .scaleEffect(x: grown || reduced ? 1 : 0.001, anchor: .leading)
                ForEach([UsageThresholds.warnAt, UsageThresholds.landAt], id: \.self) { p in
                    Rectangle().fill(Color("BorderSubtle"))
                        .frame(width: 1, height: (thin ? 6 : 8) + 4)
                        .offset(x: proxy.size.width * p)
                }
            }
        }
        .frame(height: thin ? 6 : 8)
        .accessibilityHidden(true)
        .onAppear {
            guard !grown, !reduced else { return }
            withAnimation(.timingCurve(0.16, 1, 0.3, 1, duration: 0.9).delay(0.15)) { grown = true }
        }
    }
}

/// 7-day spend line; draws left to right once.
struct UsageSparkline: View {
    let values: [Double]
    var height: CGFloat = 36
    @ReducedMotion private var reduced
    @State private var drawn = false

    var body: some View {
        GeometryReader { proxy in
            let maxV = max(values.max() ?? 0, 0.0001)
            let w = proxy.size.width, h = proxy.size.height
            Path { p in
                for (i, v) in values.enumerated() {
                    let pt = CGPoint(x: values.count > 1 ? w * CGFloat(i) / CGFloat(values.count - 1) : 0,
                                     y: h - 4 - CGFloat(v / maxV) * (h - 8))
                    if i == 0 { p.move(to: pt) } else { p.addLine(to: pt) }
                }
            }
            .trim(from: 0, to: drawn || reduced ? 1 : 0)
            .stroke(Color("TextPrimary"), style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
        }
        .frame(height: height)
        .accessibilityLabel("Spend over the last 7 days")
        .accessibilityValue(usageUsd(values.reduce(0, +)))
        .onAppear {
            guard !drawn, !reduced else { return }
            withAnimation(.timingCurve(0.16, 1, 0.3, 1, duration: 1).delay(0.2)) { drawn = true }
        }
    }
}

/// Heads-up banner when the session window is at 80% or more.
struct UsageHeadsUp: View {
    let windows: [CloudUsageWindow]
    let limits: CloudUsageLimits?

    var body: some View {
        if let w = windows.first(where: { $0.id == "5h" }) ?? windows.first, let r = w.barFraction, r >= UsageThresholds.warnAt {
            let out = r >= UsageThresholds.landAt
            let tone = UsageTickMeter.tone(r)
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: "exclamationmark.triangle")
                    .font(.system(size: 14))
                    .foregroundColor(tone)
                    .padding(.top, 1)
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(Int((r * 100).rounded()))% of this \(w.id == "5h" ? "session" : "window")'s limit used")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                    Text(out ? "Tasks wrap up now." : (usagePaceLine(limits) ?? (usageResetsText(w.resetDate) ?? "")))
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(12)
            .background(tone.opacity(0.10), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(tone.opacity(0.30), lineWidth: 1))
            .accessibilityElement(children: .combine)
        }
    }
}

/// Models | Runtimes breakdown (report group_by = model | client).
struct UsageBreakdownCard: View {
    @ObservedObject var model: UsageHybridModel
    @State private var tab = 0

    private var rows: [UsageReportRow] { tab == 0 ? model.models : model.clients }

    var body: some View {
        let total = max(rows.reduce(0) { $0 + $1.costUsd }, 0.0001)
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Last 30 days")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(Color("TextTertiary"))
                Spacer()
                Picker("Breakdown", selection: $tab) {
                    Text("Models").tag(0)
                    Text("Runtimes").tag(1)
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 190)
            }
            if rows.isEmpty {
                UsageNote(text: model.didLoad ? "Nothing to break down yet." : "Loading…")
            }
            ForEach(Array(rows.prefix(6).enumerated()), id: \.element.id) { i, r in
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(r.shortName).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                        Spacer(minLength: 8)
                        Text(usageUsd(r.costUsd)).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary")).monospacedDigit()
                    }
                    Text("\(usageCount(r.requests)) requests · \(usageTokens(r.promptTokens)) in · \(usageTokens(r.completionTokens)) out")
                        .font(.system(size: 11.5))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                    GeometryReader { proxy in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Color("FillNeutral"))
                            Capsule().fill(Color("TextSecondary")).frame(width: proxy.size.width * CGFloat(r.costUsd / total))
                        }
                    }
                    .frame(height: 4)
                }
                .padding(.top, i == 0 ? 0 : 6)
                .accessibilityElement(children: .combine)
            }
            if tab == 1 {
                Label("Subscriptions (Claude Code, Codex) keep their own limits in Connections.", systemImage: "person.badge.key")
                    .font(.system(size: 11.5))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
        }
        .padding(.vertical, 8)
    }
}

/// Telemetry tiles per window: Runs and Avg latency, only where present.
struct UsageTelemetryGrid: View {
    let windows: [CloudUsageWindow]
    static func shown(_ windows: [CloudUsageWindow]) -> [CloudUsageWindow] {
        windows.filter { $0.runs != nil || $0.avgLatencyMs != nil }
    }
    var body: some View {
        let rows = Self.shown(windows)
        if !rows.isEmpty {
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                ForEach(rows) { w in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(cloudWindowTitle(w)).font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                        if let runs = w.runs {
                            HStack { Text("Runs"); Spacer(); Text(usageCount(runs)).fontWeight(.semibold).monospacedDigit() }
                        }
                        if let ms = w.avgLatencyMs {
                            HStack { Text("Avg latency"); Spacer(); Text(usageLatencyText(ms)).fontWeight(.semibold).monospacedDigit() }
                        }
                    }
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextPrimary"))
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .accessibilityElement(children: .combine)
                }
            }
            .padding(.vertical, 8)
        }
    }
}

// MARK: - C1 card

/// The C1 card: credits + 7-day line, the limit meters (80/95 ticks, reset
/// times, the thresholds line), the breakdown, tokens, cost, telemetry. Tap
/// the card or Details for the C2 rings sheet.
struct UsageHybridCard: View {
    @ObservedObject var model: UsageHybridModel
    @ObservedObject private var plan = AccountPlanStore.shared
    @ObservedObject private var usage = UsageStore.shared
    @ObservedObject private var storefront = StorefrontGate.shared
    @ObservedObject private var auth = AuthManager.shared
    @State private var showsDetails = false
    @State private var showsStore = false

    private var buyRoute: BuyCreditsRoute {
        BuyCreditsRoute.resolve(storeSellsPacks: storefront.showsStoreButtons(for: .pack), allowsPurchaseLinks: false)
    }
    private var weekValues: [Double] { usageLastSevenDays(model.days).map(\.cost) }
    private var hoursFraction: Double? { plan.cloudHoursFraction }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !auth.isSignedIn {
                UsageCard { UsageNote(text: "Sign in to see your plan usage.") }
            } else {
                RecordedYearButton()
                HStack {
                    Spacer()
                    Button { open() } label: {
                        HStack(spacing: 4) { Text("Details"); Image(systemName: "arrow.right").font(.system(size: 10, weight: .semibold)) }
                            .font(.system(size: 12, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12)
                            .frame(minHeight: 32)
                            .background(Color("FillNeutral"), in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Usage details")
                }
                .padding(.horizontal, 4)

                Group {
                    UsageHeadsUp(windows: model.windows, limits: model.limits)
                    UsageCard { creditsBlock }
                    UsageCard { metersBlock }
                    UsageCard { UsageBreakdownCard(model: model) }
                    if !UsageTelemetryGrid.shown(model.windows).isEmpty {
                        UsageCard {
                            Text("Telemetry").font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextTertiary")).padding(.top, 6)
                            UsageTelemetryGrid(windows: model.windows)
                        }
                    }
                }
                .contentShape(Rectangle())
                .onTapGesture { open() }
                .accessibilityAction(named: "Open usage details") { open() }
            }
        }
        .sheet(isPresented: $showsDetails) { UsageRingsSheet(model: model) }
        .sheet(isPresented: $showsStore) { StorePurchaseSheet(focus: .pack) }
    }

    private func open() { Haptics.light(); showsDetails = true }

    @ViewBuilder
    private var creditsBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Credits left").font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
                    if let c = plan.credits {
                        Text(usageUsd(c.balanceUsd)).font(.system(size: 28, weight: .semibold)).foregroundColor(Color("TextPrimary")).monospacedDigit()
                        Text("\(usageUsd(c.monthToDateUsageUsd)) used this month").font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    } else if let b = usage.snapshot?.credits {
                        Text(usageUsd(b)).font(.system(size: 28, weight: .semibold)).foregroundColor(Color("TextPrimary")).monospacedDigit()
                    } else if plan.isLoading {
                        Text("$00.00").font(.system(size: 28, weight: .semibold)).redacted(reason: .placeholder)
                    } else {
                        UsageNote(text: plan.lastError == nil ? "No credit balance yet." : "Couldn't load your credits.")
                    }
                }
                Spacer(minLength: 8)
                if buyRoute != .hidden {
                    Button {
                        Haptics.light()
                        if buyRoute == .storeSheet { showsStore = true }
                    } label: {
                        Label("Add credits", systemImage: "plus").frame(minHeight: 44)
                    }
                    .buttonStyle(SettingsQuietButtonStyle())
                }
            }
            if model.days.count > 0 {
                VStack(spacing: 4) {
                    HStack {
                        Text("Last 7 days").font(.system(size: 11)).foregroundColor(Color("TextTertiary"))
                        Spacer()
                        Text(usageUsd(weekValues.reduce(0, +))).font(.system(size: 11)).foregroundColor(Color("TextTertiary")).monospacedDigit()
                    }
                    UsageSparkline(values: weekValues)
                }
            }
        }
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private var metersBlock: some View {
        VStack(alignment: .leading, spacing: 16) {
            if model.windows.isEmpty && hoursFraction == nil {
                if model.didLoad {
                    UsageNote(text: "No plan limits to show. Allternit Cloud reports them once your plan has an allowance.")
                } else {
                    UsageNote(text: "Loading usage…")
                }
            }
            ForEach(model.windows) { w in
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(cloudWindowTitle(w)).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        Spacer()
                        if let f = w.barFraction {
                            Text("\(Int((f * 100).rounded()))%").font(.system(size: 13)).foregroundColor(UsageTickMeter.tone(f)).monospacedDigit()
                        }
                    }
                    if let f = w.barFraction, let limit = w.limitUsd {
                        UsageTickMeter(fraction: f)
                        HStack {
                            Text("\(usageUsd(w.usedUsd)) of \(usageUsd(limit))")
                            Spacer()
                            if let r = usageResetsText(w.resetDate) { Text(r) }
                        }
                        .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                    } else {
                        HStack {
                            Text("\(usageUsd(w.usedUsd)) used")
                            Spacer()
                            if let r = usageResetsText(w.resetDate) { Text(r) }
                        }
                        .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                    }
                }
                .accessibilityElement(children: .combine)
            }
            if let hours = hoursFraction, let entitlement = plan.entitlement {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("Cloud computer · this month").font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        Spacer()
                        Text("\(Int((min(1, hours) * 100).rounded()))%").font(.system(size: 13)).foregroundColor(UsageTickMeter.tone(hours)).monospacedDigit()
                    }
                    UsageTickMeter(fraction: hours)
                    Text([usageHoursText(usedSeconds: entitlement.usedSecondsMonthly, maxHours: entitlement.maxHoursMonthly),
                          usageResetsText(usageNextMonthStart())].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                }
                .accessibilityElement(children: .combine)
            }
            Text(UsageThresholds.footerText)
                .font(.system(size: 11.5))
                .foregroundColor(Color("TextTertiary"))
        }
        .padding(.vertical, 10)
    }
}

// MARK: - C2 rings detail

/// Three rings (session / week / month) around the balance, the spend split,
/// and the telemetry strip. Presented as a sheet.
struct UsageRingsSheet: View {
    @ObservedObject var model: UsageHybridModel
    @ObservedObject private var plan = AccountPlanStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var tab = 0

    private var rows: [UsageReportRow] { tab == 0 ? model.models : model.clients }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    UsageHeadsUp(windows: model.windows, limits: model.limits)
                    UsageCard {
                        VStack(spacing: 16) {
                            UsageRings(windows: model.windows, credits: plan.credits?.balanceUsd)
                                .frame(width: 180, height: 180)
                                .padding(.top, 10)
                            VStack(alignment: .leading, spacing: 10) {
                                ForEach(model.windows) { w in
                                    HStack(alignment: .top, spacing: 10) {
                                        Circle().fill(UsageTickMeter.tone(w.barFraction ?? 0)).frame(width: 10, height: 10).padding(.top, 4)
                                        VStack(alignment: .leading, spacing: 1) {
                                            HStack {
                                                Text(cloudWindowTitle(w)).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                                                Spacer()
                                                if let f = w.barFraction { Text("\(Int((f * 100).rounded()))%").font(.system(size: 13)).monospacedDigit().foregroundColor(Color("TextPrimary")) }
                                            }
                                            Text([w.limitUsd.map { "\(usageUsd(w.usedUsd)) of \(usageUsd($0))" } ?? "\(usageUsd(w.usedUsd)) used", usageResetsText(w.resetDate)].compactMap { $0 }.joined(separator: " · "))
                                                .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                                        }
                                    }
                                    .accessibilityElement(children: .combine)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.bottom, 10)
                        }
                    }
                    UsageCard {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                Text("Where it went · last 30 days").font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextTertiary"))
                                Spacer()
                                Picker("Breakdown", selection: $tab) { Text("Models").tag(0); Text("Runtimes").tag(1) }
                                    .pickerStyle(.segmented).frame(maxWidth: 170)
                            }
                            splitBar
                            ForEach(Array(rows.prefix(6).enumerated()), id: \.element.id) { i, r in
                                HStack(spacing: 8) {
                                    Circle().fill(Self.shade(i)).frame(width: 8, height: 8)
                                    Text(r.shortName).font(.system(size: 12.5)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                                    Spacer(minLength: 6)
                                    Text("\(usageTokens(r.promptTokens)) in · \(usageTokens(r.completionTokens)) out")
                                        .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary")).lineLimit(1)
                                    Text(usageUsd(r.costUsd)).font(.system(size: 12.5, weight: .medium)).foregroundColor(Color("TextPrimary")).monospacedDigit()
                                }
                                .accessibilityElement(children: .combine)
                            }
                            if model.days.count > 0 {
                                HStack(spacing: 12) {
                                    Text("7 days").font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                                    UsageSparkline(values: usageLastSevenDays(model.days).map(\.cost), height: 28)
                                }
                            }
                        }
                        .padding(.vertical, 10)
                    }
                    if !UsageTelemetryGrid.shown(model.windows).isEmpty {
                        UsageCard { UsageTelemetryGrid(windows: model.windows) }
                    }
                }
                .padding(16)
            }
            .background(Color("BgSecondary").ignoresSafeArea())
            .navigationTitle("Usage details")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
    }

    static func shade(_ i: Int) -> Color {
        [Color("TextPrimary"), Color("TextSecondary"), Color("TextTertiary")][min(i, 2)]
    }

    private var splitBar: some View {
        let total = max(rows.reduce(0) { $0 + $1.costUsd }, 0.0001)
        return GeometryReader { proxy in
            HStack(spacing: 2) {
                ForEach(Array(rows.prefix(3).enumerated()), id: \.element.id) { i, r in
                    Capsule().fill(Self.shade(i))
                        .frame(width: max(2, proxy.size.width * CGFloat(r.costUsd / total) - 2))
                }
                Spacer(minLength: 0)
            }
        }
        .frame(height: 12)
        .accessibilityHidden(true)
    }
}

/// Nested rings, outer = session, middle = week, inner = month; draw once.
struct UsageRings: View {
    let windows: [CloudUsageWindow]
    let credits: Double?
    @ReducedMotion private var reduced
    @State private var drawn = false

    var body: some View {
        let ordered = ["5h", "7d", "month"].compactMap { id in windows.first { $0.id == id } }
        ZStack {
            ForEach(Array(ordered.enumerated()), id: \.element.id) { i, w in
                let inset = CGFloat(i) * 24
                let f = w.barFraction ?? 0
                ZStack {
                    Circle().stroke(Color("FillNeutral"), lineWidth: 14)
                    Circle().trim(from: 0, to: drawn || reduced ? CGFloat(f) : 0)
                        .stroke(UsageTickMeter.tone(f), style: StrokeStyle(lineWidth: 14, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                        .animation(reduced ? nil : .timingCurve(0.16, 1, 0.3, 1, duration: 0.9).delay(0.15 + Double(i) * 0.12), value: drawn)
                }
                .padding(inset + 7)
            }
            if let credits {
                VStack(spacing: 0) {
                    Text(usageUsd(credits)).font(.system(size: 19, weight: .semibold)).monospacedDigit().foregroundColor(Color("TextPrimary"))
                    Text("credits left").font(.system(size: 10.5)).foregroundColor(Color("TextTertiary"))
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Usage rings")
        .accessibilityValue(ordered.map { "\(cloudWindowTitle($0)) \(Int((($0.barFraction ?? 0) * 100).rounded())) percent" }.joined(separator: ", "))
        .onAppear { drawn = true }
    }
}

/// The Code mode "Show usage" sheet body: the C1 card (no context bar control).
struct UsageHybridSheetContent: View {
    @StateObject private var model = UsageHybridModel()
    var body: some View {
        UsageHybridCard(model: model)
            .task { await model.load() }
    }
}

private struct RecordedYear: Decodable {
    struct Day: Decodable {
        let day: String
        let calls: Int
        let tokens: Int
    }
    let year: Int
    let user_id: String
    let organization_id: String
    let days: [Day]
}

private struct RecordedYearButton: View {
    @State private var presented = false
    var body: some View {
        Button("Year in review") { presented = true }
            .sheet(isPresented: $presented) { RecordedYearSheet() }
    }
}

private struct RecordedYearSheet: View {
    private static var current: Int {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(secondsFromGMT: 0)!
        return utc.component(.year, from: Date())
    }
    @Environment(\.dismiss) private var dismiss
    @State private var year = Self.current
    @State private var attempt = 0
    @State private var recorded: RecordedYear?
    @State private var error: String?

    var body: some View {
        NavigationStack {
            VStack {
                Picker("Review year", selection: $year) {
                    ForEach([Self.current, Self.current - 1], id: \.self) { n in Text(String(n)).tag(n) }
                }.pickerStyle(.segmented)
                Text("Your recorded activity in this workspace · UTC").font(.caption)
                if let recorded, recorded.year == year, let peak = recorded.days.max(by: { $0.calls < $1.calls }) {
                    let days = recorded.days
                    let slides = [
                        ("Goldie", "Year in review", String(year)),
                        ("Modem", "Active days", String(days.count)),
                        ("Rimraf", "Input + output tokens", days.reduce(0) { $0 + $1.tokens }.formatted()),
                        ("Spicy", "Busiest day", peak.day),
                        ("Yessir", "Recorded calls", days.reduce(0) { $0 + $1.calls }.formatted())
                    ]
                    TabView {
                        ForEach(slides.indices, id: \.self) { i in
                            let slide = slides[i]
                            ScrollView {
                                VStack(spacing: 24) {
                                    Text("A://TERNIT").font(.headline.monospaced())
                                    Image("recap_" + slide.0.lowercased()).resizable().scaledToFit()
                                        .frame(maxWidth: 220).accessibilityLabel(Text(slide.0))
                                    Text(slide.1).font(.headline)
                                    Text(slide.2).font(.system(size: 58, weight: .bold, design: .serif))
                                        .lineLimit(1).minimumScaleFactor(0.35)
                                }.padding(24)
                            }
                            .foregroundStyle(Color(red: 0.94, green: 0.93, blue: 0.90))
                            .background(Color(red: 0.08, green: 0.08, blue: 0.075), in: RoundedRectangle(cornerRadius: 24))
                        }
                    }.tabViewStyle(.page).id(year)
                } else if let error {
                    Text(error)
                    Button("Retry") { attempt += 1 }
                } else { ProgressView("Loading activity") }
                Spacer()
            }
            .padding()
            .navigationTitle("Year in review").navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .task(id: "\(year)-\(attempt)") {
                recorded = nil
                error = nil
                let requested = year
                do {
                    let profile = try await BYOCClient().fetchCurrentUserProfile()
                    guard let org = profile.organizationId, !org.isEmpty else {
                        if !Task.isCancelled { error = "Select a workspace to review your year." }
                        return
                    }
                    let result: RecordedYear = try await APIClient.shared.get(path: "usage/year?year=\(requested)")
                    guard !Task.isCancelled, year == requested else { return }
                    guard result.year == requested, profile.id == result.user_id, org == result.organization_id else {
                        error = "Workspace changed. Reload your activity."
                        return
                    }
                    if result.days.isEmpty { error = "No recorded activity for this year." }
                    else { recorded = result }
                } catch {
                    if !Task.isCancelled { self.error = "Activity unavailable. Check your sign-in and connection." }
                }
            }
        }
    }
}
