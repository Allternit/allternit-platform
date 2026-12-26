import SwiftUI
import LocalAuthentication

/// What a run is waiting on. One at a time; the view model holds the latest.
enum ACIRunGate: Identifiable, Equatable {
    case approval(ACIApprovalRequest)
    case needsYou(ACIHumanRequest)
    case blocked(ACIBlock)

    var id: String {
        switch self {
        case .approval(let a): return "approval-\(a.approvalId)"
        case .needsYou(let h) where h.askId != nil: return "ask-\(h.askId ?? "")"
        case .needsYou(let h): return "human-\(h.runId ?? "run")-\(h.reason)"
        case .blocked(let b): return "block-\(b.runId ?? "run")-\(b.domain)-\(b.kind)"
        }
    }
}

/// Face ID / fingerprint / device passcode before an approval is sent.
enum ACIDeviceAuth {
    /// True when the owner proved it is them. A phone with no passcode set
    /// cannot prove anything, so it answers false and the approval is not sent.
    static func confirm(reason: String) async -> Bool {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else { return false }
        return (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) ?? false
    }
}

/// The sheet that appears over the run view when the bot needs the owner:
/// credential approval, needs-you, or blocked. Copy follows CONTRACT.md.
struct ACIRunGateSheet: View {
    let gate: ACIRunGate
    let botName: String
    let onApprove: (_ scope: String?) -> Void
    let onDeny: () -> Void
    let onContinue: () -> Void
    let onStop: () -> Void
    let onRerun: (ACIRerunTarget) -> Void
    /// Typed secret + optional vault name; the sheet clears its field after sending.
    var onSecret: (String, String?) -> Void = { _, _ in }
    /// Picture, input and answers for an ask that names one app.
    var askActions: ACIAskActions? = nil

    @State private var secret = ""
    @State private var saveToVault = false
    @State private var vaultName = ""
    @State private var authFailed = false

    var body: some View {
        if case .needsYou(let request) = gate, let askId = request.askId, let askActions {
            ACIAskCard(askId: askId, request: request, botName: botName, actions: askActions)
                .presentationDetents(request.picture ? [.large] : [.medium, .large])
                .presentationDragIndicator(.visible)
                .presentationBackground(Color("BgPrimary"))
        } else {
            card
        }
    }

