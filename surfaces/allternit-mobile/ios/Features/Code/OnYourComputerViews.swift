import SwiftUI
import UIKit

// MARK: - Terminal previews

/// The status dot's colour for a terminal's state.
private func toneColor(_ tone: TerminalPreview.Tone) -> Color {
    switch tone {
    case .working: return GizziCodeWordmark.coral
    case .waiting: return Theme.statusWarning
    case .idle: return Theme.statusSuccess
    case .done: return Color("TextTertiary")
    }
}

/// The last screen rows of a terminal, monospace and clipped (web TerminalPreview).
struct TerminalPreviewLines: View {
    let rows: [String]
    var fontSize: CGFloat = 11

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                Text(row.isEmpty ? " " : row)
                    .font(.system(size: fontSize, design: .monospaced))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .clipped()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(rows.isEmpty ? "" : "Last lines: \(rows.joined(separator: ". "))")
    }
}

/// The card a terminal / computer session lifts into on press and hold: title and its last screen lines.
struct TerminalHoldPreview: View {
    let title: String
    let rows: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
            if rows.isEmpty {
                Text("Nothing on screen yet.")
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextTertiary"))
            } else {
                TerminalPreviewLines(rows: rows, fontSize: 11.5)
            }
        }
        .padding(16)
        .frame(width: 320, alignment: .topLeading)
        .background(Color("BgPanel"))
        .onAppear { Haptics.light() }
    }
}

/// One Allternit terminal in the Code sessions view: title, folder, status
/// (dot + word read off the screen) and its last rows. `tall` = Grid / Deck card.
struct CodeTerminalPreviewRow: View {
    let terminal: TerminalListItem
    let layout: OverviewLayout
    let onOpen: () -> Void

    var body: some View {
        let status = TerminalPreview.status(terminal)
        let title = TerminalPreview.title(terminal)
        let folder = OnYourComputer.basename(terminal.cwd)
        let detail = [folder, status.agent].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
        let rows = TerminalPreview.rows(terminal.preview, title: terminal.title, max: TerminalPreview.rowCount(layout))
        let card = layout != .list
        Button(action: onOpen) {
            VStack(alignment: .leading, spacing: card ? 8 : 6) {
                HStack(spacing: 8) {
                    Image(systemName: "terminal")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(title)
                            .font(.system(size: card ? 13 : 15, weight: card ? .semibold : .regular))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        if !detail.isEmpty {
                            Text(detail)
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextSecondary"))
                                .lineLimit(1)
                        }
                    }
                    Spacer(minLength: 4)
                    HStack(spacing: 5) {
                        Circle().fill(toneColor(status.tone)).frame(width: 7, height: 7)
                        Text(status.word)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundColor(Color("TextSecondary"))
                    }
                    .accessibilityHidden(true)
                }
                if !rows.isEmpty {
                    TerminalPreviewLines(rows: rows)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .background(Color("BgTertiary").opacity(0.6))
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                }
                if card { Spacer(minLength: 0) }
            }
            .padding(card ? 10 : 0)
            .padding(.vertical, card ? 0 : 8)
            .frame(maxWidth: .infinity, maxHeight: layout == .deck ? .infinity : nil, alignment: .topLeading)
            .background(card ? Color("BgPanel") : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: card ? 14 : 0))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color("BorderSubtle"), lineWidth: card ? 1 : 0))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityLabel([title, detail, status.word].filter { !$0.isEmpty }.joined(separator: ", "))
        .accessibilityHint("Opens this terminal")
        .accessibilityAction(named: "Open terminal", onOpen)
    }
}

// MARK: - On your computer

/// A coding-agent session running outside Allternit (Terminal.app, iTerm2,
/// Ghostty…) with what can be done with it here (web OnThisComputerRows):
/// Move here (always through the confirm sheet on a phone), Open a copy, New
/// session here, and the Move's progress.
struct OnYourComputerRow: View {
    let session: LiveSession
    let store: TerminalSessionsStore
    /// List row, or a Grid / Deck card like the other sessions.
    var layout: OverviewLayout = .list
    /// Opens a terminal by its session id in the Code terminal.
    let onOpenTerminal: (String, String) -> Void

