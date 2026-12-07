import SwiftUI

// Shell IA D2-16e (Android twin D2-16f, KernelReceipts.kt): the "Done" record under Needs you, from the cloud
// kernel receipt chain (cloud-api routes/kernel_receipts.rs, platform #3802). Read-only. Nothing here is invented:
// a row with no `action` gets a plain line from its kind and decision.

/// One receipt row, as `GET /api/v1/kernel/relay/receipts` returns it.
struct KernelReceipt: Identifiable, Equatable, Sendable {
    let receiptId: String
    let idx: Int
    let kind: String
    let decision: String
    /// The action the payload names, or nil (relay hops and cloud resolves carry only a request id).
    let action: String?
    /// `payload.request_id`, when the row is about one approval request: how the strip matches your answer.
    let requestId: String?
    let created: Date?

    var id: String { receiptId }

    /// The action, or a plain line from kind and decision (never invented detail).
    var line: String {
        if let action { return action }
        switch kind {
        case "relay_forwarded", "relay_result": return "Approval resolved"
        case "relay_received": return "Approval request received"
        case "relay_refused": return "Approval refused"
        default: return "Recorded: " + kind.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
        }
    }

    /// "Approve", "Deny", "Forbidden caller": the decision in plain words; nil when empty.
    var decisionLabel: String? {
        guard !decision.isEmpty else { return nil }
        let words = decision.replacingOccurrences(of: "_", with: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }

    static func parse(_ o: [String: Any]) -> KernelReceipt? {
        guard let id = o["receipt_id"] as? String, !id.isEmpty, let idx = (o["idx"] as? NSNumber)?.intValue else { return nil }
        let payload = o["payload"] as? [String: Any]
        let action = (o["action"] as? String).flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 }
        return KernelReceipt(
            receiptId: id, idx: idx,
            kind: o["kind"] as? String ?? "", decision: o["decision"] as? String ?? "",
            action: action, requestId: payload?["request_id"] as? String,
            created: (o["created_at"] as? String).flatMap(KernelReceiptText.date))
    }
}

/// One page, newest first; `nextBefore` is the idx to pass as `before` for the next page, nil at the end.
struct KernelReceiptPage: Equatable, Sendable {
    var receipts: [KernelReceipt]
    var nextBefore: Int?
}

/// The answer to "Check the record": every row hash-linked, or the first bad one.
enum KernelVerify: Equatable, Sendable {
    case clean(rows: Int)
    case broken(idx: Int?, reason: String?)
    case failed(String)
}

/// A receipt for an approval you just answered, shown briefly on the Island strip.
struct ReceiptNotice: Equatable, Sendable {
    let receiptId: String
    let line: String
    let decision: String?
}

/// The newest receipt whose payload names this approval request, or nil (the strip then shows nothing).
func receiptFor(_ page: KernelReceiptPage, requestId: String) -> ReceiptNotice? {
    page.receipts.first { $0.requestId == requestId }.map { ReceiptNotice(receiptId: $0.receiptId, line: $0.line, decision: $0.decisionLabel) }
}

enum KernelReceiptText {
    nonisolated(unsafe) private static let plain: ISO8601DateFormatter = ISO8601DateFormatter()
    nonisolated(unsafe) private static let fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    static func date(_ s: String) -> Date? { fractional.date(from: s) ?? plain.date(from: s) }

    /// "just now", "5 min ago", "3 hr ago", "2 d ago"; empty when the time is unknown.
    static func ago(_ date: Date?, now: Date = Date()) -> String {
        guard let date else { return "" }
        let s = max(0, Int(now.timeIntervalSince(date)))
        switch s {
        case ..<60: return "just now"
        case ..<3600: return "\(s / 60) min ago"
        case ..<86_400: return "\(s / 3600) hr ago"
        default: return "\(s / 86_400) d ago"
        }
    }

    static func verifyLine(_ v: KernelVerify) -> String {
        switch v {
        case .clean(let rows): return "Record checked: all \(rows) items are intact."
        case .broken(let idx, let reason):
            return "Record problem" + (idx.map { " at item \($0)" } ?? "") + (reason.map { ": " + $0.replacingOccurrences(of: "_", with: " ") } ?? "") + "."
        case .failed(let message): return message
        }
    }

    /// The strip's line: "Approve · <line>".
    static func stripSide(_ n: ReceiptNotice) -> String { [n.decision, n.line].compactMap { $0 }.joined(separator: " · ") }
}

/// Cloud-api calls for the receipt chain, with the signed-in session only (the existing APIClient, no new stream).
struct KernelReceiptClient: Sendable {
    static let shared = KernelReceiptClient()
    static let page = 50

    private var client: APIClient { .shared }

    /// Plain words for a failed call: person_required, kernel_unavailable, 401, then a friendly line.
    static func failure(status: Int?, code: String?, fallback: String? = nil) -> String {
        if code == "person_required" { return "The record is kept for your own signed-in account." }
        if code == "kernel_unavailable" || status == 503 { return "The record can't be reached right now. Try again in a moment." }
        if status == 401 { return "Sign in to see the record." }
        return fallback.map { FriendlyErrorMessage.from($0) } ?? "That didn't load. Try again."
    }

