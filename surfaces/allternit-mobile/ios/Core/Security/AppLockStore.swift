import SwiftUI
import UIKit
import LocalAuthentication

/// App lock (Shell IA D2-13f; Android twin D2-13g, core/auth/AppLock.kt).
///
/// On by default: the app locks at launch and when it comes back after
/// `grace` or longer in the background, and only LocalAuthentication
/// (Face ID / Touch ID, falling back to the device passcode) opens it. No
/// passcode of our own is stored. An iPhone with no passcode cannot prove
/// anything, so the lock cannot be on there: Settings › Privacy says why.
///
/// While the lock is on, a cover (`AppLockView`, in its own window above
/// sheets) goes up when the scene turns inactive, so the app switcher
/// snapshot shows no content. Our own Face ID / passcode prompt also turns
/// the scene inactive; that never counts as leaving the app.
@MainActor
final class AppLockStore: ObservableObject {
    static let shared = AppLockStore()

    /// A quick switch to another app and back (copying a code, a call) does
    /// not ask again. Same value as Android's AppLock.GRACE_MS.
    static let grace: Duration = .seconds(30)

    /// The key the earlier opt-in toggle used, so an owner who turned that
    /// lock off keeps it off. No stored value = never chosen = on.
    private static let defaultsKey = "allternit-face-id-lock"

    static let noPasscodeReason = "Needs a passcode on this iPhone. Set one in Settings › Face ID & Passcode first."

    /// The owner's choice (on unless they turned it off). It only works with
    /// a device passcode: see `isEnabled`.
    @Published private(set) var preference: Bool
    /// The device has a passcode, so LocalAuthentication can prove the owner.
    @Published private(set) var deviceSecure: Bool
    /// True while the lock screen covers the app.
    @Published private(set) var isLocked: Bool
    /// One line under the Unlock button after a cancelled or failed try.
    @Published private(set) var lockMessage: String?
    /// Shown under the Settings switch after a failed change.
    @Published private(set) var message: String?
    /// A Face ID / passcode prompt of ours is up.
    @Published private(set) var authenticating = false

    /// The lock is in force: the owner's choice and a device passcode.
    var isEnabled: Bool { preference && deviceSecure }

    /// "Face ID or your passcode" (or Touch ID, or the passcode alone), for the Settings text.
    private(set) var unlockMethods = "Face ID or your passcode"

    private var covered = false
    private var backgroundedAt: ContinuousClock.Instant?
    private var askedThisLock = false
    private var window: UIWindow?
    private weak var previousKeyWindow: UIWindow?

    private init() {
        let stored = UserDefaults.standard.object(forKey: Self.defaultsKey) as? Bool
        preference = stored ?? true
        deviceSecure = Self.canAuthenticate()
        isLocked = false
        unlockMethods = Self.unlockMethodsLabel()
        if isEnabled { lock() }
    }

    enum AuthResult { case success, cancelled(interrupted: Bool), unavailable, failed }

    // MARK: - Scene

    /// First appearance of the app: show the lock and, once the scene is
    /// active, ask to unlock.
    func appeared() {
        refreshWindow()
        if isLocked, UIApplication.shared.applicationState == .active { unlockOnce() }
    }

    func sceneChanged(_ phase: ScenePhase) {
        switch phase {
        case .active:
            refreshDeviceSecure()
            covered = false
            guard isEnabled else { clear(); return }
            if let since = backgroundedAt {
                backgroundedAt = nil
                if ContinuousClock.now - since >= Self.grace { lock() }
                // Back from the background while still locked: ask again.
                if isLocked { askedThisLock = false }
            }
            refreshWindow()
            if isLocked { unlockOnce() }
        case .inactive:
            // Our own prompt turns the scene inactive: not leaving the app.
            guard isEnabled, !authenticating else { return }
            covered = true
            refreshWindow()
        case .background:
            guard isEnabled, !authenticating else { return }
            backgroundedAt = ContinuousClock.now
            covered = true
            refreshWindow()
        @unknown default:
            break
        }
    }

    /// Signed out (known, not still loading): there is no app content to
    /// cover, and signing in is its own proof, so the launch lock is dropped
    /// instead of asking again right after sign-in. It locks again after the
    /// grace like any other return.
    func signedOut() {
        clear()
    }

    // MARK: - Unlock

    /// The lock screen's first appearance (and each return while locked)
    /// asks once; after a cancel the owner taps Unlock.
    private func unlockOnce() {
        guard !askedThisLock else { return }
        askedThisLock = true
        Task { await unlock() }
    }

