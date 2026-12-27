import Combine
import Foundation

// The accounts a bot thread can run on (account card, 2026-12-27):
// `GET/POST /api/v1/agent-sessions/:id/accounts`, with the older
// `/subscriptions` and `/providers/:id/quota` pair as the fallback for a
// server that answers 404. The person always chooses; nothing here switches
// or retries on its own.

/// One sign-in of a provider, with its own plan and usage.
struct ProviderAccount: Decodable, Equatable, Sendable, Identifiable {
    struct Usage: Decodable, Equatable, Sendable {
        /// ok | unavailable | error
        var state: String
        var windows: [ProviderLimitWindow]
        var observedAt: String?
        /// live | last_run | page
        var source: String?

        static let unavailable = Usage(state: "unavailable", windows: [], observedAt: nil, source: nil)

        init(state: String, windows: [ProviderLimitWindow], observedAt: String?, source: String?) {
            self.state = state
            self.windows = windows
            self.observedAt = observedAt
            self.source = source
        }

        private enum CodingKeys: String, CodingKey { case state, windows, observedAt, source }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            state = (try? c.decode(String.self, forKey: .state)) ?? "unavailable"
            windows = (try? c.decode([ProviderLimitWindow].self, forKey: .windows)) ?? []
            observedAt = try? c.decodeIfPresent(String.self, forKey: .observedAt)
            source = try? c.decodeIfPresent(String.self, forKey: .source)
        }

        /// Windows to draw: only a real reading, never a guess.
        var shownWindows: [ProviderLimitWindow] { state == "ok" ? sortUsageWindows(windows) : [] }

        /// "as of 2:10 PM" for a reading older than 10 minutes or from the
        /// tool's last run; nil for a fresh one.
        func asOfText(now: Date = Date(), calendar: Calendar = .current, locale: Locale = .current) -> String? {
            guard state == "ok", let raw = observedAt else { return nil }
            let window = ProviderLimitWindow(id: "", label: "", usedRatio: 0, resetAt: raw)
            guard let at = window.resetDate else { return nil }
            guard source == "last_run" || now.timeIntervalSince(at) > 600 else { return nil }
            let f = DateFormatter()
            f.locale = locale
            f.calendar = calendar
            f.timeZone = calendar.timeZone
            f.setLocalizedDateFormatFromTemplate(calendar.isDate(at, inSameDayAs: now) ? "jmm" : "MMMdjmm")
            return "as of \(f.string(from: at))"
        }
    }

    var id: String
    var label: String
    var identity: String?
    var authenticated: Bool
    var isDefault: Bool
    var plan: String?
    var usage: Usage

    init(id: String, label: String, identity: String? = nil, authenticated: Bool = true, isDefault: Bool = false,
         plan: String? = nil, usage: Usage = .unavailable) {
        self.id = id
        self.label = label
        self.identity = identity
        self.authenticated = authenticated
        self.isDefault = isDefault
        self.plan = plan
        self.usage = usage
    }

    private enum CodingKeys: String, CodingKey {
        case id, label, identity, authenticated, plan, usage, isDefault = "is_default"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = (try? c.decode(String.self, forKey: .label)) ?? ""
        identity = try? c.decodeIfPresent(String.self, forKey: .identity)
        authenticated = (try? c.decode(Bool.self, forKey: .authenticated)) ?? false
        isDefault = (try? c.decode(Bool.self, forKey: .isDefault)) ?? false
        plan = try? c.decodeIfPresent(String.self, forKey: .plan)
        usage = (try? c.decode(Usage.self, forKey: .usage)) ?? .unavailable
        if label.isEmpty { label = identity ?? id }
    }

    /// The email when the provider reports one, else the account's name.
    var title: String {
        if let identity, !identity.isEmpty { return identity }
        return label
    }

    /// "Max · 5-hour window 82%", "Needs sign-in", "Usage not available".
    var summary: String {
        guard authenticated else { return "Needs sign-in" }
        var parts: [String] = []
        if title != label { parts.append(label) }
        if let plan, !plan.isEmpty { parts.append(plan) }
        if let window = usage.shownWindows.first {
            let name = window.displayLabel.hasPrefix("5-hour") ? "5-hour window" : window.displayLabel
            parts.append("\(name) \(Int((min(1, max(0, window.usedRatio)) * 100).rounded()))%")
            if let asOf = usage.asOfText() { parts.append(asOf) }
        } else {
            parts.append("Usage not available")
        }
        return parts.joined(separator: " · ")
    }
}

