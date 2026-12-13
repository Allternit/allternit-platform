import Combine
import SwiftUI
import UIKit
import WebKit

// -----------------------------------------------------------------------------
// The in-chat MCP App host and the card foot (OpenUI channels step 20).
//
// One `WKWebView` per card, inside one UIKit box (header + web view). Collapsed,
// the box sits in the card's app region (`McpAppSlotView`, height 160–480).
// Expand moves that same box into a window-level overlay and animates its
// frame to a sheet (spring 420/38, the web's `SPRING`); collapse animates it
// back and returns it to the slot. No second web view, no reload, no scale
// transform (PLAN.md "Expand animates the real box of one mounted app element").
// Reduce Motion: no spring, a short fade.
//
// The foot draws `answerLine` and up to 4 buttons. A `mutation` asks Allow
// first (the same strip the app's own writes use), then runs through
// `AnswerCardHost.runMutation` (the Ready sheet's inbox approve) or, in chat,
// the connector's tool through the runtime bridge. `reply` sends the label as
// the next turn; `open` expands; `inbox` needs `AnswerCardHost.inbox`.
// -----------------------------------------------------------------------------

// MARK: - What a card reaches outside itself

/// Set by the screen that shows cards. MessageRow sets `sendPrompt`; the Ready
/// for you sheet (step 21) also sets `runMutation` (inbox approve, pinned by
/// `contentHash`) and `inbox` (later = snooze, dismiss).
struct AnswerCardHost {
    /// Sends a chat turn (`reply` buttons, the app's `ui/message`).
    var sendPrompt: ((String) -> Void)? = nil
    /// Runs an allowed `mutation`; returns the result line. Nil = call the
    /// action's `serverId`/`tool` through `POST /api/mcp/apps`.
    var runMutation: (@MainActor (AnswerAction) async throws -> String?)? = nil
    /// Acts on the card's own inbox item. Nil hides `inbox` buttons (a card in
    /// chat has no inbox item).
    var inbox: (@MainActor (AnswerAction) async throws -> Void)? = nil
}

private struct AnswerCardHostKey: EnvironmentKey {
    static var defaultValue: AnswerCardHost { AnswerCardHost() }
}

extension EnvironmentValues {
    var answerCardHost: AnswerCardHost {
        get { self[AnswerCardHostKey.self] }
        set { self[AnswerCardHostKey.self] = newValue }
    }
}

// MARK: - Card state

/// One card's buttons, Allow and result; owns the app host when the card has an app.
@MainActor
final class AnswerCardState: ObservableObject {
    let card: AnswerCardEnvelope
    let app: McpAppHostController?
    var host = AnswerCardHost()

    /// The Allow / Not now strip in view (one at a time).
    @Published private(set) var pendingAsk: McpAppAsk? = nil
    @Published private(set) var busyActionId: String? = nil
    /// The one-line result after a press ("Done.", or why it failed).
    @Published private(set) var note: String? = nil
    @Published private(set) var noteIsError = false
    /// True after a press finished the card; its buttons go away.
    @Published private(set) var finished = false

    private var askContinuation: CheckedContinuation<Bool, Never>? = nil

    init(card: AnswerCardEnvelope, host: AnswerCardHost = AnswerCardHost()) {
        self.card = card
        self.host = host
        self.app = card.app.map(McpAppHostController.init(app:))
        app?.card = self
    }

    /// The buttons this screen can act on.
    var visibleActions: [AnswerAction] {
        card.actions.filter { action in
            if action.role == .open { return app != nil }
            if action.kind == .inbox { return host.inbox != nil }
            if action.kind == .reply { return host.sendPrompt != nil }
            return true
        }
    }

