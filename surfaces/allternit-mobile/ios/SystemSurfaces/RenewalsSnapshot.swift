import Foundation

/// What the Renewals widget shows: one row per subscription with its real date. Today that is the
/// Allternit plan alone, from `GET /api/v1/billing/subscription`; the server sends no price for it,
/// so `amountCents` stays empty and no total is shown. Written by the app, read by the widget:
/// no app-only imports.
struct RenewalsSnapshot: Codable, Equatable, Sendable {
    /// WidgetKit kind of the Renewals widget.
    static let widgetKind = "AllternitRenewalsWidget"

    enum State: String, Codable, Sendable {
        case renews, ends, trial, free
        /// Paid through the date, by a store that doesn't tell Allternit whether it renews.
        case paid
        /// A payment is late, and the plan still works.
        case pastDue = "past_due"
        /// Payment failed for good: the plan is paused.
        case unpaid
    }

    struct Item: Codable, Equatable, Identifiable, Sendable {
        let id: String
        let name: String
        /// The renew or end date; nil when there is none, or the server hasn't reported it.
        var on: Date?
        let state: State
        var amountCents: Int?
        var currency: String?
        /// Who bills it: stripe, apple, google, or allternit for the free plan.
        let source: String
    }

    var items: [Item]
}

extension AppGroupStore {
    // The "surfaces." prefix: sign-out (`clearAll`) removes it with everything else.
    private static let renewalsKey = "surfaces.renewals.v1"

    /// nil until the app has read the plan once, and after sign-out or an account switch.
    static var renewals: RenewalsSnapshot? {
        get {
            guard let data = AppGroup.defaults?.data(forKey: renewalsKey) else { return nil }
            return try? JSONDecoder().decode(RenewalsSnapshot.self, from: data)
        }
        set {
            guard let newValue, let data = try? JSONEncoder().encode(newValue) else {
                AppGroup.defaults?.removeObject(forKey: renewalsKey)
                return
            }
            AppGroup.defaults?.set(data, forKey: renewalsKey)
        }
    }
}