    @ReducedMotion private var reduced
    @State private var confirming = false
    @State private var copiedCommand = false
    @State private var steering = false

    private var statusColor: Color {
        switch session.status {
        case "blocked": return Theme.statusWarning
        case "busy": return GizziCodeWordmark.coral
        case "idle": return Theme.statusSuccess
        default: return Color("TextTertiary")
        }
    }

    private var name: String { OnYourComputer.displayName(session) }

    var body: some View {
        let set = OnYourComputer.rowActions(session.movable, canCopy: session.canCopy)
        let job = store.adoptJobs[session.sessionId]
        let progress = job.flatMap { $0.finished ? nil : OnYourComputer.jobStateText($0.state) }
        let failure = job.flatMap { $0.state == "failed" ? OnYourComputer.moveErrorText(code: $0.code, message: $0.error) : nil }
        let detail = OnYourComputer.bodyLines(session).joined(separator: " · ")

        let model = SessionCardModel(
            runtime: session.harness.lowercased(),
            title: name,
            subtitle: "\(OnYourComputer.harnessName(session.harness)) · \(session.machineName.isEmpty ? "Your computer" : session.machineName)",
            status: OnYourComputer.statusWord(session.status),
            tone: session.status == "busy" ? .working : (session.status == "blocked" ? .waiting : .idle),
            preview: nil,
            chips: SessionCardChips.from(flags: session.carriedFlags)
        )
        SessionCardView(
            model: model,
            layout: layout,
            working: session.status == "busy",
            accent: GizziCodeWordmark.coral,
            title: {
                Text(name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(2)
            },
            menu: { moreMenu(set.actions) },
            footer: {
            VStack(alignment: .leading, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(Array(OnYourComputer.bodyLines(session).enumerated()), id: \.offset) { _, line in
                        Text(line)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                            .truncationMode(.head)
                    }
                }
                    .accessibilityLabel("\(OnYourComputer.harnessName(session.harness)), \(name), \(detail)")

            if OnYourComputer.isBlocked(session) {
                Text("Needs you · \(OnYourComputer.blockedLabel(since: session.blockedSince))")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Theme.statusWarning)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Theme.statusWarning.opacity(0.14))
                    .clipShape(Capsule())
                    .accessibilityIdentifier("onYourComputer-blocked-\(session.sessionId)")
            }
            if set.openElsewhere {
                Text(OnYourComputer.openElsewhereText(session.holders))
                    .font(.system(size: 13))
                    .foregroundColor(Theme.statusWarning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if set.noResume {
                Text("This CLI can't resume a session by id.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextTertiary"))
            }

            if let job, let progress {
                progressLine(progress, job: job)
            } else if let failure {
                failureBox(failure)
            } else if !set.actions.isEmpty {
                actionButtons(set.actions)
            }
            if OnYourComputer.hasTerminal(session) || OnYourComputer.canSteer(session) {
                paneButtons
            }
        }
            }
        )
        .animation(reduced ? nil : .easeOut(duration: 0.2), value: job)
        .sheet(isPresented: $steering) {
            SteerSheet(session: session, name: name, store: store, onDone: { steering = false })
                .presentationDetents([.medium])
                .presentationDragIndicator(.visible)
        }
        .onAppear { openedByPush() }
        .onChange(of: store.pushTarget) { _, _ in openedByPush() }
        .sheet(isPresented: $confirming) {
            MoveConfirmSheet(session: session, onCancel: { confirming = false }, onMove: {
                confirming = false
                Haptics.light()
                Task {
                    _ = await store.startAdopt(session, action: .move, open: { id in onOpenTerminal(id, name) })
                }
            })
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
    }