    /// "Linear" from a server id like "linear" or "google-calendar"; nil for an opaque id.
    var sourceName: String? {
        guard let id = card.actions.first(where: { $0.kind == .mutation })?.serverId ?? card.app?.serverId,
              id.count <= 32, AnswerContract.matches(id, #"^[A-Za-z][A-Za-z_-]*$"#) else { return nil }
        let words = id.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
        return words.prefix(1).uppercased() + words.dropFirst()
    }

    // MARK: Allow

    /// Shows the strip and waits; false when another ask is open or on Not now.
    func confirm(_ ask: McpAppAsk) async -> Bool {
        guard pendingAsk == nil else { return false }
        pendingAsk = ask
        Haptics.selection()
        return await withCheckedContinuation { continuation in
            askContinuation = continuation
        }
    }

    func answer(_ allowed: Bool) {
        let continuation = askContinuation
        askContinuation = nil
        pendingAsk = nil
        continuation?.resume(returning: allowed)
    }

    // MARK: Press

    func press(_ action: AnswerAction) {
        guard busyActionId == nil, !finished else { return }
        if action.role == .open, let app {
            app.expand()
            return
        }
        switch action.kind {
        case .reply:
            guard let send = host.sendPrompt else { return }
            send(action.label)
            Haptics.light()
            finish(note: "Sent.", error: false)
        case .inbox:
            guard let inbox = host.inbox else { return }
            run(action) {
                try await inbox(action)
                return action.role == .later ? "Snoozed for an hour." : "Dismissed."
            }
        case .mutation:
            let runMutation = host.runMutation
            if runMutation == nil, action.contentHash != nil {
                note = "This one waits in your Inbox. Approve it there."
                noteIsError = true
                return
            }
            Task {
                let who = sourceName ?? card.app?.title ?? "Allternit"
                let ask = McpAppAsk(question: "Allow \(who) to \(action.label.lowercased())?", detail: action.tool.map { McpAppBridge.toolLabel($0) })
                guard await confirm(ask) else { return }
                run(action) {
                    if let runMutation { return try await runMutation(action) }
                    return try await Self.callConnector(action)
                }
            }
        }
    }

    private func run(_ action: AnswerAction, _ work: @escaping @MainActor () async throws -> String?) {
        busyActionId = action.id
        note = nil
        Task {
            do {
                let line = try await work()
                busyActionId = nil
                Haptics.success()
                finish(note: line ?? "Done.", error: false)
                // Allowed from the sheet: shrink back to the card (phone video).
                app?.collapse()
            } catch {
                busyActionId = nil
                Haptics.error()
                note = McpAppBridge.friendly(error, "That didn’t work. Try again.")
                noteIsError = true
            }
        }
    }

    private func finish(note: String, error: Bool) {
        self.note = note
        noteIsError = error
        finished = true
    }

    /// The chat path for a mutation: `tools/call` on the action's connector.
    private static func callConnector(_ action: AnswerAction) async throws -> String? {
        guard let serverId = action.serverId, let tool = action.tool else { return nil }
        // A staged write (contentHash) belongs to its inbox item: only the
        // inbox approve path may run it, never a second direct call.
        if action.contentHash != nil {
            throw McpAppRuntime.Failure(message: "This one waits in your Inbox. Approve it there.")
        }
        let result = try await McpAppRuntime.callTool(connectorId: serverId, name: tool, arguments: action.args)
        let text = McpAppBridge.text(of: result.at("content"))
        if result.at("isError")?.jBool == true {
            throw McpAppRuntime.Failure(message: text.isEmpty ? "\(McpAppBridge.toolLabel(tool)) failed." : text)
        }
        return nil
    }
}

// MARK: - App host

/// Owns the bridge and the one box; moves the box between the card and the sheet.
@MainActor
final class McpAppHostController: ObservableObject, McpAppBridgeHost {
    enum Phase: Equatable {
        case loading
        case ready
        case failed(String)
    }

    static let headerHeight: CGFloat = 48

    let app: AnswerAppRegion
    let bridge: McpAppBridge
    let box: McpAppBoxView
    weak var card: AnswerCardState?

    @Published private(set) var phase: Phase = .loading
    /// True from the moment Expand is pressed until Collapse is pressed.
    @Published private(set) var isExpanded = false
    /// True while the box is out of the card (the card shows a dashed outline).
    @Published private(set) var isDetached = false
    /// The collapsed region height (header + view), 160–480.
    @Published private(set) var inlineHeight: CGFloat
    /// First-party `allternit://connect/<pack>`: the Connections sheet is up (the pack waits in `VendorConnectRequest`).
    @Published var isConnectionsPresented = false
    /// True while the card is on screen and the app is active; the Live window fetches frames only then.
    private(set) var isCardVisible = false

    private weak var slot: McpAppSlotView?
    private var overlay: McpAppOverlay?
    private var animator: UIViewPropertyAnimator?
    private var started = false

    init(app: AnswerAppRegion) {
        self.app = app
        self.inlineHeight = CGFloat(app.resolvedHeight)
        self.bridge = McpAppBridge(app: app)
        self.box = McpAppBoxView(
            webView: bridge.webView,
            title: app.title,
            firstParty: app.isFirstPartyApp,
            logo: app.runtimeId.flatMap { RuntimeLogo.asset(for: $0) }.flatMap { UIImage(named: $0) }
        )
        bridge.host = self
        box.onToggle = { [weak self] in
            guard let self else { return }
            if self.isExpanded { self.collapse() } else { self.expand() }
        }
        box.onRetry = { [weak self] in self?.retry() }
    }

    /// The session's avatar choice: `official` | `fighter` | `<packId>/<spriteId>`. Art that ships in the app
    /// (`avatar-<choice>` in the asset catalog; `/` becomes `-`) leads the header with the official icon as a badge;
    /// a choice with no art on iOS keeps the official icon alone.
    func setAvatarChoice(_ choice: String?, runtimeId: String) {
        guard let choice, choice != "official" else { box.setAvatar(nil); return }
        let key = "avatar-" + (choice == "fighter" ? "fighter-\(runtimeId)" : choice.replacingOccurrences(of: "/", with: "-"))
        box.setAvatar(UIImage(named: key))
    }