/// What a thread runs on and what it can change to.
struct ThreadAccounts: Decodable, Equatable, Sendable {
    /// cli | web | none
    var kind: String
    var provider: String
    var tool: String
    var tier: String
    var canAdd: Bool
    var canSwitch: Bool
    /// nil | busy | remote_runtime | child_thread
    var blocked: String?
    var current: String?
    var revision: String?
    var paused: Bool
    var approaching: Bool
    /// Epoch milliseconds.
    var resetAt: Double?
    var accounts: [ProviderAccount]
    /// Read from the older `/subscriptions` route: switches go back there.
    var isLegacy = false

    private enum CodingKeys: String, CodingKey {
        case kind, provider, tool, tier, blocked, current, revision, paused, approaching, resetAt, accounts
        case canAdd = "can_add", canSwitch = "can_switch"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        provider = (try? c.decode(String.self, forKey: .provider)) ?? ""
        tool = (try? c.decode(String.self, forKey: .tool)) ?? provider
        tier = (try? c.decode(String.self, forKey: .tier)) ?? "single"
        canAdd = (try? c.decode(Bool.self, forKey: .canAdd)) ?? false
        canSwitch = (try? c.decode(Bool.self, forKey: .canSwitch)) ?? false
        blocked = try? c.decodeIfPresent(String.self, forKey: .blocked)
        current = try? c.decodeIfPresent(String.self, forKey: .current)
        revision = try? c.decodeIfPresent(String.self, forKey: .revision)
        paused = (try? c.decode(Bool.self, forKey: .paused)) ?? false
        approaching = (try? c.decode(Bool.self, forKey: .approaching)) ?? false
        resetAt = try? c.decodeIfPresent(Double.self, forKey: .resetAt)
        accounts = (try? c.decode([ProviderAccount].self, forKey: .accounts)) ?? []
    }

    /// The older route's answer. It lists names only ("main" is the default
    /// login), and its quota read covers the default login only, so every
    /// other account shows no usage.
    init(legacy: LegacySubscriptions, mainPlan: String? = nil, mainWindows: [ProviderLimitWindow]? = nil) {
        kind = legacy.accounts.isEmpty ? "none" : "cli"
        provider = legacy.provider ?? ""
        tool = legacy.tool ?? provider
        tier = legacy.accounts.count > 1 ? "multi" : "single"
        canAdd = false
        canSwitch = legacy.accounts.count > 1 && legacy.revision != nil
        blocked = nil
        current = legacy.current
        revision = legacy.revision
        paused = legacy.paused ?? false
        approaching = legacy.approaching ?? false
        resetAt = legacy.resetAt
        accounts = legacy.accounts.map { name in
            let isMain = name == "main"
            let usage = isMain ? mainWindows.map {
                ProviderAccount.Usage(state: "ok", windows: $0, observedAt: nil, source: "live")
            } : nil
            return ProviderAccount(id: name, label: isMain ? "Default" : name, isDefault: isMain,
                                   plan: isMain ? mainPlan : nil, usage: usage ?? .unavailable)
        }
        isLegacy = true
    }

    var currentAccount: ProviderAccount? { accounts.first { $0.id == current } }
    /// Signed-in accounts this thread could change to.
    var alternatives: [ProviderAccount] {
        guard canSwitch, blocked == nil, revision != nil else { return [] }
        return accounts.filter { $0.id != current && $0.authenticated }
    }

    var resetDate: Date? { resetAt.map { Date(timeIntervalSince1970: $0 / 1000) } }

    /// "Paused at the 5-hour limit" when the account's own reading shows
    /// which window is used up, else the plain line.
    var pausedTitle: String {
        guard let worst = worstUsageWindow(currentAccount?.usage.shownWindows ?? []),
              usageLevel(worst.usedRatio) == .reached else { return "Paused at the usage limit" }
        let name = worst.displayLabel
        return "Paused at the \(name.prefix(1).lowercased() + name.dropFirst()) limit"
    }
}

struct LegacySubscriptions: Decodable, Equatable, Sendable {
    var accounts: [String]
    var provider, tool, current, revision: String?
    var paused, approaching: Bool?
    var resetAt: Double?
}

enum ThreadAccountError: Error, Equatable, Sendable {
    /// 409: stale_revision | busy | account_unavailable (nil on the old route).
    case conflict(String?)
    /// 403: this phone's sign-in can't change accounts there.
    case notPersonal
    /// `gizzi_update_needed`: the computer's Gizzi is too old for accounts.
    case updateNeeded
    /// `already_signed_in`: nothing to do, read the accounts again.
    case alreadySignedIn

    static let updateText = "Update Allternit on that computer first."
}

/// A CLI sign-in started for a new account (`/providers/:id/accounts`).
struct CLIAccountLogin: Decodable, Equatable, Sendable {
    var url: String?
    var code: String?
    var needsCode: Bool?
    var exited: Bool?
    var error: String?
}

