import SwiftUI

/// D2 (Eoj 12-01): the member card turns over to show the plan. Front is
/// `MemberCardView`; the back lists the plan, price, what it includes, credits
/// left as a meter, and "Add credits" / "Change plan" (both open the in-app
/// checkout through `onCheckout`). Tap the card or the "Plan" chip to flip.
/// Reduce Motion: a crossfade, not a flip. Everything comes from the plan,
/// usage and store stores; nothing is hardcoded.
struct FlipPlanCardView: View {
    let member: String
    var width: CGFloat = 320
    var canBuy: Bool = true
    var onCheckout: (CloudCreditsRequest.Focus) -> Void

    @ObservedObject private var plan = AccountPlanStore.shared
    @ReducedMotion private var reduceMotion
    @State private var flipped = false
    @State private var rows: [PlanRow] = []

    /// `GET billing/plans`: the same list J6's CloudCreditsSheet shows.
    private struct PlanList: Decodable { let plans: [PlanRow] }
    private struct PlanRow: Decodable, Equatable {
        let id: String, priceUsd: Double, monthlyCreditsUsd: Double, rolloverCapUsd: Double?
        enum CodingKeys: String, CodingKey {
            case id
            case priceUsd = "price_usd", monthlyCreditsUsd = "monthly_credits_usd", rolloverCapUsd = "rollover_cap_usd"
        }
    }

    private var planId: String { plan.subscription?.planId ?? "free" }
    private var tier: PlanTier { PlanTier(planId: planId) }
    private var item: PlanRow? { rows.first { $0.id == planId } }
    private var height: CGFloat { width / 1.586 }

    var body: some View {
        ZStack(alignment: .topTrailing) {
            ZStack {
                front.opacity(flipped ? 0 : 1)
                back.opacity(flipped ? 1 : 0)
                    .rotation3DEffect(.degrees(reduceMotion ? 0 : 180), axis: (0, 1, 0))
            }
            .rotation3DEffect(.degrees(reduceMotion ? 0 : (flipped ? 180 : 0)), axis: (0, 1, 0), perspective: 0.6)
            .animation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(response: 0.5, dampingFraction: 0.82), value: flipped)
            .contentShape(Rectangle())
            .onTapGesture { toggle() }

            Button { toggle() } label: {
                Text(flipped ? "Card" : "Plan")
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .tracking(1.2)
                    .foregroundColor(tier.stampText)
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(tier.stampFill.opacity(0.85), in: Capsule())
                    .frame(minWidth: 44, minHeight: 44)
            }
            .buttonStyle(.plain)
            .padding(.top, 2).padding(.trailing, 4)
            .accessibilityLabel(flipped ? "Show card" : "Show plan details")
        }
        .frame(width: width, height: height)
        .task {
            if let list: PlanList = try? await APIClient.shared.get(path: "billing/plans") { rows = list.plans }
        }
    }

    private func toggle() {
        Haptics.light()
        flipped.toggle()
    }

    private var front: some View {
        MemberCardView(
            planId: planId,
            member: member,
            renewsAt: plan.subscription?.isPaid == true ? plan.subscription?.renewsAt : nil,
            status: plan.subscription?.status,
            width: width
        )
    }

    private var creditsLeft: Double? { plan.credits?.balanceUsd }
    private var allowance: Double? { item.map(\.monthlyCreditsUsd).flatMap { $0 > 0 ? $0 : nil } }

    private var includedLines: [String] {
        var out: [String] = []
        if let item {
            out.append(String(format: "$%.0f in Allternit Cloud credits each month", item.monthlyCreditsUsd))
            if let cap = item.rolloverCapUsd { out.append(String(format: "Unused credits roll over, up to $%.0f", cap)) }
        }
        out.append(OpenModelsCopy.planLine(forPlan: planId))
        return Array(out.prefix(4))
    }

    private var back: some View {
        let ink = tier.text
        return ZStack(alignment: .topLeading) {
            Image(tier.asset).resizable().scaledToFill().frame(width: width, height: height).clipped()
            Rectangle().fill(Color.white.opacity(tier.lightInk ? 0 : 0.55)).frame(width: width, height: height)
            if tier.lightInk { Rectangle().fill(Color.black.opacity(0.45)).frame(width: width, height: height) }
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .firstTextBaseline) {
                    Text((plan.planName ?? tier.rawValue.capitalized).uppercased())
                        .font(.system(size: width * 0.04, weight: .bold, design: .monospaced))
                    Spacer(minLength: 40)
                    if let item, item.priceUsd > 0 {
                        Text(String(format: "$%.0f/mo", item.priceUsd)).font(.system(size: width * 0.04, design: .monospaced))
                    }
                }
                ForEach(includedLines, id: \.self) {
                    Text($0).font(.system(size: width * 0.034)).lineLimit(1).minimumScaleFactor(0.8)
                }
                if let left = creditsLeft {
                    HStack(spacing: 6) {
                        ProgressView(value: allowance.map { min(1, max(0, left / $0)) } ?? (left > 0 ? 1 : 0))
                            .tint(ink)
                        Text(String(format: "$%.2f left", left))
                            .font(.system(size: width * 0.03, design: .monospaced))
                    }
                    .accessibilityElement(children: .combine)
                }
                Spacer(minLength: 0)
                if canBuy {
                    HStack(spacing: 8) {
                        backButton("Add credits", .packs)
                        backButton("Change plan", .plans)
                    }
                }
            }
            .foregroundColor(tier.lightInk ? .white : ink)
            .padding(width * 0.05)
            .padding(.trailing, 0)
            .frame(width: width, height: height, alignment: .topLeading)
        }
        .frame(width: width, height: height)
        .clipShape(RoundedRectangle(cornerRadius: width * 0.045))
        .shadow(color: .black.opacity(0.22), radius: 14, y: 8)
        .allowsHitTesting(flipped)
    }

    private func backButton(_ label: String, _ focus: CloudCreditsRequest.Focus) -> some View {
        Button {
            Haptics.light()
            onCheckout(focus)
        } label: {
            Text(label)
                .font(.system(size: 12, weight: .semibold))
                .frame(maxWidth: .infinity, minHeight: 34)
                .foregroundColor(tier.stampText)
                .background(tier.stampFill, in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
    }
}