    /// A blocked push for this row opens its terminal (or the steer sheet when it has none).
    private func openedByPush() {
        guard let target = store.pushTarget, store.session(for: target)?.sessionId == session.sessionId else { return }
        store.pushTarget = nil
        if let id = session.terminalId, !id.isEmpty {
            onOpenTerminal(id, name)
        } else if OnYourComputer.canSteer(session) {
            steering = true
        }
    }

    private var paneButtons: some View {
        HStack(spacing: 8) {
            if let id = session.terminalId, !id.isEmpty {
                Button(action: { Haptics.light(); onOpenTerminal(id, name) }) {
                    Text("Open")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("BgPrimary"))
                        .padding(.horizontal, 12)
                        .frame(minHeight: 36)
                        .background(Color("TextPrimary"))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open: \(name)")
            }
            if OnYourComputer.canSteer(session) {
                Button(action: { steering = true }) {
                    Text("Steer")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 12)
                        .frame(minHeight: 36)
                        .background(Color("BgTertiary"))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Steer: \(name)")
            }
        }
    }

    private func actionButtons(_ actions: [OnYourComputer.RowAction]) -> some View {
        let pending = store.pending[session.sessionId]
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(actions, id: \.self) { action in
                    let primary = action == .move || action == .moveWhenIdle
                    Button(action: { run(action) }) {
                        HStack(spacing: 5) {
                            if pending == action {
                                ProgressView().controlSize(.mini)
                            }
                            Text(pending == action ? "Opening…" : action.label)
                                .font(.system(size: 13, weight: .semibold))
                        }
                        .foregroundColor(primary ? Color("BgPrimary") : Color("TextPrimary"))
                        .padding(.horizontal, 12)
                        .frame(minHeight: 36)
                        .background(primary ? Color("TextPrimary") : Color("BgTertiary"))
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(pending != nil)
                    .accessibilityLabel("\(action.label): \(name)")
                }
            }
        }
    }

    /// The visible ⋯ on the card: the same actions as the buttons below.
    private func moreMenu(_ actions: [OnYourComputer.RowAction]) -> some View {
        Menu {
            ForEach(actions, id: \.self) { action in
                Button(action.label) { run(action) }
            }
            if let id = session.terminalId, !id.isEmpty {
                Button("Open") { Haptics.light(); onOpenTerminal(id, name) }
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 13, weight: .bold))
                .foregroundColor(Color("TextTertiary"))
                .frame(width: 28, height: 28)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("More for \(name)")
    }

    private func run(_ action: OnYourComputer.RowAction) {
        switch action {
        case .move, .moveWhenIdle:
            // Eoj's rule: on a phone a Move always goes through the confirm sheet.
            confirming = true
        case .copy, .new:
            Haptics.light()
            Task {
                if let id = await store.startAdopt(session, action: action, open: nil) {
                    onOpenTerminal(id, name)
                }
            }
        }
    }

    private func progressLine(_ text: String, job: AdoptJob) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(text)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                Spacer()
                if job.state == "waiting_idle" {
                    Button("Cancel") { Task { await store.cancelAdopt(session) } }
                        .font(.system(size: 13, weight: .semibold))
                        .frame(minHeight: 36)
                        .accessibilityLabel("Cancel moving \(name)")
                }
            }
            if let notice = job.notice {
                Text(notice)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
            }
        }
        .accessibilityElement(children: .contain)
    }

    private func failureBox(_ failure: OnYourComputer.MoveErrorText) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top) {
                Text(failure.text)
                    .font(.system(size: 13))
                    .foregroundColor(Theme.statusError)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                Button(action: { store.dismissJob(session.sessionId) }) {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(Color("TextTertiary"))
                        .frame(width: 32, height: 32)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss")
            }
            if let command = failure.command {
                if let cwd = failure.cwd {
                    Text("In \(cwd):")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                }
                HStack(alignment: .top, spacing: 8) {
                    Text(command)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button(copiedCommand ? "Copied" : "Copy") {
                        UIPasteboard.general.string = command
                        copiedCommand = true
                        Haptics.light()
                    }
                    .font(.system(size: 13, weight: .semibold))
                    .frame(minHeight: 32)
                    .accessibilityLabel(copiedCommand ? "Copied" : "Copy the command")
                }
                .padding(8)
                .background(Color("BgTertiary"))
                .clipShape(RoundedRectangle(cornerRadius: 8))
            }
        }
    }
}