struct CLIAccountSignIn: Decodable, Sendable {
    struct Account: Decodable, Sendable {
        var id: String
        var label: String?
    }
    /// started | not_installed | pending | success | failed
    var status: String?
    var account: Account?
    var login: CLIAccountLogin?
}

enum ThreadAccountsClient {
    private struct Pick: Encodable {
        let account: String
        let revision: String
        let shareRecentText = true
    }
    private struct LegacyPick: Encodable {
        let name: String
        let revision: String
        let shareRecentText = true
    }
    private struct NewAccount: Encodable {
        let label: String
        /// The person is on a phone: ask for a sign-in that works away from
        /// the computer.
        let remote = true
    }
    private struct Code: Encodable { let code: String }
    private struct Remote: Encodable { let remote = true }
    private struct Quota: Decodable {
        struct Inner: Decodable {
            let plan: String?
            let windows: [ProviderLimitWindow]
        }
        let status: String
        let quota: Inner?
    }

    static func status(_ error: Error) -> Int? {
        switch error as? APIError {
        case .httpError(let status, _): return status
        case .transport(let inner): return self.status(inner)
        default: return nil
        }
    }

    /// One call whose coded refusals stay readable (`APIError` keeps only the
    /// status and a calm sentence).
    private static func send(_ method: String, _ path: String, body: (any Encodable)? = nil) async throws -> Data {
        let client = APIClient.shared
        var request = try await client.authorizedRequest(path: path, method: method)
        if let body { request.httpBody = try JSONEncoder().encode(body) }
        let (data, response) = try await client.send(request)
        if let http = response as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
            let refusal = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            switch refusal?["error"] as? String {
            case "gizzi_update_needed": throw ThreadAccountError.updateNeeded
            case "already_signed_in": throw ThreadAccountError.alreadySignedIn
            case "conflict": throw ThreadAccountError.conflict(refusal?["reason"] as? String)
            default: break
            }
        }
        try client.validate(response, data: data, method: method)
        return data
    }

    private static func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do { return try JSONDecoder().decode(type, from: data) } catch { throw APIError.decoding(error) }
    }

    /// Only a 404 (an older server, or `accounts_not_supported`) falls back to
    /// the old routes. 502, 503 and the rest are errors with Retry.
    static func load(_ sessionId: String) async throws -> ThreadAccounts {
        do {
            return try decode(ThreadAccounts.self, try await send("GET", "agent-sessions/\(sessionId)/accounts"))
        } catch where status(error) == 404 {
            let legacy: LegacySubscriptions
            do {
                legacy = try await APIClient.shared.get(path: "agent-sessions/\(sessionId)/subscriptions")
            } catch where status(error) == 403 {
                throw ThreadAccountError.notPersonal
            }
            guard let provider = legacy.provider, legacy.accounts.contains("main") else { return ThreadAccounts(legacy: legacy) }
            let reading = try? await quota(provider)
            return ThreadAccounts(legacy: legacy, mainPlan: reading?.plan, mainWindows: reading?.windows)
        }
    }

    /// A login's plan and windows (the default one without `account`); nil
    /// when there is no real reading.
    static func quota(_ provider: String, account: String? = nil) async throws -> (plan: String?, windows: [ProviderLimitWindow])? {
        let query = account.map { "?account=\($0)" } ?? ""
        let wire: Quota = try await APIClient.shared.get(path: "providers/\(provider)/quota\(query)")
        guard wire.status == "ok", let quota = wire.quota else { return nil }
        return (quota.plan, quota.windows)
    }

    static func choose(_ account: String, in view: ThreadAccounts, sessionId: String) async throws {
        guard let revision = view.revision else { throw ThreadAccountError.conflict("stale_revision") }
        do {
            if view.isLegacy {
                _ = try await send("POST", "agent-sessions/\(sessionId)/subscriptions", body: LegacyPick(name: account, revision: revision))
            } else {
                _ = try await send("POST", "agent-sessions/\(sessionId)/accounts", body: Pick(account: account, revision: revision))
            }
        } catch where status(error) == 403 {
            throw ThreadAccountError.notPersonal
        } catch where status(error) == 409 && !isComputeGateRefusal(error) {
            // The old route's 409 carries no reason.
            throw ThreadAccountError.conflict(nil)
        }
    }

    // MARK: Sign in to an account

    static func add(provider: String, label: String) async throws -> CLIAccountSignIn {
        try decode(CLIAccountSignIn.self, try await send("POST", "providers/\(provider)/accounts", body: NewAccount(label: label)))
    }

    /// "default" goes here too: `/providers/:id/connect` is setup's route and would change the default brain.
    private static func signInRoot(_ provider: String, _ account: String) -> String {
        "providers/\(provider)/accounts/\(account)"
    }

    /// Signs an existing, signed-out account in again.
    static func signInAgain(provider: String, account: String) async throws -> CLIAccountSignIn {
        try decode(CLIAccountSignIn.self, try await send("POST", "\(signInRoot(provider, account))/connect", body: Remote()))
    }

    static func signInStatus(provider: String, account: String) async throws -> CLIAccountSignIn {
        try decode(CLIAccountSignIn.self, try await send("GET", "\(signInRoot(provider, account))/status"))
    }

    static func submitCode(provider: String, account: String, code: String) async throws {
        _ = try await send("POST", "\(signInRoot(provider, account))/connect/code", body: Code(code: code))
    }

    /// Drops an account this phone just added whose sign-in never finished,
    /// after one last check so a sign-in that just landed is kept. Never call
    /// it for an account that was there before.
    static func discardUnfinished(provider: String, account: String) async {
        guard account.hasPrefix("ca_"), let last = try? await signInStatus(provider: provider, account: account), last.status != "success" else { return }
        try? await APIClient.shared.delete(path: "providers/\(provider)/accounts/\(account)")
    }
}

