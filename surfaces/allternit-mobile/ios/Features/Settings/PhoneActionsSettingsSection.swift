import SwiftUI

/// Settings > Device Access > iPhone actions (Phone Use, plan step 5): the
/// shortcuts a bot can run on this iPhone and Home access. No rail tab: it
/// is a section of the Device Access page.
///
/// Apple gives apps no way to install a shortcut or list installed ones, so
/// each row shares the signed file the app ships, as the Messages shortcuts
/// do, and the person taps Add Shortcut once. A published iCloud link, if the
/// catalog has one, opens the same shortcut directly. A row says "Added"
/// after that shortcut first returns a result here.
struct PhoneActionsSettingsSection: View {
    @ObservedObject private var access = DeviceAccessStore.shared
    @Environment(\.openURL) private var openURL
    @State private var showAllApps = false

    private let catalog = PhoneActionsCatalog.shared
    private static let collapsedCount = 6

    var body: some View {
        SettingsSectionHeading(text: "iPhone actions")
        SettingsDescription(text: "Bots use Apple's own actions on this iPhone before anything else: shortcuts you add here, and Home. Sending a message, mail or call, buying something, and unlocking a door always need your approval. A text from Messages on your iPhone is approved only on its full review screen, never from a notification.")

        homeCard

        SettingsSectionHeading(text: "Add shortcuts")
        SettingsDescription(text: "Tap Add, choose Shortcuts in the share sheet, then tap Add Shortcut. The app shortcuts are optional: add the ones for apps you use.")

        SettingsCardBox {
            shortcutRow(
                title: catalog.actions.name,
                detail: "Messages, Mail, calls, Notes, Reminders, Calendar, Maps, Music, timers and phone settings. Built-in Apple actions only.",
                name: catalog.actions.name,
                link: catalog.actions.linkURL)
        }

        SettingsCardBox {
            NavigationLink {
                MessagesShortcutSetupView()
            } label: {
                SettingsLabeledRow(title: "Messages on your iPhone",
                                   detail: "The import and send shortcuts for Messages, and the automation that keeps chats fresh.") {
                    PhoneRowChevron()
                }
            }
            .buttonStyle(.plain)
        }

        if !catalog.apps.isEmpty {
            SettingsCardBox {
                ForEach(visibleApps) { app in
                    shortcutRow(
                        title: app.name,
                        detail: "\(app.actionCount) action\(app.actionCount == 1 ? "" : "s") · optional",
                        name: app.shortcut,
                        link: app.linkURL)
                }
                if catalog.apps.count > Self.collapsedCount {
                    Button(showAllApps ? "Show fewer" : "Show all \(catalog.apps.count) apps") {
                        showAllApps.toggle()
                    }
                    .buttonStyle(SettingsQuietButtonStyle())
                }
            }
        }
    }

    private var visibleApps: [PhoneActionsCatalog.App] {
        showAllApps ? catalog.apps : Array(catalog.apps.prefix(Self.collapsedCount))
    }

    @ViewBuilder
    private func shortcutRow(title: String, detail: String, name: String, link: URL?) -> some View {
        SettingsLabeledRow(title: title, detail: detail) {
            if ShortcutBridge.shared.knownShortcuts.contains(name) {
                Text("Added")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
            } else if let link {
                Button("Add") { openURL(link) }
                    .buttonStyle(SettingsQuietButtonStyle())
                    .accessibilityLabel("Add the \(name) shortcut")
            } else if let file = MessagesShortcutSetupView.shortcutFile(name) {
                ShareLink(item: file, preview: SharePreview(name)) {
                    Text("Add")
                }
                .buttonStyle(SettingsQuietButtonStyle())
                .accessibilityLabel("Add the \(name) shortcut")
            }
        }
    }

    // MARK: - Home

    private var homeCard: some View {
        SettingsCardBox {
            SettingsLabeledRow(title: "Home access", detail: homeStatus) {
                homeControl
            }
        }
    }

    private var homeState: DeviceSystemAccess { access.system[.home] ?? .notDetermined }

    private var homeStatus: String {
        guard HomeAccessService.isBuiltIn else { return "Home arrives in the next Allternit update." }
        switch homeState {
        case .granted:
            return access.enabled[.home] == true ? "On. Bots can use your Home accessories." : "iOS access allowed. Turn on Home above to let bots use it."
        case .unknown: return "Checking…"
        case .notDetermined: return "Not asked yet."
        case .denied: return "Denied in iOS. Bots cannot use Home until you allow it."
        case .restricted: return "Blocked on this iPhone (Screen Time or a profile)."
        }
    }

    @ViewBuilder
    private var homeControl: some View {
        if HomeAccessService.isBuiltIn {
            switch homeState {
            case .notDetermined:
                Button("Allow") { Task { await access.setEnabled(.home, true) } }
                    .buttonStyle(SettingsQuietButtonStyle())
                    .accessibilityLabel("Allow Home access")
            case .denied:
                Button("Open Settings") {
                    if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                }
                .buttonStyle(SettingsQuietButtonStyle())
            case .unknown, .granted, .restricted:
                EmptyView()
            }
        }
    }
}