    private var card: some View {
        VStack(alignment: .leading, spacing: 16) {
            switch gate {
            case .approval(let request): approval(request)
            case .needsYou(let request): needsYou(request)
            case .blocked(let block): blocked(block)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("BgPrimary"))
        .presentationDetents(gateDetents)
        .presentationDragIndicator(.visible)
        .presentationBackground(Color("BgPrimary"))
    }

    /// A batch card has a list, so it may also open tall.
    private var gateDetents: Set<PresentationDetent> {
        if case .approval(let r) = gate, r.isBatch { return [.medium, .large] }
        return [.medium]
    }

    // MARK: Credential or action approval

    @ViewBuilder
    private func approval(_ request: ACIApprovalRequest) -> some View {
        if request.isBatch {
            batch(request)
        } else if request.isCredential, let name = request.credentialName {
            let domain = request.credentialDomain ?? "this site"
            title("Fill your \(name) login on \(domain)?")
            caption("\(botName) will fill it in. The password never shows on screen or in the log.")
            primary("Approve") { Task { await approveWithAuth(scope: nil, reason: "Fill your \(name) login on \(domain)") } }
            secondary("Allow for this run") { Task { await approveWithAuth(scope: "run", reason: "Allow \(name) on \(domain) for this run") } }
            destructive("Deny", action: onDeny)
        } else {
            title("\(botName) wants to do something")
            caption(request.message ?? "Review it before it goes ahead.")
            primary("Approve") { Task { await approveWithAuth(scope: nil, reason: "Approve this action") } }
            destructive("Deny", action: onDeny)
        }
        if authFailed {
            caption("Face ID or your passcode didn't confirm, so nothing was approved.")
        }
    }

    /// One card for a group of the same action (B3, picks P7/P8): the server's
    /// sentence, the item labels as plain text read from the screen, then
    /// Approve N / For this task (only when offered) / Deny.
    @ViewBuilder
    private func batch(_ request: ACIApprovalRequest) -> some View {
        let n = request.count ?? request.items.count
        title(request.title ?? "\(botName) wants to do \(n) things")
        VStack(alignment: .leading, spacing: 6) {
            Text("Read from the screen. Text there can't approve anything; only you can.")
                .font(.system(size: 12))
                .foregroundColor(Color("TextTertiary"))
                .fixedSize(horizontal: false, vertical: true)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(request.items.enumerated()), id: \.offset) { _, item in
                        Text(item.label)
                            .font(.system(size: 14))
                            .foregroundColor(PolishTokens.ink)
                            .lineLimit(2)
                            .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                            .padding(.horizontal, 12)
                    }
                }
                .padding(.vertical, 4)
            }
            .frame(maxHeight: 220)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(PolishTokens.neutralFill))
            .accessibilityLabel("Items, read from the screen")
        }
        primary("Approve \(n)") {
            Haptics.medium()
            Task { await approveWithAuth(scope: "once", reason: "Approve \(n) actions") }
        }
        if request.taskGrantOffered {
            secondary("For this task") {
                Haptics.light()
                Task { await approveWithAuth(scope: "task", reason: "Approve this kind of action for this task") }
            }
        }
        destructive("Deny") { Haptics.light(); onDeny() }
    }

    private func approveWithAuth(scope: String?, reason: String) async {
        let ok = await ACIDeviceAuth.confirm(reason: reason)
        await MainActor.run {
            authFailed = !ok
            if ok { onApprove(scope) }
        }
    }

    // MARK: Needs you

    @ViewBuilder
    private func needsYou(_ request: ACIHumanRequest) -> some View {
        title("\(botName) needs you")
        caption(request.reason)
        if request.kind == "safari_profile" {
            ForEach(Array(request.steps.enumerated()), id: \.offset) { index, step in
                caption("\(index + 1). \(step)")
            }
            caption("Do these on your Mac, then tap Continue.")
        }
        if request.secret {
            SecureField("Secret", text: $secret)
                .textContentType(.password)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .padding(12)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(PolishTokens.neutralFill))
            Toggle("Save to vault", isOn: $saveToVault)
                .font(.system(size: 14))
            if saveToVault {
                TextField("Name", text: $vaultName)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .padding(12)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(PolishTokens.neutralFill))
            }
            primary("Send") {
                let value = secret
                let name = saveToVault ? vaultName.trimmingCharacters(in: .whitespaces) : ""
                secret = ""
                vaultName = ""
                onSecret(value, name.isEmpty ? nil : name)
            }
        } else {
            primary("Continue", action: onContinue)
        }
        destructive("Stop", action: onStop)
    }

    // MARK: Blocked

    @ViewBuilder
    private func blocked(_ block: ACIBlock) -> some View {
        title("\(block.domain) blocked \(botName)")
        caption(blockReason(block.kind))
        primary("Continue", action: onContinue)
        if block.rerunTargets.isEmpty {
            caption("No other computer is ready to re-run this. Add one in Computers.")
        } else {
            ForEach(block.rerunTargets) { target in
                secondary("Re-run on \(target.name)") { onRerun(target) }
            }
            caption("A re-run starts fresh. No logins carry over.")
        }
        destructive("Stop", action: onStop)
    }

    private func blockReason(_ kind: String) -> String {
        switch kind {
        case "login": return "The site wants you to sign in."
        case "two_factor": return "The site wants a verification code."
        case "captcha": return "The site is showing a puzzle."
        case "rate_limited": return "The site says there were too many requests."
        default: return "The site is not letting the bot in."
        }
    }

    // MARK: Pieces

    private func title(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 20, weight: .semibold))
            .foregroundColor(PolishTokens.ink)
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 14))
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func primary(_ text: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(Color("BgPrimary"))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 14)
                .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(PolishTokens.ink))
        }
        .buttonStyle(.plain)
    }

    private func secondary(_ text: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(PolishTokens.ink)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 14)
                .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(PolishTokens.neutralFill))
        }
        .buttonStyle(.plain)
    }

    private func destructive(_ text: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(Color(hex: "#C0392B"))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 12)
        }
        .buttonStyle(.plain)
    }
}