    private func body(_ path: String) async throws -> [String: Any] {
        do {
            let request = try await client.authorizedRequest(path: path)
            let (data, response) = try await client.session.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            guard (200...299).contains(http.statusCode) else {
                throw ReceiptError(Self.failure(status: http.statusCode, code: APIErrorBody.parse(data).code))
            }
            let root = try JSONSerialization.jsonObject(with: data) as? [String: Any]
            guard let body = root?["body"] as? [String: Any] else { throw ReceiptError(Self.failure(status: nil, code: nil)) }
            return body
        } catch let e as ReceiptError {
            throw e
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw ReceiptError(Self.failure(status: nil, code: nil, fallback: error.localizedDescription))
        }
    }

    /// `GET /api/v1/kernel/relay/receipts?limit=&before=`.
    func list(before: Int? = nil, limit: Int = KernelReceiptClient.page) async throws -> KernelReceiptPage {
        var path = "kernel/relay/receipts?limit=\(limit)"
        if let before { path += "&before=\(before)" }
        let b = try await body(path)
        let rows = (b["receipts"] as? [[String: Any]] ?? []).compactMap(KernelReceipt.parse)
        return KernelReceiptPage(receipts: rows, nextBefore: (b["next_before"] as? NSNumber)?.intValue)
    }

    /// `GET /api/v1/kernel/relay/receipts/verify`: on demand only, never with the list.
    func verify() async -> KernelVerify {
        do {
            let b = try await body("kernel/relay/receipts/verify")
            let bad = b["first_bad"] as? [String: Any]
            guard let ok = b["ok"] as? Bool else { return .failed(Self.failure(status: nil, code: nil)) }
            if ok, bad == nil { return .clean(rows: (b["rows"] as? NSNumber)?.intValue ?? 0) }
            return .broken(idx: (bad?["idx"] as? NSNumber)?.intValue, reason: bad?["reason"] as? String)
        } catch {
            return .failed((error as? ReceiptError)?.message ?? Self.failure(status: nil, code: nil))
        }
    }
}

struct ReceiptError: Error, Equatable, LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

// MARK: - Done section (rows inside the Needs-you list)

/// The "Done" rows under the Needs-you rows: newest receipts, "Show older" while the page has more, an empty
/// state, a load failure line, and "Check the record" with its answer.
struct DoneSectionRows: View {
    @ObservedObject var store: InboxStore

    var body: some View {
        Text("DONE")
            .font(.system(size: 11, weight: .semibold))
            .foregroundColor(Color("TextSecondary"))
            .padding(.top, 8)
            .listRowBackground(Color("BgPrimary"))
            .listRowSeparator(.hidden)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("doneHead")
        if store.receipts.isEmpty {
            Text(emptyLine)
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .listRowBackground(Color("BgPrimary"))
                .accessibilityIdentifier("doneEmpty")
        }
        ForEach(store.receipts) { r in
            VStack(alignment: .leading, spacing: 3) {
                Text(r.line)
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(2)
                let meta = [r.decisionLabel, KernelReceiptText.ago(r.created).isEmpty ? nil : KernelReceiptText.ago(r.created)]
                    .compactMap { $0 }.joined(separator: " · ")
                if !meta.isEmpty {
                    Text(meta).font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                }
            }
            .padding(.vertical, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .listRowBackground(Color("BgPrimary"))
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("receipt\(r.receiptId)")
        }
        if !store.receipts.isEmpty, let failed = store.receiptsError {
            Text(failed).font(.footnote).foregroundColor(.red).listRowBackground(Color("BgPrimary"))
        }
        if store.receiptsNext != nil {
            Button(store.receiptsLoading ? "Loading…" : "Show older") { Task { await store.loadReceipts(more: true) } }
                .font(.footnote.weight(.semibold))
                .foregroundColor(Color("AccentPrimary"))
                .disabled(store.receiptsLoading)
                .buttonStyle(.plain)
                .listRowBackground(Color("BgPrimary"))
                .accessibilityIdentifier("doneMore")
        }
        VStack(alignment: .leading, spacing: 8) {
            Button(store.receiptVerifying ? "Checking…" : "Check the record") { Task { await store.verifyReceipts() } }
                .font(.footnote.weight(.semibold))
                .foregroundColor(Color("AccentPrimary"))
                .disabled(store.receiptVerifying)
                .buttonStyle(.plain)
                .accessibilityIdentifier("doneVerify")
            if let v = store.receiptVerify {
                let line = KernelReceiptText.verifyLine(v)
                Text(line)
                    .font(.footnote)
                    .foregroundColor(verifyIsClean(v) ? Color("TextSecondary") : .red)
                    .accessibilityIdentifier("doneVerifyResult")
                    .accessibilityLabel(line)
            }
        }
        .listRowBackground(Color("BgPrimary"))
    }

    private func verifyIsClean(_ v: KernelVerify) -> Bool { if case .clean = v { return true } else { return false } }

    private var emptyLine: String {
        if let e = store.receiptsError { return e }
        return store.receiptsLoaded ? "Nothing recorded yet. Answers you give will show up here." : "Loading the record…"
    }
}