/// "Keeps: --model opus --dangerously-skip-permissions" as small monospace chips.
struct FlowChips: View {
    let label: String
    let chips: [String]

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                Text(label)
                    .font(.system(size: 11))
                    .foregroundColor(Color("TextTertiary"))
                ForEach(Array(chips.enumerated()), id: \.offset) { _, chip in
                    Text(chip)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 2)
                        .background(Color("BgTertiary"))
                        .clipShape(RoundedRectangle(cornerRadius: 4))
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(label) \(chips.joined(separator: " "))")
    }
}

/// The Move confirm (web MoveConfirmSheet): what Move runs, the flags it
/// keeps, and what happens to the old window, with Move / Cancel.
struct MoveConfirmSheet: View {
    let session: LiveSession
    let onCancel: () -> Void
    let onMove: () -> Void

    var body: some View {
        let name = OnYourComputer.displayName(session)
        let holder = session.holders.first
        let holderText = holder.map { OnYourComputer.holderLabel(app: $0.app, pid: $0.pid) } ?? session.pid.map { "pid \($0)" }
        let whenIdle = session.movable == "busy"
        let command = OnYourComputer.moveCommandLine(session.moveCommand)
        let flags = OnYourComputer.flagChips(session.carriedFlags)
        VStack(alignment: .leading, spacing: 14) {
            Text("Move \(name) here?")
                .font(.system(size: 18, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .accessibilityAddTraits(.isHeader)
            if let command {
                ScrollView(.horizontal, showsIndicators: false) {
                    Text(command)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                        .padding(10)
                }
                .background(Color("BgTertiary"))
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .accessibilityLabel("Command: \(command)")
            }
            if !flags.isEmpty {
                FlowChips(label: "Keeps:", chips: flags)
            }
            Text(OnYourComputer.confirmText(app: holder?.app, holder: holderText, whenIdle: whenIdle))
                .font(.system(size: 14))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                Button(action: onCancel) {
                    Text("Cancel")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Color("BgTertiary"))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                Button(action: onMove) {
                    Text(whenIdle ? "Move when idle" : "Move")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Color("TextPrimary"))
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(whenIdle ? "Move \(name) when idle" : "Move \(name) here")
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color("BgPrimary").ignoresSafeArea())
    }
}


/// A short message to a pane's CLI: typed into its terminal, or delivered
/// through the Factory inbox, by the row's `steer` route.
struct SteerSheet: View {
    let session: LiveSession
    let name: String
    let store: TerminalSessionsStore
    let onDone: () -> Void

    @State private var text = ""
    @State private var sending = false
    @State private var error: String?
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Steer \(name)")
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            Text(session.steer == "terminal" ? "Sent to its terminal as typed text." : "Delivered to its inbox.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
            TextField("Say what it should do next", text: $text, axis: .vertical)
                .lineLimit(1...5)
                .focused($focused)
                .padding(10)
                .background(Color("BgTertiary"))
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityIdentifier("steer-field")
            if let error {
                Text(error).font(.system(size: 13)).foregroundColor(Theme.statusError)
            }
            HStack {
                Button("Cancel", action: onDone).frame(minHeight: 44)
                Spacer()
                Button(action: send) {
                    HStack(spacing: 6) {
                        if sending { ProgressView().controlSize(.mini) }
                        Text("Send").font(.system(size: 15, weight: .semibold))
                    }
                    .padding(.horizontal, 16)
                    .frame(minHeight: 44)
                }
                .disabled(sending || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            Spacer(minLength: 0)
        }
        .padding(16)
        .onAppear { focused = true }
    }

    private func send() {
        sending = true
        error = nil
        Task {
            let failure = await store.steer(session, text: text)
            sending = false
            if let failure { error = failure } else { Haptics.light(); onDone() }
        }
    }
}