    /// The card scrolled into or out of view, or the app went to the background.
    func setVisible(_ visible: Bool) {
        guard isCardVisible != visible else { return }
        isCardVisible = visible
        bridge.hostContextChanged()
    }

    /// Loads the app once, the first time its card shows.
    func start() {
        guard !started else { return }
        started = true
        box.setPhase(.loading)
        bridge.load()
    }

    func retry() {
        phase = .loading
        box.setPhase(.loading)
        bridge.load()
    }

    // MARK: Slot

    func attach(_ slot: McpAppSlotView) {
        self.slot = slot
        guard !isDetached else { return }
        slot.hold(box)
    }

    func detach(_ slot: McpAppSlotView) {
        if self.slot === slot { self.slot = nil }
        if box.superview === slot { box.removeFromSuperview() }
    }

    // MARK: Expand / collapse

    func expand() {
        guard !isExpanded else { return }
        guard let window = overlay?.window ?? slot?.window else { return }
        isExpanded = true

        let overlay = self.overlay ?? McpAppOverlay(frame: window.bounds)
        if self.overlay == nil {
            self.overlay = overlay
            overlay.onBackdropTap = { [weak self] in self?.collapse() }
            overlay.onEscape = { [weak self] in self?.collapse() }
            overlay.onDrag = { [weak self] state, dy, vy in self?.drag(state, dy: dy, vy: vy) }
            if let card { overlay.installFoot(AnswerCardFoot(state: card, inSheet: true)) }
            window.addSubview(overlay)
            overlay.frame = window.bounds
            overlay.layoutIfNeeded()
        }
        if box.superview !== overlay {
            let start = slot.map { $0.convert($0.bounds, to: overlay) } ?? overlay.sheetFrame
            box.removeFromSuperview()
            overlay.insertBox(box)
            box.frame = start
            box.layoutIfNeeded()
        }
        isDetached = true
        bridge.webView.scrollView.isScrollEnabled = true
        Haptics.soft()

        animate { [box] in
            overlay.setShown(true)
            box.setExpandedStyle(true)
            box.frame = overlay.sheetFrame
            box.layoutIfNeeded()
        } completion: { [weak self] in
            self?.bridge.hostContextChanged()
            UIAccessibility.post(notification: .screenChanged, argument: self?.box)
        }
    }

    func collapse() {
        guard isExpanded, let overlay else { return }
        isExpanded = false
        card?.answer(false)
        bridge.webView.scrollView.isScrollEnabled = false
        let target: CGRect? = slot.flatMap { $0.window == nil ? nil : $0.convert($0.bounds, to: overlay) }

        animate { [box] in
            overlay.setShown(false)
            box.setExpandedStyle(false)
            if let target {
                box.frame = target
                box.layoutIfNeeded()
            } else {
                box.alpha = 0
            }
        } completion: { [weak self] in
            self?.settleCollapsed()
        }
    }

    /// Ends a collapse: the box goes home to its slot, the overlay goes away.
    private func settleCollapsed() {
        box.removeFromSuperview()
        box.alpha = 1
        overlay?.removeFromSuperview()
        overlay = nil
        isDetached = false
        if let slot { slot.hold(box) }
        bridge.hostContextChanged()
        UIAccessibility.post(notification: .layoutChanged, argument: box)
    }

    /// The card left the screen while expanded (chat closed): no animation.
    func collapseImmediately() {
        guard isExpanded || isDetached else { return }
        animator?.stopAnimation(true)
        animator = nil
        isExpanded = false
        card?.answer(false)
        bridge.webView.scrollView.isScrollEnabled = false
        box.setExpandedStyle(false)
        settleCollapsed()
    }

    /// Drag the sheet down by its header: far or fast enough closes it.
    private func drag(_ state: UIGestureRecognizer.State, dy: CGFloat, vy: CGFloat) {
        guard isExpanded, let overlay else { return }
        switch state {
        case .began, .changed:
            animator?.stopAnimation(true)
            animator = nil
            let offset = max(0, dy)
            box.frame = overlay.sheetFrame.offsetBy(dx: 0, dy: offset)
            overlay.setDragOffset(offset)
        default:
            if dy > 120 || vy > 900 {
                collapse()
            } else {
                animate {
                    overlay.setDragOffset(0)
                    self.box.frame = overlay.sheetFrame
                } completion: {}
            }
        }
    }

    /// Spring 420/38 (web `SPRING`); Reduce Motion: a 0.2 s fade, no spring.
    /// A new move takes over from wherever the last one is.
    private func animate(_ changes: @escaping @MainActor () -> Void, completion: @escaping @MainActor () -> Void) {
        animator?.stopAnimation(true)
        let next: UIViewPropertyAnimator
        if UIAccessibility.isReduceMotionEnabled {
            next = UIViewPropertyAnimator(duration: 0.2, curve: .easeInOut)
        } else {
            let spring = UISpringTimingParameters(mass: 1, stiffness: 420, damping: 38, initialVelocity: .zero)
            next = UIViewPropertyAnimator(duration: 0.38, timingParameters: spring)
        }
        next.isInterruptible = true
        next.addAnimations { changes() }
        next.addCompletion { [weak self, weak next] position in
            guard position == .end else { return }
            if let next, self?.animator === next { self?.animator = nil }
            completion()
        }
        animator = next
        next.startAnimation()
    }

