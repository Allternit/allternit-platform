import SwiftUI
import UIKit

/// "Who can reach this" (web `WhoCanReach.tsx`, Android `WhoCanReachSheet.kt`,
/// platform surfaces/docs/api/artifact-runtime.mdx): the people, the rules and
/// the data of one app, in one column. Red only where anyone can reach
/// something with no sign-in. Owner only. Every rule shown is the server's
/// last answer.
struct WhoCanReachSheet: View {
    let artifactId: String
    let name: String

    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var access: AppDataAccess?
    @State private var checkedAt: Date?
    @State private var error: String?
    @State private var saving = false
    @State private var attempt = 0

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let access {
                        content(access)
                    } else if let error {
                        errorText(error)
                        pill("Try again", kind: .quiet) { attempt += 1 }
                            .accessibilityIdentifier("whoCanReachRetry")
                    } else {
                        ProgressView("Checking who can reach this")
                            .frame(maxWidth: .infinity, minHeight: 120)
                    }
                }
                .padding(16)
            }
            .background(Color("BgPrimary"))
            .navigationTitle("Who can reach this")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        .accessibilityIdentifier("whoCanReachSheet")
        .task(id: attempt) { await load() }
    }

    // MARK: Screen

    @ViewBuilder
    private func content(_ access: AppDataAccess) -> some View {
        let data = Self.shown(access)
        let rules = Self.rules(access)
        let open = rules.filter(\.open).count

        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .font(.headline)
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                if let checkedAt { note("Checked today, \(checkedAt.formatted(date: .omitted, time: .shortened))") }
            }
            Spacer(minLength: 0)
            Label(open > 0 ? "\(open) open to anyone" : "Nothing open",
                  systemImage: open > 0 ? "exclamationmark.triangle" : "checkmark")
                .font(.caption.weight(.medium))
                .foregroundColor(open > 0 ? Self.red : Color("TextPrimary"))
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(Capsule().fill(open > 0 ? Theme.statusError.opacity(0.14) : Color("FillNeutral")))
        }
        if let error { errorText(error) }
        if data.contains(where: { $0.id == "shared_data" && ($0.read != "owner" || $0.write != "owner") }) {
            note("Keep the shared data to yourself. This can’t take back a copy that someone already read.")
            pill(saving ? "Saving…" : "Only me", kind: .quiet) { change(["read", "write"], to: "owner") }
                .disabled(saving)
                .accessibilityIdentifier("whoCanReachOnlyMe")
        }
        if data.isEmpty {
            note("This app doesn’t keep any data, and it has no form or website.")
        } else {
            heading("People")
            box {
                title("You", icon: "person")
                note("Owner")
            }
            if data.contains(where: { $0.id == "shared_data" || $0.id == "personal_data" }) {
                box {
                    title(Self.invited(access.visibility), icon: "person.3")
                    note(access.visibility == "private" ? "Nobody yet"
                         : rules.contains { $0.audience == "invited" || $0.audience == "self" } ? "They sign in first" : "Blocked")
                }
            }
            if open > 0 {
                box(open: true) {
                    title("Anyone", icon: "globe")
                    note("No sign-in needed")
                }
            }

            heading("Rules")
            box {
                ForEach(rules) { rule in
                    ReachRuleRow(rule: rule, visibility: access.visibility, saving: saving,
                                 onSave: { change([rule.action], to: $0) },
                                 onOpenSettings: { openURL(settingsURL) })
                        // A new answer from the server closes the choices.
                        .id("\(rule.id):\(rule.audience)")
                }
                if rules.contains(where: { $0.resource == "form_answers" || $0.resource == "site" }) {
                    note("Form and website settings open on ai.allternit.com. Select Share, then Make it an app.")
                }
            }

            heading("Data")
            ForEach(data) { ReachDataBox(resource: $0) }
        }
    }

    // MARK: Pieces

    private func heading(_ text: String) -> some View {
        Text(text)
            .font(.footnote.weight(.semibold))
            .foregroundColor(Color("TextSecondary"))
            .accessibilityAddTraits(.isHeader)
    }

    private func note(_ text: String) -> some View { ReachNote(text) }

    private func errorText(_ text: String) -> some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Self.red)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("whoCanReachError")
    }

    private func pill(_ text: String, kind: QuestionCardButtonStyle.Kind, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text).frame(maxWidth: .infinity, minHeight: 44)
        }
        .buttonStyle(QuestionCardButtonStyle(kind: kind))
    }

    private func title(_ text: String, icon: String) -> some View { ReachTitle(text: text, icon: icon) }

    private func box<Content: View>(open: Bool = false, @ViewBuilder _ content: @escaping () -> Content) -> some View {
        ReachBox(open: open, content: content)
    }

    /// Readable red text on both themes; the plain status red is too light on white.
    static let red = Color(uiColor: UIColor { traits in
        traits.userInterfaceStyle == .dark
            ? UIColor(red: 0.973, green: 0.443, blue: 0.443, alpha: 1)
            : UIColor(red: 0.725, green: 0.110, blue: 0.110, alpha: 1)
    })

    private var settingsURL: URL {
        ArtifactLiveWebView.webOrigin.appending(queryItems: [URLQueryItem(name: "artifact", value: artifactId)])
    }

    // MARK: Work

    private func load() async {
        access = nil
        error = nil
        do {
            access = try await ArtifactsV2Client.shared.dataAccess(id: artifactId)
            checkedAt = Date()
        } catch {
            if !Task.isCancelled { self.error = Self.describe(error) }
        }
    }

    /// One call per rule ("Only me" is two). When one fails, another may
    /// already be saved, and after a lost connection even the failed one may
    /// be: ask the server again, and never guess what it holds. Its own Task,
    /// so closing the sheet does not stop "Only me" between the two calls.
    private func change(_ actions: [String], to audience: String) {
        guard !saving else { return }
        saving = true
        error = nil
        Task {
            defer { saving = false }
            var latest = access
            do {
                for action in actions {
                    latest = try await ArtifactsV2Client.shared.setSharedDataRule(id: artifactId, action: action, audience: audience)
                }
            } catch let failure {
                do {
                    latest = try await ArtifactsV2Client.shared.dataAccess(id: artifactId)
                    error = "\(Self.describe(failure)) The rules below are what is saved."
                } catch {
                    latest = nil
                    self.error = "\(Self.describe(failure)) We couldn’t check which rules are saved."
                }
            }
            access = latest
            if latest != nil { checkedAt = Date() }
        }
    }

    // MARK: Words

    private static func describe(_ error: Error) -> String {
        guard let failure = error as? AppDataAccessFailure else { return "That didn’t work. Try again." }
        if failure.offline { return "You appear to be offline." }
        if failure.code == "person_required" {
            return "Only you can change this, and this device can’t prove it’s you. Sign in at ai.allternit.com and change it there."
        }
        if failure.status == 401 { return "Sign in to see who can reach this." }
        // The route itself is missing, as opposed to the server's own NOT_FOUND.
        if failure.status == 404 {
            return failure.code == nil
                ? "This isn’t available yet. Try again after the next Allternit update."
                : "Only the owner of this app can see this."
        }
        return "That didn’t work. Try again."
    }

    /// Who `invited` is right now: everyone the app is shared with.
    static func invited(_ visibility: String) -> String {
        switch visibility {
        case "org": return "Your organization"
        case "link": return "Signed-in people with the link"
        case "people": return "People you invited"
        default: return "People you share it with"
        }
    }

    static func audience(_ value: String, _ visibility: String) -> String {
        switch value {
        case "invited": return invited(visibility)
        case "owner": return "Only you"
        case "self": return "Only that person"
        case "workspace": return "Your business workspace"
        case "anyone": return "Anyone"
        case "nobody": return "Nobody"
        default: return "Not known"
        }
    }

    private static let ruleLabels: [String: [(action: String, label: String)]] = [
        "shared_data": [("read", "Read shared data"), ("write", "Change shared data")],
        "personal_data": [("read", "Read personal data")],
        "form_answers": [("write", "Send the form"), ("read", "Read form answers")],
        "site": [("read", "Open the website")],
    ]

    /// Storage the app doesn't use and that holds nothing is not worth a row.
    private static func shown(_ access: AppDataAccess) -> [AppDataAccess.Resource] {
        access.resources.filter {
            ruleLabels[$0.id] != nil && ($0.enabled || ($0.entries ?? 0) > 0 || $0.id == "form_answers" || $0.id == "site")
        }
    }

    private static func rules(_ access: AppDataAccess) -> [ReachRule] {
        shown(access).flatMap { resource in
            (ruleLabels[resource.id] ?? []).map { rule in
                ReachRule(resource: resource.id, action: rule.action, label: rule.label,
                          audience: rule.action == "read" ? resource.read : resource.write,
                          editable: resource.editable)
            }
        }
    }
}

