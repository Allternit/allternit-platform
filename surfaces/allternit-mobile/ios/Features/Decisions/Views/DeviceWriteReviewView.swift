import SwiftUI

/// Full review of a change an agent wants to make on the owner's Mac
/// (`subkind: "device_write"`, device contract section 8). It shows the plain
/// action and every parameter. Approve posts `surface: "ios_sheet"` with the
/// hash shown; Deny always works. Never approved from a row, notification,
/// widget, Live Activity or intent.
enum DeviceWriteWords {
    static func title(for method: String?) -> String {
        switch method {
        case "device.calendar.create": return "Create calendar event"
        case "device.calendar.delete": return "Delete calendar event"
        case "device.reminders.create": return "Create reminder"
        case "device.reminders.update": return "Change reminder"
        default: return "Change on your Mac"
        }
    }

    static func text(_ value: JSONValue) -> String {
        switch value {
        case .string(let s): return s
        case .number(let n): return n == n.rounded() ? String(Int(n)) : String(n)
        case .bool(let b): return b ? "Yes" : "No"
        case .null: return "None"
        case .array(let a): return a.map(text).joined(separator: ", ")
        case .object(let o): return o.keys.sorted().map { "\($0): \(text(o[$0] ?? .null))" }.joined(separator: ", ")
        }
    }

    static func message(for error: TextSendApproveError) -> String {
        switch error {
        case .changed: return "This request changed after you opened it. Close this and review the new one. Nothing was changed."
        case .expired: return "This request ran out of time. Nothing was changed."
        case .reviewRequired: return "This can only be approved on its full review screen. Nothing was changed."
        case .rateLimited: return "Too many requests right now. Try again later. Nothing was changed."
        case .alreadyHandled: return "This was already answered on another screen."
        case .other(let m): return m ?? "That didn't go through. Try again."
        }
    }
}

struct DeviceWriteReviewView: View {
    let item: InboxItem
    var source: TextSendSource = .live

    @State private var done: String?
    @State private var busy = false
    @State private var error: String?

    private var detail: DeviceWriteDetail? { item.detail?.deviceWrite }
    private var payloadHash: String? { item.payloadHash ?? detail?.payloadHash }
    private var params: [(key: String, value: String)] {
        (detail?.params ?? [:]).keys.sorted().map { ($0, DeviceWriteWords.text(detail?.params?[$0] ?? .null)) }
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("\(item.botName) wants to change \(detail?.deviceName ?? "your Mac")")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                    Text(DeviceWriteWords.title(for: detail?.method))
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    if let summary = detail?.summary, !summary.isEmpty {
                        Text(summary).font(.subheadline).foregroundColor(Color("TextPrimary"))
                    }
                    ForEach(params, id: \.key) { row in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.key).font(.caption).foregroundColor(Color("TextSecondary"))
                            Text(row.value)
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextPrimary"))
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .accessibilityElement(children: .combine)
                    }
                    if detail == nil || params.isEmpty {
                        Text("The details could not be loaded, so Approve stays off. Tap Deny or open the inbox on your computer.")
                            .font(.footnote)
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            VStack(alignment: .leading, spacing: 8) {
                if let done {
                    Text(done).font(.subheadline).foregroundColor(Color("TextPrimary"))
                } else {
                    if let error { Text(error).font(.footnote).foregroundColor(.red) }
                    buttons
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .top) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        }
        .background(Color("BgPrimary"))
    }

    private var approveEnabled: Bool { payloadHash != nil && detail != nil && !params.isEmpty }

    private var buttons: some View {
        HStack(spacing: 10) {
            Button { Task { await decide(approve: false) } } label: {
                Text("Deny")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("TextPrimary"))
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            }
            .buttonStyle(.plain)
            .disabled(busy)
            Button { Task { await decide(approve: true) } } label: {
                Text(busy ? "Working…" : "Approve")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("BgPrimary"))
                    .background(Color("TextPrimary").opacity(approveEnabled ? 1 : 0.28),
                                in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!approveEnabled || busy)
        }
    }

    private func decide(approve: Bool) async {
        guard !busy else { return }
        busy = true
        error = nil
        defer { busy = false }
        do {
            if approve, let payloadHash {
                try await source.approve(item.id, payloadHash)
                done = "Approved. Your Mac makes the change next."
            } else {
                try await source.deny(item.id)
                done = "Denied. The agent was told you said no."
            }
            InboxStore.shared.removeLocally(item.id)
        } catch let refusal as TextSendApproveError {
            error = DeviceWriteWords.message(for: refusal)
            switch refusal {
            case .changed, .expired, .reviewRequired, .alreadyHandled:
                done = error
                InboxStore.shared.removeLocally(item.id)
            default: break
            }
        } catch let problem as SendProblem {
            self.error = problem.message
            if problem.isClosed {
                done = problem.message
                InboxStore.shared.removeLocally(item.id)
            }
            await InboxStore.shared.refresh()
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

struct DeviceWriteReviewSheet: View {
    let item: InboxItem
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            DeviceWriteReviewView(item: item)
                .navigationTitle("Review Mac change")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.large])
    }
}