    // MARK: McpAppBridgeHost

    var bridgeDisplayMode: McpAppDisplayMode { isExpanded ? .fullscreen : .inline }

    var bridgeContainerSize: CGSize { bridge.webView.bounds.size }

    func bridgeDidInitialize() {
        phase = .ready
        box.setPhase(.ready)
    }

    func bridgeDidFail(_ message: String) {
        phase = .failed(message)
        box.setPhase(.failed(message))
    }

    func bridgeSizeChanged(height: Double) {
        let next = CGFloat(AnswerContract.appHeight(height + Double(Self.headerHeight)))
        if abs(next - inlineHeight) >= 1 { inlineHeight = next }
    }

    func bridgeRequestDisplayMode(_ mode: McpAppDisplayMode) -> McpAppDisplayMode {
        switch mode {
        case .fullscreen: expand()
        case .inline: collapse()
        }
        return isExpanded ? .fullscreen : .inline
    }

    func bridgeSendToModel(_ text: String) -> Bool {
        guard let send = card?.host.sendPrompt else { return false }
        send(text)
        return true
    }

    var bridgeIsVisible: Bool { isCardVisible }

    func bridgeOpenConnect(pack: String) -> Bool {
        guard app.isFirstPartyApp else { return false }
        // Connections, at the vendor's pack: the pack waits for the screen to take it.
        VendorConnectRequest.shared.pendingPack = pack
        isConnectionsPresented = true
        return true
    }

    func bridgeOpenRuntimeCard(id: String) async -> Bool {
        guard app.isFirstPartyApp,
              let session = try? await RuntimeSessionsClient().get(id: id),
              let chatId = session.host?.sessionId, !chatId.isEmpty else { return false }
        collapseImmediately()
        DeepLinkRouter.shared.enqueue(.session(chatId))
        return true
    }

    func bridgeOpenTerminal(_ terminalId: String) -> Bool {
        guard app.serverId == AnswerAppRegion.runtimesConnectorId else { return false }
        // Same route as a blocked-pane link: Code takes the live target and
        // attaches it through CodeTerminalStore.attach(sessionId:title:).
        collapseImmediately()
        DeepLinkRouter.shared.enqueue(.liveSession(.terminal(terminalId)))
        return true
    }

    func bridgeConfirm(_ ask: McpAppAsk) async -> Bool {
        guard let card else { return false }
        return await card.confirm(ask)
    }
}

// MARK: - The box (header + web view), the element that moves

final class McpAppBoxView: UIView {
    enum Phase: Equatable {
        case loading
        case ready
        case failed(String)
    }

    var onToggle: (() -> Void)?
    var onRetry: (() -> Void)?
    /// Pan on the header while expanded: (state, translation y, velocity y).
    var onDrag: ((UIGestureRecognizer.State, CGFloat, CGFloat) -> Void)?

    let webView: WKWebView
    private let header = UIView()
    private let grabber = UIView()
    private let titleLabel = UILabel()
    private let subtitleLabel = UILabel()
    private let toggle = UIButton(type: .system)
    private let status = UIView()
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let statusLabel = UILabel()
    private let retry = UIButton(type: .system)
    private var expanded = false

    private let logoView = UIImageView()
    /// The official vendor icon as a corner badge while the in-card avatar is a custom look.
    private let badgeView = UIImageView()
    private var officialLogo: UIImage?
    private let firstParty: Bool