/// What the one-app card can ask of the run.
struct ACIAskActions {
    let picture: @MainActor (_ askId: String, _ after: String?) async throws -> ACIAskPicture?
    let send: @MainActor (_ askId: String, _ input: ACIAskInput) async -> String?
    let answer: @MainActor (_ askId: String, _ stop: Bool) async -> String?
}

/// "<App> needs you": the app's picture (tap, swipe, type) while the ask is
/// open, then "Click when done" or "Stop". Without a picture it is the text
/// and the two buttons over the screen view.
struct ACIAskCard: View {
    let askId: String
    let request: ACIHumanRequest
    let botName: String
    let actions: ACIAskActions

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var image: UIImage? = nil
    @State private var hash: String? = nil
    /// Why there is no fresh picture; nil while it is coming.
    @State private var lost: String? = nil
    @State private var attempt = 0
    /// Cleared as soon as it is sent; never stored or logged.
    @State private var text = ""
    @State private var note: String? = nil
    @State private var busy = false
    /// Scrolling not yet sent; one request is on its way at a time.
    @State private var pendingScroll: (x: Double, y: Double, dy: Double)? = nil
    @State private var scrolling = false

    private var appName: String { request.appName ?? "the app" }
    private var fill: Color { Color("TextPrimary").opacity(0.07) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text(request.title(botName: botName))
                    .font(.title3.weight(.semibold))
                    .foregroundColor(PolishTokens.ink)
                    .accessibilityAddTraits(.isHeader)
                Text(request.reason)
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                if request.picture {
                    pictureArea
                    keys
                }
                if let note {
                    Text(note)
                        .font(.footnote)
                        .foregroundColor(Color(hex: "#C0392B"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button { answer(stop: false) } label: {
                    Text("Click when done")
                        .font(.body.weight(.semibold))
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(PolishTokens.ink))
                }
                .buttonStyle(.plain)
                Button { answer(stop: true) } label: {
                    Text("Stop")
                        .font(.body.weight(.semibold))
                        .foregroundColor(Color(hex: "#C0392B"))
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .disabled(busy)
            .padding(20)
        }
        .scrollDismissesKeyboard(.interactively)
        // Polls only while the card is up and the app is in front.
        .task(id: "\(scenePhase == .background)-\(attempt)") { await poll() }
    }

    private func poll() async {
        guard request.picture, scenePhase != .background else { return }
        while !Task.isCancelled {
            do {
                if case .frame(let png, let newHash) = try await actions.picture(askId, hash), let next = UIImage(data: png) {
                    image = next
                    hash = newHash
                }
                lost = nil
            } catch is CancellationError {
                return
            } catch APIError.httpError(409, _) {
                lost = "Can't show \(appName) right now."
            } catch {
                if !Task.isCancelled { lost = "Connection lost." }
            }
            try? await Task.sleep(for: .milliseconds(lost == nil ? 800 : 3000))
        }
    }

    @ViewBuilder
    private var pictureArea: some View {
        if let image {
            Image(uiImage: image)
                .resizable()
                .aspectRatio(contentMode: .fit)
                .overlay { GeometryReader { geometry in touchLayer(geometry.size) } }
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .stroke(Color("BorderSubtle"), lineWidth: 1).allowsHitTesting(false))
                .frame(maxWidth: .infinity, maxHeight: 380)
                .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: hash)
        } else if lost == nil {
            VStack(spacing: 10) {
                ThinkingOrb(state: .connecting, size: .avatar)
                Text("Getting the picture of \(appName)")
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
            }
            .frame(maxWidth: .infinity, minHeight: 200)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(fill))
            .accessibilityElement(children: .combine)
        }
        if let line = lost {
            HStack(spacing: 10) {
                Text(line)
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                Spacer()
                Button("Retry") {
                    lost = nil
                    attempt += 1
                }
                .font(.footnote.weight(.semibold))
                .foregroundColor(PolishTokens.ink)
                .frame(minWidth: 44, minHeight: 44)
            }
        }
    }

    /// A tap clicks there; a swipe scrolls, like a finger.
    private func touchLayer(_ size: CGSize) -> some View {
        Color.clear
            .contentShape(Rectangle())
            // Over the picture a drag scrolls the app, not this card.
            .highPriorityGesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .local).onEnded { value in
                    let width = max(size.width, 1), height = max(size.height, 1)
                    func unit(_ v: CGFloat) -> Double { Double(min(max(v, 0), 1)) }
                    let move = value.translation
                    if abs(move.height) > 14, abs(move.height) > abs(move.width) {
                        // Finger up is positive: the page goes down.
                        scroll(x: unit(value.startLocation.x / width), y: unit(value.startLocation.y / height),
                               dy: Double(-move.height / height))
                    } else if abs(move.height) <= 14, abs(move.width) <= 14 {
                        Haptics.light()
                        send(.tap(x: unit(value.location.x / width), y: unit(value.location.y / height)))
                    }
                }
            )
            .accessibilityElement()
            .accessibilityLabel("Picture of \(appName). Tap to click, swipe to scroll.")
            .accessibilityDirectTouch()
            .accessibilityAction(named: "Scroll down") { scroll(x: 0.5, y: 0.5, dy: 0.5) }
            .accessibilityAction(named: "Scroll up") { scroll(x: 0.5, y: 0.5, dy: -0.5) }
            .accessibilityScrollAction { edge in
                if edge == .bottom { scroll(x: 0.5, y: 0.5, dy: 0.5) }
                if edge == .top { scroll(x: 0.5, y: 0.5, dy: -0.5) }
            }
    }

    private func scroll(x: Double, y: Double, dy: Double) {
        pendingScroll = (x, y, min(max((pendingScroll?.dy ?? 0) + dy, -5), 5))
        guard !scrolling else { return }
        scrolling = true
        Task {
            while let next = pendingScroll {
                pendingScroll = nil
                note = await actions.send(askId, .scroll(x: next.x, y: next.y, dy: next.dy))
            }
            scrolling = false
        }
    }

    private var keys: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                TextField("Type into \(appName)", text: $text)
                    .font(.body)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(fill))
                    .privacySensitive()
                    .onSubmit(sendText)
                key("Send", action: sendText)
            }
            HStack(spacing: 8) {
                key("Return") { send(.key("ENTER")) }
                key("Delete") { send(.key("BACKSPACE")) }
                key("Tab") { send(.key("TAB")) }
                Spacer()
            }
        }
    }

    private func key(_ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label)
                .font(.subheadline.weight(.semibold))
                .foregroundColor(PolishTokens.ink)
                .padding(.horizontal, 14)
                .frame(minWidth: 44, minHeight: 44)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(fill))
        }
        .buttonStyle(.plain)
    }

    private func sendText() {
        guard !text.isEmpty else { return }
        send(.type(text))
        text = ""
    }

    private func send(_ input: ACIAskInput) {
        Task {
            note = await actions.send(askId, input)
        }
    }

    private func answer(stop: Bool) {
        guard !busy else { return }
        busy = true
        note = nil
        Haptics.medium()
        Task {
            note = await actions.answer(askId, stop)
            busy = false
        }
    }
}
