import SwiftUI

// A bot computer's setup, opened from its Computer screen (Android twin: BotComputerSetup.kt): what it is, the coding
// agents signed in on it, when it sleeps, its last copy and the way back to one. Signing in and erasing already have a
// home, so those rows link to it.

enum ComputerSetup {
    /// Your own machine: it can't be put to sleep or copied from here. `host` runs the service itself, `fabric` is paired.
    static let ownProviders: Set<String> = ["host", "fabric"]

    static let sleepChoices: [(secs: Int?, name: String)] = [
        (15 * 60, "After 15 minutes"),
        (30 * 60, "After 30 minutes"),
        (3600, "After 1 hour"),
        (4 * 3600, "After 4 hours"),
        (24 * 3600, "After 24 hours"),
        (nil, "Never"),
    ]

    /// The computer a bot's desktop runs on, by its own id only. Going back to a copy replaces a disk, so no match means
    /// no computer, never the nearest one.
    static func computer(behind sandboxId: String?, in rows: [ComputerRecord]) -> ComputerRecord? {
        guard let sandboxId, !sandboxId.isEmpty else { return nil }
        return rows.first { $0.nativeId == sandboxId }
    }

    static func sleepName(_ secs: Int?) -> String {
        sleepChoices.first { $0.secs == secs }?.name ?? "After \((secs ?? 0) / 60) minutes"
    }

    /// Some servers send UTC without a zone, or a space instead of the T.
    static func date(_ raw: String) -> Date? {
        var text = raw.replacingOccurrences(of: " ", with: "T")
            .replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression)
        if text.range(of: #"(Z|[+-]\d{2}:?\d{2})$"#, options: .regularExpression) == nil { text += "Z" }
        return ISO8601DateFormatter().date(from: text)
    }

    /// "today, 3:04 PM" or "Dec 3, 3:04 PM".
    static func copyWhen(_ raw: String, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        guard let date = date(raw) else { return raw }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = timeZone
        formatter.dateFormat = calendar.isDate(date, inSameDayAs: now) ? "'today', h:mm a" : "MMM d, h:mm a"
        return formatter.string(from: date)
    }

    static func describe(_ computer: ComputerRecord) -> String {
        func gb(_ mb: Int) -> String { "\(Int((Double(mb) / 1024).rounded()))\u{00A0}GB" }
        let names = ["linux": "Linux", "macos": "macOS", "windows": "Windows", "ubuntu": "Ubuntu", "android": "Android"]
        var parts: [String] = []
        if let os = computer.os, !os.isEmpty { parts.append(names[os.lowercased()] ?? os) }
        if let cores = computer.cpuCores, cores > 0 { parts.append("\(cores) cores") }
        if let memory = computer.memoryMb, memory > 0 { parts.append("\(gb(memory))\u{00A0}memory") }
        if let disk = computer.diskMb, disk > 0 { parts.append("\(gb(disk))\u{00A0}disk") }
        return parts.joined(separator: " · ")
    }

    /// A server fault shows `fallback`; anything else says what the server said.
    static func errorText(_ error: Error, fallback: String) -> String {
        if case APIError.httpError(let status, _) = error, status >= 500 { return fallback }
        return plainErrorText(error, fallback: fallback)
    }
}

/// What came back after asking for a copy, or to go back to one.
enum ComputerCopyAnswer: Equatable, Sendable {
    case done
    /// Not done, with the server's reason when it gave one.
    case refused(String?)
    /// No real answer: the computer may still have done it.
    case unknown

    /// Only the server's own yes is a yes. A 5xx can come from a server in between that gave up waiting.
    static func read(status: Int?, data: Data) -> ComputerCopyAnswer {
        struct Body: Decodable { let success: Bool }
        guard let status else { return .unknown }
        if (200...299).contains(status) {
            return (try? JSONDecoder().decode(Body.self, from: data))?.success == true ? .done : .unknown
        }
        guard (400...499).contains(status), status != 408 else { return .unknown }
        return .refused(APIError.httpError(statusCode: status, message: APIErrorBody.parse(data).calmMessage).errorDescription)
    }
}

/// Making a copy and going back to one. One at a time per computer, and it runs on when the sheet closes, so a sheet
/// opened again shows it still running instead of sending another.
@MainActor
final class ComputerCopyRunner: ObservableObject {
    static let shared = ComputerCopyRunner()

