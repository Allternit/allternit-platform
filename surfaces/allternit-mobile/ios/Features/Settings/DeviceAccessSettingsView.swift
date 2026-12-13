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
    @ObservedObject private var macs = MacDeviceStore.shared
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

            yourMacSection

            if KeyboardModeService.isBuiltIn {
                KeyboardModeSettingsSection()
            }
        }
        .task { await macs.refresh() }
        .onAppear { access.refresh(); messages.reload() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { access.refresh(); messages.reload() }
        }
    }

    /// "Your Mac" / "Your PC": each Mac and Windows PC from the cloud list. A
    /// switch that is on can only be turned off here. Turning one on happens in
    /// Allternit Desktop on that computer.
    @ViewBuilder
    private var yourMacSection: some View {
        if !macs.devices.isEmpty {
            SettingsDescription(text: macs.devices.allSatisfy(\.isMac) ? "Your Mac"
                                : macs.devices.allSatisfy(\.isPC) ? "Your PC" : "Your computers")
            ForEach(macs.devices) { mac in
                SettingsCardBox {
                    SettingsLabeledRow(title: mac.displayName, detail: mac.online == true ? "Online" : "Offline") { EmptyView() }
                    ForEach(mac.capabilityRows, id: \.name) { row in
                        HStack(spacing: 8) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(MacDeviceWords.capabilityTitle(row.name))
                                    .font(.system(size: 15))
                                    .foregroundColor(Color("TextPrimary"))
                                Text(row.enabled ? "On" : "Off. Turn on in Allternit Desktop on your \(mac.noun).")
                                    .font(.system(size: 13))
                                    .foregroundColor(Color("TextSecondary"))
                            }
                            Spacer()
                            if row.enabled {
                                Button("Turn off") { Task { await macs.turnOff(mac, capability: row.name) } }
                                    .buttonStyle(SettingsQuietButtonStyle())
                                    .disabled(macs.busy.contains(mac.serial + "/" + row.name))
                            }
                        }
                    }
                }
            }
        }
        if let note = macs.message {
            Text(note).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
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