    init(webView: WKWebView, title: String, firstParty: Bool = false, logo: UIImage? = nil) {
        self.webView = webView
        self.firstParty = firstParty
        super.init(frame: .zero)
        backgroundColor = UIColor(named: "BgPrimary")
        clipsToBounds = true
        layer.cornerRadius = 16
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
        layer.borderColor = UIColor(named: "BorderSubtle")?.cgColor

        header.backgroundColor = UIColor(named: "FillNeutral")
        grabber.backgroundColor = UIColor(named: "BorderStrong")
        grabber.layer.cornerRadius = 2
        grabber.alpha = 0
        grabber.isAccessibilityElement = false

        titleLabel.text = title
        titleLabel.font = .systemFont(ofSize: 13, weight: .medium)
        titleLabel.textColor = UIColor(named: "TextPrimary")
        titleLabel.adjustsFontForContentSizeCategory = false
        subtitleLabel.text = "MCP App"
        subtitleLabel.font = .systemFont(ofSize: 11.5)
        subtitleLabel.textColor = UIColor(named: "TextTertiary")
        subtitleLabel.isAccessibilityElement = false
        titleLabel.accessibilityTraits = .header
        // The built-in connector is first-party: no "MCP App" label; the runtime's logo leads the header.
        subtitleLabel.isHidden = firstParty
        logoView.image = logo
        logoView.contentMode = .scaleAspectFit
        logoView.isHidden = !firstParty || logo == nil
        logoView.isAccessibilityElement = false
        header.addSubview(logoView)
        officialLogo = logo
        badgeView.contentMode = .scaleAspectFit
        badgeView.backgroundColor = UIColor(named: "BgPrimary")
        badgeView.layer.cornerRadius = 7
        badgeView.clipsToBounds = true
        badgeView.isHidden = true
        badgeView.isAccessibilityElement = false
        header.addSubview(badgeView)

        toggle.tintColor = UIColor(named: "TextSecondary")
        toggle.addTarget(self, action: #selector(togglePressed), for: .touchUpInside)

        header.addSubview(grabber)
        header.addSubview(titleLabel)
        header.addSubview(subtitleLabel)
        header.addSubview(toggle)
        addSubview(header)

        webView.scrollView.isScrollEnabled = false
        addSubview(webView)

        status.backgroundColor = UIColor(named: "BgPrimary")
        statusLabel.font = .preferredFont(forTextStyle: .footnote)
        statusLabel.textColor = UIColor(named: "TextSecondary")
        statusLabel.numberOfLines = 3
        statusLabel.textAlignment = .center
        retry.setTitle("Try again", for: .normal)
        retry.titleLabel?.font = .systemFont(ofSize: 13, weight: .semibold)
        retry.tintColor = UIColor(named: "TextPrimary")
        retry.addTarget(self, action: #selector(retryPressed), for: .touchUpInside)
        status.addSubview(spinner)
        status.addSubview(statusLabel)
        status.addSubview(retry)
        addSubview(status)

        header.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(panned(_:))))
        // CGColor borders don't follow light/dark by themselves.
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: McpAppBoxView, _: UITraitCollection) in
            view.layer.borderColor = UIColor(named: "BorderSubtle")?.resolvedColor(with: view.traitCollection).cgColor
        }
        updateToggle()
        setPhase(.loading)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// A vendor bot's chosen avatar leads the header; the official icon moves to a corner badge.
    /// Nil keeps the official icon alone (it cannot be changed or hidden).
    func setAvatar(_ avatar: UIImage?) {
        if let avatar, officialLogo != nil {
            logoView.image = avatar
            logoView.layer.cornerRadius = 10
            logoView.clipsToBounds = true
            badgeView.image = officialLogo
            badgeView.isHidden = false
        } else {
            logoView.image = officialLogo
            logoView.layer.cornerRadius = 0
            badgeView.isHidden = true
        }
        setNeedsLayout()
    }


    override func layoutSubviews() {
        super.layoutSubviews()
        let width = bounds.width
        let grabberSpace: CGFloat = expanded ? 12 : 0
        let headerHeight = McpAppHostController.headerHeight + grabberSpace
        header.frame = CGRect(x: 0, y: 0, width: width, height: headerHeight)
        grabber.frame = CGRect(x: (width - 36) / 2, y: 6, width: 36, height: 4)
        let button: CGFloat = 44
        toggle.frame = CGRect(x: width - button - 4, y: grabberSpace + (McpAppHostController.headerHeight - button) / 2, width: button, height: button)
        // A custom avatar with the official-icon badge needs more room, so the badge never touches the title.
        let hasBadge = !badgeView.isHidden
        let logoSize: CGFloat = hasBadge ? 26 : 20
        let logoSpace: CGFloat = logoView.isHidden ? 0 : (hasBadge ? 42 : 28)
        logoView.frame = CGRect(x: 12, y: grabberSpace + (McpAppHostController.headerHeight - logoSize) / 2, width: logoSize, height: logoSize)
        badgeView.frame = CGRect(x: logoView.frame.maxX - 8, y: logoView.frame.maxY - 9, width: 14, height: 14)
        let textWidth = max(0, toggle.frame.minX - 12 - logoSpace - 4)
        if firstParty {
            titleLabel.frame = CGRect(x: 12 + logoSpace, y: grabberSpace + (McpAppHostController.headerHeight - 18) / 2, width: textWidth, height: 18)
        } else {
            titleLabel.frame = CGRect(x: 12, y: grabberSpace + 8, width: textWidth, height: 18)
        }
        subtitleLabel.frame = CGRect(x: 12, y: grabberSpace + 26, width: textWidth, height: 15)
        let body = CGRect(x: 0, y: headerHeight, width: width, height: max(0, bounds.height - headerHeight))
        webView.frame = body
        status.frame = body
        spinner.center = CGPoint(x: body.width / 2, y: min(body.height / 2, 60))
        let labelSize = statusLabel.sizeThatFits(CGSize(width: body.width - 32, height: 80))
        statusLabel.frame = CGRect(x: 16, y: min(body.height / 2, 60) - labelSize.height - 4, width: body.width - 32, height: labelSize.height)
        retry.frame = CGRect(x: (body.width - 120) / 2, y: statusLabel.frame.maxY + 4, width: 120, height: 44)
    }