    /// The Unlock button. Only a passed LocalAuthentication check opens the app.
    func unlock() async {
        guard isLocked, !authenticating else { return }
        refreshDeviceSecure()
        guard deviceSecure else {
            // The passcode was removed (which itself needs the old passcode):
            // nothing is left to unlock with, so the owner is never trapped.
            clear()
            return
        }
        lockMessage = nil
        switch await runAuthentication(reason: "Unlock Allternit") {
        case .success:
            clear()
        case .cancelled(let interrupted):
            if interrupted {
                // The system cancelled the prompt (app left, call came in):
                // ask again on the next return.
                askedThisLock = false
            } else {
                lockMessage = "Still locked. Tap Unlock to try again."
            }
        case .failed:
            lockMessage = "Still locked. Tap Unlock to try again."
        case .unavailable:
            refreshDeviceSecure()
            if !deviceSecure { clear() } else { lockMessage = "Still locked. Tap Unlock to try again." }
        }
    }

    // MARK: - Settings

    /// The Settings switch. Turning the lock on or off both need a passed
    /// Face ID / passcode check, so someone holding an unlocked phone cannot
    /// switch it off.
    func setEnabled(_ on: Bool) async {
        message = nil
        guard on != preference, !authenticating else { return }
        refreshDeviceSecure()
        guard deviceSecure else { message = Self.noPasscodeReason; return }
        switch await runAuthentication(reason: on ? "Turn on the Allternit lock" : "Turn off the Allternit lock") {
        case .success:
            UserDefaults.standard.set(on, forKey: Self.defaultsKey)
            preference = on
            clear()
        case .unavailable:
            refreshDeviceSecure()
            message = Self.noPasscodeReason
        case .failed:
            message = "That didn't work. The lock was not changed."
        case .cancelled:
            break
        }
    }

    /// A one-off owner check before a sensitive action (Trust new key on a
    /// computer, D2-13i; kernel approve, D2-16i). The same Face ID / passcode
    /// prompt and `authenticating` flag as the lock, so the cover never treats
    /// it as leaving the app, and it never stacks on an unlock prompt. Works
    /// whether or not the app lock is on; no passcode = `.unavailable`.
    func confirmOwner(reason: String) async -> AuthResult {
        guard !authenticating else { return .cancelled(interrupted: false) }
        refreshDeviceSecure()
        guard deviceSecure else { return .unavailable }
        return await runAuthentication(reason: reason)
    }

    /// Reads the device passcode state again (Settings appearing, app return).
    func refreshDeviceSecure() {
        let secure = Self.canAuthenticate()
        if secure != deviceSecure { deviceSecure = secure }
        unlockMethods = Self.unlockMethodsLabel()
    }

    // MARK: - State

    private func lock() {
        isLocked = true
        askedThisLock = false
        refreshWindow()
    }

    private func clear() {
        isLocked = false
        lockMessage = nil
        covered = false
        backgroundedAt = nil
        refreshWindow()
    }

    // MARK: - LocalAuthentication

    private func runAuthentication(reason: String) async -> AuthResult {
        authenticating = true
        let result = await Self.authenticate(reason: reason)
        authenticating = false
        // The owner really left while our prompt was up (the background
        // event was skipped above): count the time away from now.
        if case .cancelled(interrupted: true) = result, UIApplication.shared.applicationState == .background, isEnabled {
            backgroundedAt = ContinuousClock.now
            covered = true
            refreshWindow()
        }
        return result
    }

    nonisolated private static func canAuthenticate() -> Bool {
        var error: NSError?
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &error)
    }

    nonisolated private static func unlockMethodsLabel() -> String {
        let context = LAContext()
        var error: NSError?
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
        switch context.biometryType {
        case .faceID: return "Face ID or your passcode"
        case .touchID: return "Touch ID or your passcode"
        default: return "your passcode"
        }
    }

    nonisolated private static func authenticate(reason: String) async -> AuthResult {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            return .unavailable
        }
        do {
            let ok = try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
            return ok ? .success : .failed
        } catch let laError as LAError {
            switch laError.code {
            case .userCancel: return .cancelled(interrupted: false)
            case .appCancel, .systemCancel: return .cancelled(interrupted: true)
            case .passcodeNotSet: return .unavailable
            default: return .failed
            }
        } catch {
            return .failed
        }
    }

    // MARK: - Lock window

    private func refreshWindow() {
        let shouldShow = isEnabled && (isLocked || covered)
        if shouldShow {
            guard window == nil,
                  let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
            previousKeyWindow = scene.windows.first { $0.isKeyWindow }
            let host = UIHostingController(rootView: AppLockView(store: self))
            host.view.backgroundColor = .clear
            let lockWindow = UIWindow(windowScene: scene)
            lockWindow.windowLevel = .alert + 1
            lockWindow.rootViewController = host
            lockWindow.makeKeyAndVisible()
            window = lockWindow
        } else if let lockWindow = window {
            lockWindow.isHidden = true
            window = nil
            previousKeyWindow?.makeKey()
        }
    }
}
