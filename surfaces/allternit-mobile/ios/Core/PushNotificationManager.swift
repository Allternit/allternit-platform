import UIKit
import WidgetKit
@preconcurrency import UserNotifications

/// Native push (APNs) for the iPhone app.
///
/// Flow:
/// - **Permission** is asked at a moment with context, never on first
///   launch: the "Meet your bots" intro's notifications step, or the
///   empty-chat priming card (`NotificationService.requestAuthorization`).
/// - **Registration**: once authorized, every launch and every sign-in
///   calls `registerForRemoteNotifications()`; the token goes to cloud-api
///   `POST /api/v1/device-tokens` (`PushTokenClient`). Sign-out removes it.
/// - **Delivery**: cloud-api sends every push it sends to the web (bot
///   messages, approvals, runs done, calls, quiet-hours summaries) to APNs
///   too, under the same notification preferences (routes/apns.rs).
/// - **Tap**: the payload's `url` (the same app path the web opens) goes to
///   `DeepLinkRouter` → bot chat, bot page, Settings, Computers.
/// - **Badge**: the server sets 1 ("something new"); opening the app clears it.
///
/// Needs the Push Notifications capability (`aps-environment` entitlement)
/// and a provisioned build; on unsigned simulator builds registration fails
/// and the failure is kept in `lastRegistrationError`.
@MainActor
final class PushNotificationManager: NSObject {
    static let shared = PushNotificationManager()

    private static let deviceTokenDefaultsKey = "allternit-apns-device-token"
    private static let registrationErrorDefaultsKey = "allternit-apns-registration-error"
    private static let registeredForUserKey = "allternit-apns-registered"

    private(set) var lastDeviceTokenHex: String? {
        get { UserDefaults.standard.string(forKey: Self.deviceTokenDefaultsKey) }
        set { UserDefaults.standard.set(newValue, forKey: Self.deviceTokenDefaultsKey) }
    }

    /// Last registration failure (shown in Settings → Notifications when
    /// push can't be set up). Cleared on a successful registration.
    private(set) var lastRegistrationError: String? {
        get { UserDefaults.standard.string(forKey: Self.registrationErrorDefaultsKey) }
        set { UserDefaults.standard.set(newValue, forKey: Self.registrationErrorDefaultsKey) }
    }

    private override init() {}

    // MARK: - Permission + registration