    func setExpandedStyle(_ isExpanded: Bool) {
        expanded = isExpanded
        layer.cornerRadius = isExpanded ? 20 : 16
        layer.maskedCorners = isExpanded
            ? [.layerMinXMinYCorner, .layerMaxXMinYCorner]
            : [.layerMinXMinYCorner, .layerMaxXMinYCorner, .layerMinXMaxYCorner, .layerMaxXMaxYCorner]
        layer.borderWidth = isExpanded ? 0 : 1
        grabber.alpha = isExpanded ? 1 : 0
        updateToggle()
        setNeedsLayout()
    }

    func setPhase(_ phase: Phase) {
        switch phase {
        case .ready:
            status.isHidden = true
            spinner.stopAnimating()
        case .loading:
            status.isHidden = false
            spinner.startAnimating()
            statusLabel.text = nil
            retry.isHidden = true
            status.accessibilityLabel = "Loading \(titleLabel.text ?? "app")"
            status.isAccessibilityElement = true
        case .failed(let message):
            status.isHidden = false
            spinner.stopAnimating()
            statusLabel.text = message
            retry.isHidden = false
            status.isAccessibilityElement = false
        }
        setNeedsLayout()
    }

    private func updateToggle() {
        let symbol = expanded ? "xmark" : "arrow.up.left.and.arrow.down.right"
        toggle.setImage(UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .medium)), for: .normal)
        toggle.accessibilityLabel = expanded ? "Back to the card" : "Expand app"
    }

    @objc private func togglePressed() { onToggle?() }
    @objc private func retryPressed() { onRetry?() }

    @objc private func panned(_ pan: UIPanGestureRecognizer) {
        guard expanded else { return }
        let dy = pan.translation(in: superview).y
        let vy = pan.velocity(in: superview).y
        onDrag?(pan.state, dy, vy)
    }
}

// MARK: - Slot in the card

/// The card's app region; holds the box while collapsed.
final class McpAppSlotView: UIView {
    func hold(_ box: UIView) {
        if box.superview !== self {
            box.removeFromSuperview()
            addSubview(box)
        }
        box.frame = bounds
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        for view in subviews { view.frame = bounds }
    }
}

private struct McpAppSlot: UIViewRepresentable {
    let controller: McpAppHostController

    func makeUIView(context: Context) -> McpAppSlotView {
        let slot = McpAppSlotView()
        slot.backgroundColor = .clear
        controller.attach(slot)
        return slot
    }

    func updateUIView(_ slot: McpAppSlotView, context: Context) {
        controller.attach(slot)
    }

    static func dismantleUIView(_ slot: McpAppSlotView, coordinator: ()) {
        // The controller may already hold a newer slot; only this one lets go.
        for view in slot.subviews { view.removeFromSuperview() }
    }
}

// MARK: - Overlay (backdrop + sheet foot)

final class McpAppOverlay: UIView {
    var onBackdropTap: (() -> Void)?
    var onEscape: (() -> Void)?
    var onDrag: ((UIGestureRecognizer.State, CGFloat, CGFloat) -> Void)? {
        didSet { box?.onDrag = onDrag }
    }

    private let backdrop = UIView()
    private var foot: UIHostingController<AnswerCardFoot>?
    private weak var box: McpAppBoxView?
    private var footWatch: AnyCancellable?
    private var shown = false
    private var dragOffset: CGFloat = 0

    override init(frame: CGRect) {
        super.init(frame: frame)
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        backdrop.backgroundColor = UIColor.black.withAlphaComponent(0.45)
        backdrop.alpha = 0
        backdrop.isAccessibilityElement = true
        backdrop.accessibilityLabel = "Back to the card"
        backdrop.accessibilityTraits = .button
        backdrop.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(backdropTapped)))
        addSubview(backdrop)
        accessibilityViewIsModal = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// The sheet: full width, from just under the status bar down to the foot.
    var sheetFrame: CGRect {
        let top = safeAreaInsets.top + 8
        return CGRect(x: 0, y: top, width: bounds.width, height: max(0, bounds.height - top - footHeight))
    }

    private var footHeight: CGFloat {
        guard let foot else { return safeAreaInsets.bottom }
        let fits = foot.sizeThatFits(in: CGSize(width: bounds.width, height: .greatestFiniteMagnitude))
        return ceil(fits.height)
    }

    func installFoot(_ view: AnswerCardFoot) {
        let hosting = UIHostingController(rootView: view)
        hosting.view.backgroundColor = UIColor(named: "BgPrimary")
        hosting.safeAreaRegions = []
        foot = hosting
        addSubview(hosting.view)
        hosting.view.alpha = 0
        // The foot grows when Allow shows; the box gives up the room.
        footWatch = view.state.objectWillChange.sink { [weak self] _ in
            Task { @MainActor in self?.footChanged() }
        }
    }

    func insertBox(_ box: McpAppBoxView) {
        self.box = box
        box.onDrag = onDrag
        if let footView = foot?.view {
            insertSubview(box, belowSubview: footView)
        } else {
            addSubview(box)
        }
    }

    func setShown(_ isShown: Bool) {
        shown = isShown
        backdrop.alpha = isShown ? 1 : 0
        foot?.view.alpha = isShown ? 1 : 0
        dragOffset = 0
        layoutFoot()
    }

    func setDragOffset(_ offset: CGFloat) {
        dragOffset = offset
        backdrop.alpha = shown ? max(0.3, 1 - offset / 400) : 0
        layoutFoot()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        backdrop.frame = bounds
        layoutFoot()
    }

    private func layoutFoot() {
        guard let view = foot?.view else { return }
        let height = footHeight
        let y = shown ? bounds.height - height + dragOffset : bounds.height
        view.frame = CGRect(x: 0, y: y, width: bounds.width, height: height)
    }

    private func footChanged() {
        guard shown, let box, box.superview === self else { return }
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.22) {
            self.layoutFoot()
            box.frame = self.sheetFrame.offsetBy(dx: 0, dy: self.dragOffset)
            box.layoutIfNeeded()
        }
    }

    @objc private func backdropTapped() { onBackdropTap?() }

    override func accessibilityPerformEscape() -> Bool {
        onEscape?()
        return true
    }
}

