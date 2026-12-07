import SwiftUI

/// The app lock cover (Shell IA D2-13f; Android twin D2-13g, AppLockScreen):
/// the A:// mark and one Unlock button, nothing of the app behind it.
/// `AppLockStore` shows it in its own window above sheets. While the app is
/// only covered (inactive, app switcher) it shows the mark alone.
struct AppLockView: View {
    @ObservedObject var store: AppLockStore

    var body: some View {
        ZStack {
            Color("BgPrimary").ignoresSafeArea()
            VStack(spacing: 0) {
                AProtocolMark(height: 28, label: "Allternit is locked")
                    .foregroundStyle(Color("TextPrimary"))
                if store.isLocked {
                    Button {
                        Haptics.light()
                        Task { await store.unlock() }
                    } label: {
                        Text("Unlock")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 24)
                            .frame(minHeight: 44)
                            .background(Capsule().fill(Color("BgPanel")))
                            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(store.authenticating)
                    .padding(.top, 32)
                    .accessibilityIdentifier("appLockUnlock")
                    .accessibilityHint("Uses Face ID, Touch ID or your passcode")
                    if let message = store.lockMessage {
                        Text(message)
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                            .multilineTextAlignment(.center)
                            .padding(.top, 12)
                    }
                }
            }
            .padding(32)
        }
        .accessibilityIdentifier("appLockCover")
    }
}