    /// Current system authorization.
    func authorizationStatus() async -> UNAuthorizationStatus {
        await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    /// Asks for permission (system dialog) and registers when granted.
    /// Call only from a screen that explains why (intro step / priming card).
    @discardableResult
    func requestPermissionAndRegister() async -> Bool {
        await NotificationService.requestAuthorization()
    }

    /// Re-registers without prompting when the user already allowed
    /// notifications — app launch and sign-in. Never shows a dialog.
    func registerIfAuthorized() async {
        let status = await authorizationStatus()
        guard status == .authorized || status == .provisional || status == .ephemeral else { return }
        registerForRemoteNotifications()
    }

    /// Called after the user grants authorization (NotificationService).
    func registerForRemoteNotifications() {
        UIApplication.shared.registerForRemoteNotifications()
    }

    /// `AppDelegate.application(_:didRegisterForRemoteNotificationsWithDeviceToken:)`.
    func didRegister(deviceToken: Data) {
        let hex = deviceToken.map { String(format: "%02x", $0) }.joined()
        lastDeviceTokenHex = hex
        Task { await sendTokenToServer(hex) }
    }

    /// `AppDelegate.application(_:didFailToRegisterForRemoteNotificationsWithError:)`.
    /// Expected on unsigned builds (no signing team / push capability).
    func didFailToRegister(error: Error) {
        lastRegistrationError = error.localizedDescription
    }

    private func sendTokenToServer(_ hex: String) async {
        // Signed out: keep the token; sign-in re-registers (AuthManager).
        guard AuthManager.shared.isSignedIn else { return }
        do {
            let readToken = try await PushTokenClient.shared.register(
                token: hex,
                deviceId: UIDevice.current.identifierForVendor?.uuidString,
                osVersion: UIDevice.current.systemVersion
            )
            // Widgets and the notification extension read it while locked.
            if let readToken, !readToken.isEmpty { SharedAccess.storeReadToken(readToken) }
            AppGroupStore.signedIn = true
            lastRegistrationError = nil
            UserDefaults.standard.set(true, forKey: Self.registeredForUserKey)
            // Activity tokens need the device registered first (404 unknown_device).
            await ActivityTokenRegistry.shared.resync()
        } catch {
            lastRegistrationError = error.localizedDescription
        }
    }

    /// Sign-in: send the stored token for the new account (or fetch one).
    func didSignIn() async {
        await registerIfAuthorized()
        if let hex = lastDeviceTokenHex {
            await sendTokenToServer(hex)
        }
    }

    /// Account switch, before Clerk `setActive` (plan contract C7): notices
    /// and Live Activities of the account leaving go. The push token stays
    /// registered; `didSwitchAccount()` moves it.
    func willSwitchAccount() async {
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
        // Needs the leaving account's Bearer, so it runs before setActive.
        await BotLiveActivityManager.willSignOut()
        clearBadge()
    }

    /// Account switch, after Clerk `setActive`: post the stored APNs token
    /// again with the new session. cloud-api moves a token to whoever
    /// registers it (routes/apns.rs `register`), so push goes to the active
    /// account only (decision D3). Also stores the new widget read token and
    /// re-sends Live Activity tokens.
    func didSwitchAccount() async {
        await didSignIn()
    }

    /// Sign-out: stop pushes to this phone for the account leaving. Runs
    /// before the session is dropped (the DELETE needs its Bearer).
    func willSignOut() async {
        // System surfaces drop this account's data even when no push token
        // was registered.
        SharedAccess.deleteReadToken()
        AppGroupStore.clearAll()
        WidgetCenter.shared.reloadAllTimelines()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
        // Live Activity tokens off the server, activities off the Lock Screen.
        await BotLiveActivityManager.willSignOut()
        guard UserDefaults.standard.bool(forKey: Self.registeredForUserKey),
              let hex = lastDeviceTokenHex else { return }
        try? await PushTokenClient.shared.unregister(token: hex)
        UserDefaults.standard.set(false, forKey: Self.registeredForUserKey)
        clearBadge()
    }

    // MARK: - Taps + badge

    /// A notification was tapped: open what it points at.
    /// An approval opens Decisions, where it can be answered; the rest open
    /// their link.
    func handleTap(urlPath: String?, event: String? = nil, inboxId: String? = nil, sessionId: String? = nil,
                   type: String? = nil, computerId: String? = nil, openUrl: String? = nil) {
        clearBadge()
        // A blocked Factory pane: its terminal, or its row in Code.
        if let target = OnYourComputer.pushTarget(openUrl: openUrl) {
            DeepLinkRouter.shared.enqueue(.liveSession(target))
            return
        }
        // Computer alerts (offline, cpu, disk) open that computer's console detail.
        if type == "computer_alert", let computerId, !computerId.isEmpty {
            DeepLinkRouter.shared.enqueue(.computerConsole(computerId))
            return
        }
        if let inboxId, !inboxId.isEmpty {
            DeepLinkRouter.shared.enqueue(.inboxItem(inboxId))
            return
        }
        if event == "approval.requested" {
            DeepLinkRouter.shared.enqueue(.decisions)
            return
        }
        // The url, else (an agent's message from a session with no bot) the session.
        DeepLinkRouter.shared.openPush(urlPath: urlPath, event: event, sessionId: sessionId)
    }

    /// Opening the app counts as seeing what's new.
    func clearBadge() {
        Task { try? await UNUserNotificationCenter.current().setBadgeCount(0) }
    }
}