// MARK: - SwiftUI: the app region in the card

struct McpAppRegionView: View {
    @ObservedObject var controller: McpAppHostController
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        McpAppSlot(controller: controller)
            .frame(height: controller.inlineHeight)
            .frame(maxWidth: .infinity)
            .background {
                if controller.isDetached {
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
                }
            }
            .onAppear { controller.start(); controller.setVisible(scenePhase == .active) }
            .onDisappear { controller.setVisible(false); controller.collapseImmediately() }
            .onChange(of: scenePhase) { _, phase in controller.setVisible(phase == .active) }
            .sheet(isPresented: $controller.isConnectionsPresented) {
                NavigationStack { ConnectionsSettingsView() }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(controller.app.title)
    }
}

/// Where a first-party card's `allternit://connect/<pack>` points. The Connections screen reads and clears it.
@MainActor
final class VendorConnectRequest {
    static let shared = VendorConnectRequest()
    var pendingPack: String?

    func take() -> String? {
        defer { pendingPack = nil }
        return pendingPack
    }
}

// MARK: - SwiftUI: answer line, Allow strip, buttons

struct AnswerCardFoot: View {
    @ObservedObject var state: AnswerCardState
    /// True for the copy in the expanded sheet.
    var inSheet = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The strip shows where the person is looking: the sheet while expanded, else the card.
    private var showsAsk: Bool {
        guard state.pendingAsk != nil else { return false }
        return inSheet == (state.app?.isExpanded ?? false)
    }

    private var actions: [AnswerAction] {
        state.visibleActions.filter { !(inSheet && $0.role == .open) }
    }

    var body: some View {
        let hasContent = showsAsk || state.card.answerLine != nil || state.note != nil || (!state.finished && !actions.isEmpty)
        Group {
            if hasContent {
                VStack(alignment: .leading, spacing: 10) {
                    if showsAsk, let ask = state.pendingAsk {
                        AnswerAllowStrip(ask: ask, onAllow: { state.answer(true) }, onNotNow: { state.answer(false) })
                            .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 4)))
                    }
                    if let line = state.card.answerLine {
                        Text(line)
                            .font(.footnote)
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(inSheet ? 2 : 4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if let note = state.note {
                        Label(note, systemImage: state.noteIsError ? "exclamationmark.circle" : "checkmark.circle.fill")
                            .font(.footnote.weight(.medium))
                            .foregroundColor(state.noteIsError ? .red : Color("TextPrimary"))
                    }
                    if !state.finished, !actions.isEmpty {
                        buttons
                    }
                }
                .padding(.horizontal, inSheet ? 16 : 0)
                .padding(.top, inSheet ? 12 : 0)
                .padding(.bottom, inSheet ? max(12, Self.bottomInset) : 0)
                .overlay(alignment: .top) {
                    if inSheet { Divider() }
                }
            } else if inSheet {
                Color.clear.frame(height: Self.bottomInset)
            }
        }
        .animation(reduceMotion ? nil : .interpolatingSpring(mass: 1, stiffness: 500, damping: 40), value: state.pendingAsk)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: state.note)
    }

    private var buttons: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            ForEach(actions) { action in
                Button {
                    state.press(action)
                } label: {
                    if state.busyActionId == action.id {
                        ProgressView().controlSize(.small)
                    } else {
                        Text(action.label).lineLimit(1)
                    }
                }
                .buttonStyle(QuestionCardButtonStyle(kind: action.isPrimary ? .primary : .quiet))
                .disabled(state.busyActionId != nil || state.pendingAsk != nil)
                .accessibilityHint(Self.hint(action))
            }
        }
    }

    private static var bottomInset: CGFloat {
        let window = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
            .first { $0.isKeyWindow }
        return window?.safeAreaInsets.bottom ?? 0
    }

    private static func hint(_ action: AnswerAction) -> String {
        if action.role == .open { return "Opens the app" }
        switch action.kind {
        case .mutation: return "Asks you to allow it first"
        case .reply: return "Sends this as your reply"
        case .inbox: return action.role == .later ? "Snoozes it" : "Dismisses it"
        }
    }
}