/// One line of the Rules box.
private struct ReachRule: Identifiable {
    let resource: String
    /// read or write.
    let action: String
    let label: String
    let audience: String
    /// The owner can change this rule here.
    let editable: Bool

    var id: String { "\(resource):\(action)" }
    /// Reachable by anyone, with no sign-in. The only thing drawn in red.
    var open: Bool { audience == "anyone" }
}

/// One rule. An editable one opens its choices below it; the form's and the
/// website's open their own settings.
private struct ReachRuleRow: View {
    let rule: ReachRule
    let visibility: String
    let saving: Bool
    let onSave: (String) -> Void
    let onOpenSettings: () -> Void

    @State private var expanded = false
    @State private var choice = ""

    private var settings: Bool { rule.resource == "form_answers" || rule.resource == "site" }
    private var who: String { WhoCanReachSheet.audience(rule.audience, visibility) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if rule.editable {
                Button {
                    choice = rule.audience
                    expanded.toggle()
                } label: { line(expanded ? "chevron.up" : "chevron.down") }
                    .buttonStyle(.plain)
                    .disabled(saving)
                    .accessibilityLabel("\(rule.label), \(who)")
                    .accessibilityHint(expanded ? "Close" : "Change who can")
                    .accessibilityIdentifier("whoCanReachRule-\(rule.id)")
            } else if settings {
                Button(action: onOpenSettings) { line("chevron.right") }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(rule.label), \(who)")
                    .accessibilityHint(rule.resource == "site" ? "Open the website’s settings" : "Open the form’s settings")
                    .accessibilityIdentifier("whoCanReachRule-\(rule.id)")
            } else {
                line(nil).accessibilityElement(children: .combine)
            }
            if rule.editable && expanded { choices }
        }
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous)
            .stroke(rule.open ? Theme.statusError : Color("BorderSubtle"), lineWidth: 1))
    }

    private func line(_ chevron: String?) -> some View {
        HStack(spacing: 8) {
            Text(rule.label)
                .foregroundColor(Color("TextPrimary"))
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(who)
                .fontWeight(rule.open ? .medium : .regular)
                .foregroundColor(rule.open ? WhoCanReachSheet.red : Color("TextSecondary"))
                .multilineTextAlignment(.trailing)
                .frame(maxWidth: .infinity, alignment: .trailing)
            if let chevron {
                Image(systemName: chevron)
                    .font(.caption.weight(.semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .accessibilityHidden(true)
            }
        }
        .font(.subheadline)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .frame(minHeight: 48)
        .contentShape(Rectangle())
    }

    private var choices: some View {
        VStack(alignment: .leading, spacing: 4) {
            ReachNote(rule.action == "read" ? "Who can read shared data?" : "Who can change or delete shared data?")
            option("invited", visibility == "private" ? "Nobody yet. This starts when you share the app." : "They sign in first.")
            option("owner", rule.action == "read" ? "Nobody else. This can’t take back a copy that someone already read." : "Nobody else.")
            Button { onSave(choice) } label: {
                Text(saving ? "Saving…" : "Save rule").frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(QuestionCardButtonStyle(kind: .primary))
            .disabled(saving || choice == rule.audience)
            .opacity(saving || choice == rule.audience ? 0.5 : 1)
            .accessibilityIdentifier("whoCanReachSave-\(rule.action)")
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 8)
    }

    private func option(_ value: String, _ hint: String) -> some View {
        Button { choice = value } label: {
            HStack(spacing: 10) {
                Image(systemName: choice == value ? "largecircle.fill.circle" : "circle")
                    .foregroundColor(Color(choice == value ? "TextPrimary" : "TextTertiary"))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(WhoCanReachSheet.audience(value, visibility))
                        .font(.subheadline.weight(.medium))
                        .foregroundColor(Color("TextPrimary"))
                    ReachNote(hint)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.vertical, 6)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(saving)
        .accessibilityAddTraits(choice == value ? .isSelected : [])
        .accessibilityIdentifier("whoCanReachChoice-\(rule.action)-\(value)")
    }
}

/// One kind of data: how much there is and the first few field names.
private struct ReachDataBox: View {
    let resource: AppDataAccess.Resource
    @State private var all = false

    private static let fewFields = 3

    var body: some View {
        let (title, icon): (String, String) = {
            switch resource.id {
            case "shared_data": return ("Shared data", "externaldrive")
            case "personal_data": return ("Personal data", "person")
            case "form_answers": return ("Form answers", "doc.text")
            default: return ("Website", "globe")
            }
        }()
        ReachBox {
            ReachTitle(text: title, icon: icon)
            if !line.isEmpty { ReachNote(line) }
            ForEach(Array((all ? resource.fields : Array(resource.fields.prefix(Self.fewFields))).enumerated()), id: \.offset) { _, field in
                Text(field)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            if all && resource.fieldsTruncated { ReachNote("and more") }
            if !all && resource.fields.count > Self.fewFields {
                Button { all = true } label: {
                    Text(resource.fieldsTruncated ? "Show more" : "Show \(resource.fields.count - Self.fewFields) more")
                        .font(.footnote.weight(.medium))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("whoCanReachMore-\(resource.id)")
            }
        }
    }

    private var line: String {
        var facts: [String] = []
        if let entries = resource.entries {
            facts.append(resource.id == "form_answers" ? Self.counted(entries, "answer", "answers") : Self.counted(entries, "entry", "entries"))
        }
        if let people = resource.people, people > 0 { facts.append("from \(Self.counted(people, "person", "people"))") }
        let state = !resource.enabled ? "Off" : resource.id == "site" ? "On" : ""
        return [facts.joined(separator: " "), state].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private static func counted(_ n: Int, _ one: String, _ many: String) -> String { "\(n.formatted()) \(n == 1 ? one : many)" }
}

private struct ReachNote: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct ReachTitle: View {
    let text: String
    let icon: String

    var body: some View {
        Label(text, systemImage: icon)
            .font(.subheadline.weight(.semibold))
            .foregroundColor(Color("TextPrimary"))
    }
}

private struct ReachBox<Content: View>: View {
    var open = false
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 6, content: content)
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(open ? Theme.statusError : Color("BorderSubtle"), lineWidth: 1))
    }
}