    enum Kind { case copy, goBack }
    struct State {
        var busy: Kind? = nil
        var error: String? = nil
        var notice: String? = nil
        /// Finished requests. A list of copies read before the last one is out of date.
        var done = 0
    }

    @Published private var states: [String: State] = [:]

    func state(_ id: String) -> State { states[id] ?? State() }

    /// Called when the sheet closes, so an answer that comes in while it is closed is still shown next time.
    func clearAnswer(_ id: String) {
        guard let state = states[id], state.busy == nil else { return }
        states[id] = State(done: state.done)
    }

    func makeCopy(_ id: String) {
        run(id, .copy, notice: "Copy made.", fallback: "Couldn’t make a copy. Try again.",
            lost: "The connection dropped before Allternit answered. The copy may still be made. Check Last copy before you try again.") {
            await BotModeClient.shared.makeCopy(computerId: id)
        }
    }

    func goBack(_ id: String, to copy: ComputerCopy, botId: String) {
        run(id, .goBack, notice: "Back to the copy from \(ComputerSetup.copyWhen(copy.createdAt)).",
            fallback: "Couldn’t go back to that copy. Try again.",
            lost: "The connection dropped before Allternit answered. The computer may already be back at that copy. Look at its screen before you try again.") {
            let answer = await BotModeClient.shared.goBack(computerId: id, copyId: copy.id)
            BotDesktopStore.shared.refresh(botId: botId)
            return answer
        }
    }

    private func run(_ id: String, _ kind: Kind, notice: String, fallback: String, lost: String,
                     send: @escaping @MainActor () async -> ComputerCopyAnswer) {
        let before = state(id)
        guard before.busy == nil else { return }
        states[id] = State(busy: kind, done: before.done)
        Task {
            var after = State(done: before.done + 1)
            switch await send() {
            case .done: after.notice = notice
            case .refused(let reason): after.error = reason ?? fallback
            case .unknown: after.error = lost
            }
            states[id] = after
        }
    }
}

struct ComputerSetupSheet: View {
    let computer: ComputerRecord
    let bot: AgentRecord
    let onChanged: (ComputerRecord) -> Void
    /// Reads the computer again, after its own page was open.
    let reload: @MainActor () async -> Void

    private enum Copies {
        case list([ComputerCopy])
        /// This server or this computer has no copies.
        case unsupported
        case failed(String)
    }

    private struct SignIn: Identifiable {
        let entry: ConnEntry
        let signedIn: Bool
        var id: String { entry.id }
    }

    @ObservedObject private var runner = ComputerCopyRunner.shared
    @Environment(\.dismiss) private var dismiss
    /// Only for the computer the app is running on, the only one whose sign-ins it can see.
    @State private var signIns: [SignIn] = []
    /// A cloud computer's own page in Computers, where it can be erased.
    @State private var page: ACIComputersClient.ConsoleComputer? = nil
    @State private var pageOpen = false
    @State private var connectionsOpen = false
    @State private var savingSleep = false
    @State private var sleepError: String? = nil
    @State private var read: (done: Int, copies: Copies)? = nil
    @State private var attempt = 0
    @State private var picked: String? = nil

    private var own: Bool { ComputerSetup.ownProviders.contains(computer.provider) }
    /// A computer several bots share has no bot on its row.
    private var shared: Bool { computer.botId != bot.id }
    private var work: ComputerCopyRunner.State { runner.state(computer.id) }
    /// Nil until the copies are read again after each request, so nothing is offered from an old list.
    private var copies: Copies? { read?.done == work.done ? read?.copies : nil }
    private var unsupported: Bool {
        if case .unsupported = copies { return true }
        return false
    }
    private var list: [ComputerCopy]? {
        if case .list(let rows) = copies { return rows }
        return nil
    }
    private var lastCopy: String {
        guard let list else { return "Checking…" }
        guard let last = list.first else { return "No copy yet. Make one before a big change." }
        return "From \(ComputerSetup.copyWhen(last.createdAt))."
    }