extension Notification.Name {
    /// `object` = the session id whose account changed.
    static let threadAccountChanged = Notification.Name("allternit.threadAccountChanged")
}

/// The accounts of one open thread. The composer and the bot sheet each hold
/// one; a switch in either reloads the other.
@MainActor
final class ThreadAccountsStore: ObservableObject {
    enum Phase: Equatable {
        case loading, ready
        /// 403: the account can only be changed where the tool runs.
        /// `olderServer`: it can't read one account's usage, only the default's.
        case notPersonal(olderServer: Bool)
        case failed(String)
    }

    @Published private(set) var view: ThreadAccounts?
    @Published private(set) var phase: Phase = .loading
    /// The account being switched to.
    @Published private(set) var savingId: String?
    @Published private(set) var error: String?
    @Published private(set) var id: String?
    /// Label of the account just chosen: "Continuing on …".
    @Published private(set) var continuingOn: String?
    private var generation = 0
    private var changes: AnyCancellable?

    var saving: Bool { savingId != nil }
    var alternatives: [ProviderAccount] { view?.alternatives ?? [] }

    init() {
        changes = NotificationCenter.default.publisher(for: .threadAccountChanged).sink { [weak self] note in
            guard let self, let changed = note.object as? String, changed == self.id, !self.saving else { return }
            Task { await self.load(changed) }
        }
    }

    func load(_ target: String?) async {
        generation += 1
        let request = generation
        if id != target {
            error = nil
            view = nil
            continuingOn = nil
            phase = .loading
            id = target
        }
        guard let target, target.hasPrefix("ses_") || SampleAccounts.isEnabled else { return }
        if view == nil { phase = .loading }
        do {
            let loaded = try await ThreadAccountsClient.load(target)
            guard request == generation, !Task.isCancelled else { return }
            view = loaded
            phase = .ready
        } catch {
            guard request == generation, !Task.isCancelled else { return }
            view = nil
            if error as? ThreadAccountError == .updateNeeded {
                phase = .failed(ThreadAccountError.updateText)
                return
            }
            if error as? ThreadAccountError == .notPersonal {
                phase = .notPersonal(olderServer: true)
                return
            }
            switch ThreadAccountsClient.status(error) {
            case 403: phase = .notPersonal(olderServer: false)
            // No such thread on either route: nothing to show, not an error.
            case 404: phase = .ready
            default: phase = .failed(FriendlyErrorMessage.from(error.localizedDescription))
            }
        }
    }

    func choose(_ account: ProviderAccount) {
        guard !saving, let id, let view, view.alternatives.contains(where: { $0.id == account.id }) else { return }
        savingId = account.id
        error = nil
        continuingOn = nil
        Haptics.selection()
        Task {
            var message: String?
            do {
                try await ThreadAccountsClient.choose(account.id, in: view, sessionId: id)
            } catch {
                message = Self.message(error)
            }
            savingId = nil
            if message == nil { NotificationCenter.default.post(name: .threadAccountChanged, object: id) }
            guard id == self.id else { return }
            if let message {
                self.error = message
                Haptics.error()
                await load(id)
            } else {
                Haptics.success()
                continuingOn = account.label
                try? await Task.sleep(for: .seconds(6))
                if continuingOn == account.label { continuingOn = nil }
            }
        }
    }

    static func message(_ error: Error) -> String {
        switch error as? ThreadAccountError {
        case .conflict("busy"?): return "Wait for the reply to finish."
        case .conflict("account_unavailable"?): return "That account can't be used right now. Check its sign-in."
        case .conflict: return "This thread changed. Check the account and choose again."
        case .notPersonal: return "Change accounts on the computer that runs this bot."
        case .updateNeeded: return ThreadAccountError.updateText
        case .alreadySignedIn, nil: return "Could not switch. Check your connection and try again."
        }
    }
}
