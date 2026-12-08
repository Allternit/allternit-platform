import SwiftUI

/// Settings > Device Access: which parts of this iPhone your bots may reach.
/// Calendar, Reminders, Contacts, Shortcuts, Home, Location and Messages (no Health).
/// Each switch is off until you turn it on, and shows what iOS itself says
/// about access. Location is when-in-use and approximate; precise asks each time.
/// The iPhone actions section below (PhoneActionsSettingsSection) adds the
/// shortcuts and Home access. Messages opens its own page (Messages on your
/// iPhone: chats, agents, access requests, shortcuts).
struct DeviceAccessSettingsView: View {
    @ObservedObject private var access = DeviceAccessStore.shared
    @ObservedObject private var messages = MessagesSettingsModel.shared
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL

    var body: some View {
        PhoneSettingsPage(title: "Device Access") {
            SettingsDescription(text: "Let your bots use parts of this iPhone. Each one is off until you turn it on, and you can turn it off at any time.")

            ForEach(DeviceAccessKind.allCases) { kind in
                SettingsCardBox {
                    SettingsLabeledRow(title: kind.title, detail: kind.detail) {
                        Toggle(kind.title, isOn: binding(kind))
                            .labelsHidden()
                            .tint(Color("BrandAccent"))
                            .disabled(kind == .home && !HomeAccessService.isBuiltIn)
                    }
                    statusLine(kind)
                }
            }

            SettingsDescription(text: "Bots reach your iPhone only while the Allternit app is open on it. If the app is in the background, a bot is told to ask you to open it. Adding or deleting an event, adding or changing a reminder, sending anything and changing a lock always need your approval on your computer first.")

            PhoneActionsSettingsSection()

            if KeyboardModeService.isBuiltIn {
                KeyboardModeSettingsSection()
            }
        }
        .onAppear { access.refresh(); messages.reload() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { access.refresh(); messages.reload() }
        }
    }

    private func binding(_ kind: DeviceAccessKind) -> Binding<Bool> {
        Binding(
            get: { access.enabled[kind] == true },
            set: { on in Task { await access.setEnabled(kind, on) } }
        )
    }

    private var messagesStatus: String {
        let on = access.enabled[.messages] == true ? "On" : "Off"
        switch messages.state {
        case .notSetUp: return "\(on). Not set up yet. Choose chats and agents."
        case .locked: return "\(on). Unlock your iPhone to see chats."
        case .loaded:
            if !messages.requests.isEmpty {
                return "\(on). \(messages.requests.count) asking for access. Review."
            }
            let chats = messages.sharedConversations.count
            return "\(on). \(chats) chat\(chats == 1 ? "" : "s") shared · synced \(MessagesWords.lastSync(messages.lastSyncedAt))."
        default: return "\(on). Choose chats and agents."
        }
    }

    @ViewBuilder
    private func statusLine(_ kind: DeviceAccessKind) -> some View {
        let system = access.system[kind] ?? .notDetermined
        if kind == .home && !HomeAccessService.isBuiltIn {
            Text("Home arrives in the next Allternit update.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
        } else if kind == .messages {
            // No iOS permission: the switch, the chats and each agent's grant are the gates.
            NavigationLink {
                MessagesOnIPhoneView()
            } label: {
                HStack(spacing: 8) {
                    Text(messagesStatus)
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    PhoneRowChevron()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Messages on your iPhone. \(messagesStatus)")
        } else if kind == .shortcuts {
            Text(access.enabled[kind] == true ? "On. Add shortcuts under iPhone actions below." : "Off.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
        } else {
            switch system {
            case .granted:
                Text(access.enabled[kind] == true ? "On. iOS access allowed." : "Off. iOS access allowed.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            case .unknown:
                Text("Checking iOS access…")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            case .notDetermined:
                Text("Not asked yet. iOS asks when you turn it on.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            case .denied, .restricted:
                VStack(alignment: .leading, spacing: 8) {
                    Text(system == .restricted
                         ? "Blocked on this iPhone (Screen Time or a profile). Bots cannot use \(kind.title)."
                         : "Denied in iOS. Bots cannot use \(kind.title) until you allow it.")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                    if system == .denied {
                        Button("Open Settings") {
                            if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                        }
                        .buttonStyle(SettingsQuietButtonStyle())
                    }
                }
            }
        }
    }
}
