import SwiftUI

/// Event routines (a manual schedule plus `config.trigger = '<event>'`): the
/// plain label, the "needs a webhook" rule and the setup prefill. Same rules
/// as the web's bot-routine.service.ts `eventRoutineLabel` / `hasWebhookForEvent`.
enum EventRoutine {
    private static let labels: [String: String] = [
        "pull_request.merged": "When a pull request merges",
        "pull_request.opened": "When a pull request opens",
        "sms.received": "When an Android text matches",
        "booking.created": "When a booking comes in",
    ]

    static func label(_ event: String) -> String {
        labels[event] ?? "When \(event) happens"
    }

    /// The webhook source an event comes from ("pull_request.merged" is GitHub).
    static func source(for event: String) -> String {
        event == "sms.received" ? "phone-link-sms" : event.hasPrefix("pull_request") || event.hasPrefix("issues") || event.hasPrefix("push") ? "github" : "custom"
    }

    /// "Needs a GitHub webhook" / "Needs a webhook".
    static func needsLabel(for event: String) -> String {
        source(for: event) == "github" ? "Needs a GitHub webhook" : "Needs a webhook"
    }

    /// True when an active ROUTINE trigger targets this bot and matches the event.
    /// A `pull_request` or `pull_request.closed` filter also covers `pull_request.merged`.
    static func hasWebhook(botId: String, event: String, triggers: [WebhookTrigger]) -> Bool {
        triggers.contains { t in
            guard t.executionMode == WebhookTrigger.routineMode, t.active, t.targetBotId == botId else { return false }
            if event == "sms.received" && t.source != "phone-link-sms" { return false }
            let filters = t.eventType.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
            if filters.contains(event) { return true }
            return event == "pull_request.merged" && (filters.contains("pull_request") || filters.contains("pull_request.closed"))
        }
    }
}

extension AutomationRoutine {
    /// `config.trigger` of an event routine; nil for scheduled ones and "startup".
    var eventTrigger: String? {
        guard scheduleType == "manual", case .string(let t)? = config?.value["trigger"], !t.isEmpty, t != "startup" else { return nil }
        return t
    }
}

/// What the webhook editor starts with when opened from a routine row.
struct WebhookSetupPrefill: Identifiable, Hashable {
    let botId: String
    let event: String
    var id: String { "\(botId)|\(event)" }
}

/// "Needs a GitHub webhook · Set up" under an event routine's label.
struct EventRoutineNeedsWebhook: View {
    let event: String
    let onSetUp: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Text(EventRoutine.needsLabel(for: event))
                .font(.system(size: 11.5))
                .foregroundColor(Theme.statusWarning)
            Button(action: onSetUp) {
                Text("Set up")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundColor(Color("AccentPrimary"))
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }
}

/// After a webhook is made: the address, the secret (shown once), the steps and a test button.
struct WebhookConnectPanel: View {
    let secret: String?
    @State private var trigger: WebhookTrigger
    @State private var making = false
    @State private var addressError: String?
    @State private var testNote: String?
    @State private var testing = false
    @State private var copied: String?

    init(trigger: WebhookTrigger, secret: String?) {
        _trigger = State(initialValue: trigger)
        self.secret = secret
    }

    /// The address step only (first try and Retry): cloud route, then store it on the trigger.
    private func makeAddress() async {
        guard !making, trigger.publicUrl == nil else { return }
        making = true
        addressError = nil
        defer { making = false }
        do {
            trigger = try await WebhookTriggersStore.shared.makeAddress(for: trigger)
        } catch {
            addressError = error.localizedDescription
        }
    }

    private var steps: [String] {
        if trigger.source == "phone-link-sms" {
            return ["Open Phone Link on your linked Android phone and allow SMS access.",
                    "Add a rule for your paired computer. Enter a sender and optional exact keyword.",
                    "Paste this address and secret and save. Check deliveries here."]
        }
        return trigger.source == "github"
            ? ["In the repository, open Settings › Webhooks › Add webhook.",
               "Paste the address into Payload URL and set Content type to application/json.",
               "Paste the secret into Secret.",
               "Choose \"Let me select individual events\", tick the same events, and save. GitHub sends a ping right away."]
            : ["Paste the address into the sender's webhook settings.",
               "Paste the secret into its signing secret field.",
               "Pick the same events and save."]
    }

    var body: some View {
        Section {
            ForEach(Array(steps.enumerated()), id: \.offset) { i, s in
                Text("\(i + 1). \(s)").font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        } header: { Text("Connect \(trigger.source == "github" ? "GitHub" : "the sender")") }
        Section {
            if let url = trigger.publicUrl {
                copyRow("Address", url)
            } else if making {
                HStack { ProgressView(); Text("Making the public address…").font(.footnote) }
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    Text(addressError ?? "This webhook has no public address yet, so nothing outside this computer can reach it.")
                        .font(.footnote).foregroundColor(Color("TextSecondary"))
                    Button("Retry") { Task { await makeAddress() } }
                }
            }
            if let secret { copyRow("Secret (shown once)", secret) }
        }
        .task { await makeAddress() }
        Section {
            Button {
                testing = true
                Task {
                    defer { testing = false }
                    do {
                        let r = try await WebhookTriggersStore.shared.sendTest(id: trigger.id)
                        testNote = r.reason ?? (trigger.executionMode == WebhookTrigger.routineMode
                            ? "Test event received. A test event does not run the routine; the next real event will."
                            : "Test event sent. The bot is starting.")
                    } catch {
                        testNote = "Couldn't send a test event: \(FriendlyErrorMessage.from(error.localizedDescription))"
                    }
                }
            } label: {
                HStack { if testing { ProgressView() }; Text("Send a test event") }
            }
            .disabled(testing)
        } footer: {
            if let testNote { Text(testNote) }
        }
    }

    private func copyRow(_ title: String, _ value: String) -> some View {
        Button {
            UIPasteboard.general.string = value
            copied = title
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(copied == title ? "Copied" : title).font(.caption).foregroundColor(Color("TextSecondary"))
                Text(value).font(.system(size: 13, design: .monospaced)).foregroundColor(Color("TextPrimary"))
                    .lineLimit(2).truncationMode(.middle)
            }
        }
        .buttonStyle(.plain)
    }
}