/// "Allow Linear to apply changes?" with Not now / Allow (prototype AllowStrip;
/// buttons in PermissionAskView's style).
struct AnswerAllowStrip: View {
    let ask: McpAppAsk
    let onAllow: () -> Void
    let onNotNow: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(ask.question)
                .font(.subheadline.weight(.medium))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            if let detail = ask.detail {
                if ask.isApproval {
                    ScrollView {
                        Text(detail).font(.footnote).foregroundColor(Color("TextSecondary"))
                            .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                    }.frame(height: 220)
                } else {
                    Text(detail).font(.system(.footnote, design: .monospaced))
                        .foregroundColor(Color("TextSecondary")).lineLimit(3)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                Button("Not now", action: onNotNow)
                    .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                Button(ask.allowLabel, action: onAllow)
                    .buttonStyle(QuestionCardButtonStyle(kind: .primary))
                    .accessibilityLabel("\(ask.allowLabel): \(ask.question)")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")))
        .accessibilityElement(children: .contain)
    }
}


// MARK: - Built-in runtime card in a transcript (contract C, D-c, D-g)

/// A persisted `runtime_card` part: `{ type, runtimeSessionId, anchoredAt, anchorSeq }`.
struct RuntimeCardAnchor: Equatable, Sendable, Identifiable {
    let runtimeSessionId: String
    let anchoredAt: String?
    /// The session's `anchorSeq` when this anchor was written.
    let anchorSeq: Int?

    var id: String { "\(runtimeSessionId):\(anchorSeq ?? -1):\(anchoredAt ?? "")" }

    init?(part: AgentSessionMessage.Part) {
        guard part.type == "runtime_card", let id = part.runtimeSessionId, !id.isEmpty else { return nil }
        runtimeSessionId = id
        anchoredAt = part.anchoredAt
        anchorSeq = part.anchorSeq
    }
}

/// Draws one `runtime_card` anchor as the built-in `allternit-runtimes` card.
/// An anchor older than the session's latest one draws as a collapsed row.
struct RuntimeCardPartView: View {
    let anchor: RuntimeCardAnchor

    @State private var session: RuntimeSession? = nil
    @State private var failed = false

    var body: some View {
        Group {
            if let session {
                if let seq = anchor.anchorSeq, seq < session.anchorSeq {
                    RuntimeCardCollapsedRow(session: session)
                } else {
                    RuntimeCardBody(session: session, anchor: anchor)
                }
            } else if failed {
                Text("This runtime card isn’t available right now.")
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .task(id: anchor.runtimeSessionId) {
            do {
                session = try await RuntimeSessionsClient().get(id: anchor.runtimeSessionId)
                failed = false
            } catch {
                if session == nil { failed = true }
            }
        }
    }
}

private struct RuntimeCardCollapsedRow: View {
    let session: RuntimeSession

    var body: some View {
        HStack(spacing: 8) {
            if let image = RuntimeLogo.image(for: session.runtimeId) {
                image.resizable().scaledToFit().frame(width: 16, height: 16)
            }
            Text("\(session.name) · earlier card")
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 36)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .combine)
    }
}

/// The live card: the same app host as an answer card, with the built-in header.
private struct RuntimeCardBody: View {
    @StateObject private var state: AnswerCardState
    @Environment(\.answerCardHost) private var host
    private let session: RuntimeSession

    init(session: RuntimeSession, anchor: RuntimeCardAnchor) {
        self.session = session
        let app = AnswerAppRegion(
            serverId: AnswerAppRegion.runtimesConnectorId,
            resourceUri: "ui://allternit/runtime-card.v1.html",
            title: session.name,
            toolName: "open_runtime_session",
            toolInput: [
                "runtimeSessionId": .string(session.id),
                "anchorSeq": .number(Double(anchor.anchorSeq ?? session.anchorSeq)),
            ],
            height: 360,
            // The official vendor icon leads the header and cannot be changed.
            runtimeId: VendorBotIdentity.logoId(runtimeId: session.runtimeId, pack: session.gateway?.pack)
        )
        let card = AnswerCardEnvelope(template: "runtime-card", title: session.name, payload: .other, app: app)
        _state = StateObject(wrappedValue: AnswerCardState(card: card))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let app = state.app {
                McpAppRegionView(controller: app)
            }
            // A vendor bot's handoffs to other bots: one row per link, under the card.
            if session.isVendorBot {
                RuntimeHandoffStrip(runtimeSessionId: session.id)
            }
            AnswerCardFoot(state: state)
        }
        .onAppear {
            state.host = host
            state.app?.setAvatarChoice(session.avatar?.choice, runtimeId: session.runtimeId)
        }
    }
}