    var body: some View {
        NavigationStack {
            List {
                Section { header }
                if !signIns.isEmpty { signInSection }
                if !own {
                    sleepSection
                    startOverSection
                }
            }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .accessibilityIdentifier("computerSetup")
            .navigationTitle("Setup")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }.accessibilityIdentifier("computerSetupDone")
                }
            }
        }
        .task(id: computer.id) { await readExtras() }
        .task(id: [work.done, attempt]) { await readCopies() }
        .onDisappear { runner.clearAnswer(computer.id) }
        .sheet(isPresented: $connectionsOpen, onDismiss: { Task { await readExtras() } }) {
            NavigationStack { ConnectionsSettingsView() }
        }
        .sheet(isPresented: $pageOpen, onDismiss: { Task { await reload() } }) {
            if let page { ACIConsoleDetailView(computer: page) }
        }
    }

    private func readExtras() async {
        let ids = [computer.id, computer.nativeId].compactMap { $0 }
        guard let row = try? await ACIComputersClient.shared.listConsole().first(where: { row in ids.contains { row.matches($0) } }) else { return }
        page = row.kind == "cloud" ? row : nil
        guard let runtime = row.runtimeId, await RuntimeRelayStore.shared.resolveActiveRuntimeId() == runtime,
              let rows = try? await ConnectionsClient.list(.runtime(runtime)) else {
            signIns = []
            return
        }
        signIns = rows.compactMap { row in
            guard let entry = ConnectionsCatalog.entry(row.id), entry.group == .tools else { return nil }
            return SignIn(entry: entry, signedIn: row.state == .on)
        }
    }

    private func readCopies() async {
        guard !own else { return }
        let done = work.done
        read = nil
        let copies: Copies
        do {
            copies = .list(try await BotModeClient.shared.copies(computerId: computer.id))
        } catch APIError.httpError(let status, let message)
            where [400, 404, 405, 409, 501].contains(status)
                && !APIError.httpError(statusCode: status, message: message).isComputeGateRefusal {
            copies = .unsupported
        } catch {
            copies = .failed(ComputerSetup.errorText(error, fallback: "Couldn’t load this computer’s copies."))
        }
        guard !Task.isCancelled else { return }
        read = (done, copies)
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: 12) {
            Image(systemName: own ? "laptopcomputer" : "cloud")
                .font(.title3)
                .foregroundColor(Color("TextPrimary"))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(computer.name.isEmpty ? "Computer" : computer.name)
                    .font(.headline)
                    .foregroundColor(Color("TextPrimary"))
                let details = ComputerSetup.describe(computer)
                if !details.isEmpty { detail(details) }
                if !own { detail(shared ? "Shared by your bots" : "\(bot.botDisplayName) uses it") }
            }
            Spacer(minLength: 0)
            HStack(spacing: 6) {
                Circle().fill(status.color).frame(width: 8, height: 8).accessibilityHidden(true)
                Text(status.name).font(.footnote).foregroundColor(Color("TextPrimary"))
            }
        }
    }

    private var status: (name: String, color: Color) {
        switch computer.status {
        case "running": return ("Running", Theme.statusSuccess)
        case "creating": return ("Setting up", Theme.statusWarning)
        case "error": return ("Error", Theme.statusError)
        case "deleted": return ("Deleted", Color("TextTertiary"))
        default: return ("Stopped", Color("TextTertiary"))
        }
    }

    // MARK: Agents signed in

    private var signInSection: some View {
        Section {
            ForEach(signIns) { agent in
                HStack(spacing: 12) {
                    ConnLogoView(logo: agent.entry.logo, name: agent.entry.name, size: 28)
                    Text(agent.entry.name).foregroundColor(Color("TextPrimary"))
                    Spacer()
                    if agent.signedIn {
                        detail("Signed in")
                    } else {
                        Button("Sign in") { connectionsOpen = true }
                            .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                            .accessibilityIdentifier("computerSetupSignIn_\(agent.entry.id)")
                    }
                }
                .frame(minHeight: 44)
            }
        } header: {
            Text("Agents signed in").accessibilityIdentifier("computerSetupAgents")
        }
    }

    // MARK: Sleep

    private var sleepSection: some View {
        Section {
            row("Sleep when idle", "Files and sign-ins stay. Start it again from its screen.") {
                choice("Sleep when idle", savingSleep ? "Saving…" : ComputerSetup.sleepName(computer.idleTimeoutSecs)) {
                    ForEach(ComputerSetup.sleepChoices, id: \.name) { option in
                        Button(option.name) { setSleep(option.secs) }
                    }
                }
                .disabled(savingSleep)
                .accessibilityIdentifier("computerSetupSleepChoice")
            }
            if let sleepError { SetupLine(text: sleepError, isError: true) }
        } header: {
            Text("Sleep").accessibilityIdentifier("computerSetupSleep")
        }
    }

    private func setSleep(_ secs: Int?) {
        guard secs != computer.idleTimeoutSecs, !savingSleep else { return }
        savingSleep = true
        sleepError = nil
        Task {
            defer { savingSleep = false }
            do {
                try await BotModeClient.shared.setIdleTimeout(computerId: computer.id, secs: secs)
                var changed = computer
                changed.idleTimeoutSecs = secs
                onChanged(changed)
            } catch APIError.httpError(409, _) {
                sleepError = "This computer is still being set up. Try again in a few minutes."
            } catch {
                sleepError = ComputerSetup.errorText(error, fallback: "Couldn’t save the sleep setting. Try again.")
            }
        }
    }

    // MARK: Start over

    @ViewBuilder
    private var startOverSection: some View {
        if !unsupported || page != nil || work.error != nil || work.notice != nil {
            Section {
                if !unsupported { copyRows }
                if let error = work.error { SetupLine(text: error, isError: true) }
                if let notice = work.notice { SetupLine(text: notice, isError: false) }
                if page != nil {
                    row("Erase this computer", "Deletes every file and sign-in. It’s in this computer’s settings.") {
                        Button("Open") { pageOpen = true }
                            .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                            .accessibilityIdentifier("computerSetupErase")
                    }
                }
            } header: {
                Text("Start over").accessibilityIdentifier("computerSetupStartOver")
            }
        }
    }

    @ViewBuilder
    private var copyRows: some View {
        if case .failed(let problem) = copies {
            row("Last copy", problem) {
                Button("Try again") { attempt += 1 }
                    .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                    .accessibilityIdentifier("computerSetupCopiesRetry")
            }
        } else {
            let busy = work.busy != nil
            row("Last copy", lastCopy) {
                Button(work.busy == .copy ? "Making a copy…" : "Make a copy") {
                    picked = nil
                    runner.makeCopy(computer.id)
                }
                .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                .disabled(busy || list == nil)
                .opacity(busy || list == nil ? 0.45 : 1)
                .accessibilityIdentifier("computerSetupMakeCopy")
            }
            if let list, let chosen = list.first(where: { $0.id == picked }) ?? list.first {
                goBackRow(chosen, from: list, busy: busy)
            }
        }
    }

    private func goBackRow(_ chosen: ComputerCopy, from list: [ComputerCopy], busy: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            label("Go back", "Restores the copy from \(ComputerSetup.copyWhen(chosen.createdAt)). Changes since then are lost\(shared ? ", for every bot on this computer" : "").")
            if list.count > 1 {
                choice("Copy to go back to", capitalized(ComputerSetup.copyWhen(chosen.createdAt))) {
                    ForEach(list) { copy in
                        Button(capitalized(ComputerSetup.copyWhen(copy.createdAt))) { picked = copy.id }
                    }
                }
                .disabled(busy)
                .accessibilityIdentifier("computerSetupCopyChoice")
            }
            ACIHoldButton(title: work.busy == .goBack ? "Going back…" : "Hold to go back", danger: true, disabled: busy) {
                runner.goBack(computer.id, to: chosen, botId: bot.id)
            }
            .accessibilityIdentifier("computerSetupGoBack")
        }
        .padding(.vertical, 4)
    }

    // MARK: Pieces

    private func capitalized(_ text: String) -> String { text.prefix(1).uppercased() + text.dropFirst() }

    private func detail(_ text: String) -> some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func label(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
            detail(text)
        }
    }

    private func row(_ title: String, _ text: String, @ViewBuilder control: () -> some View) -> some View {
        HStack(spacing: 12) {
            label(title, text)
            Spacer(minLength: 0)
            control()
        }
        .frame(minHeight: 44)
    }

    /// The value and a caret; a tap lists the choices.
    private func choice(_ name: String, _ value: String, @ViewBuilder options: () -> some View) -> some View {
        Menu(content: options) {
            HStack(spacing: 6) {
                Text(value).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                Image(systemName: "chevron.down").font(.caption2).foregroundColor(Color("TextSecondary"))
            }
            .padding(.horizontal, 14)
            .frame(minHeight: 44)
            .background(Color("FillNeutral"), in: Capsule())
        }
        .accessibilityLabel("\(name): \(value)")
    }
}

/// How the last request went, read out when it changes.
private struct SetupLine: View {
    let text: String
    let isError: Bool

    var body: some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(isError ? Theme.statusError : Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
            .task(id: text) { UIAccessibility.post(notification: .announcement, argument: text) }
    }
}
