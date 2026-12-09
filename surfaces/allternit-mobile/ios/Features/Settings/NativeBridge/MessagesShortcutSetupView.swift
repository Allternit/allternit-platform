import SwiftUI

/// Shortcut setup for Messages on your iPhone (plan I4).
///
/// Apple gives apps no way to install a shortcut, so each button shares the
/// signed `.shortcut` file the app ships (Resources/Shortcuts, from the I3
/// lane); the person picks Shortcuts in the share sheet and taps Add
/// Shortcut. Then three steps set up the personal automation that keeps the
/// messages fresh without opening the app.
struct MessagesShortcutSetupView: View {
    struct Item: Identifiable {
        let name: String
        let detail: String
        var id: String { name }
    }

    static let items: [Item] = [
        Item(name: MessagesProvider.importShortcutName,
             detail: "Brings your recent messages into Allternit, sealed on this iPhone."),
        Item(name: SendExecutor.sendShortcutName,
             detail: "Sends the texts you approved. Without it, each approved text opens in a Messages sheet for you to tap Send."),
    ]

    var body: some View {
        PhoneSettingsPage(title: "Shortcuts and automation") {
            SettingsSectionHeading(text: "Add the shortcuts")
            SettingsDescription(text: "Tap Add, choose Shortcuts in the share sheet, then tap Add Shortcut.")
            SettingsCardBox {
                ForEach(Self.items) { item in
                    SettingsLabeledRow(title: item.name, detail: item.detail) { control(for: item) }
                }
            }

            SettingsSectionHeading(text: "Keep messages up to date")
            SettingsDescription(text: "A personal automation runs the import shortcut for you. Set it up once:")
            SettingsCardBox {
                step(1, "Open the Shortcuts app, tap Automation, then the + button.")
                step(2, "Choose Message. Pick \"Any sender\", then choose Run Immediately and turn off Notify When Run.")
                step(3, "Tap New Blank Automation, add the \(MessagesProvider.importShortcutName) shortcut, and tap Done.")
                Button("Open Shortcuts") {
                    if let url = URL(string: "shortcuts://") { UIApplication.shared.open(url) }
                }
                .buttonStyle(SettingsQuietButtonStyle())
            }
            SettingsDescription(text: "If the automation can't run (for example while the iPhone is locked), tap Sync now on the Messages page. Agents are told when messages may be out of date.")
        }
    }

    @ViewBuilder
    private func control(for item: Item) -> some View {
        if ShortcutBridge.shared.knownShortcuts.contains(item.name) {
            Text("Added")
                .font(.system(size: 13, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
        } else if let file = Self.shortcutFile(item.name) {
            ShareLink(item: file, preview: SharePreview(item.name)) {
                Text("Add")
            }
            .buttonStyle(SettingsQuietButtonStyle())
            .accessibilityLabel("Add the \(item.name) shortcut")
        } else {
            Text("In the next update")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
        }
    }

    private func step(_ n: Int, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text("\(n)")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 22, height: 22)
                .background(Color("FillNeutral"), in: Circle())
            Text(text)
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    /// The bundled file, in a `Shortcuts` folder reference or at the top level.
    static func shortcutFile(_ name: String) -> URL? {
        Bundle.main.url(forResource: name, withExtension: "shortcut", subdirectory: "Shortcuts")
            ?? Bundle.main.url(forResource: name, withExtension: "shortcut")
    }
}
