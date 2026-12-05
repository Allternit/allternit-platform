#if DEBUG
import SwiftUI

/// Debug screen: lists what the NB probe intents captured on this device.
struct NBProbeView: View {
    @State private var captures: [NBProbeStore.Capture] = []
    @State private var recipient = NBProbeStore.testRecipient ?? ""
    @State private var testBody = NBProbeStore.testBody
    @State private var savedRecipient = NBProbeStore.testRecipient ?? ""

    var body: some View {
        List {
            Section {
                TextField("Recipient (your own number or Apple ID)", text: $recipient)
                    .textContentType(.telephoneNumber)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .onSubmit { NBProbeStore.testRecipient = recipient; savedRecipient = NBProbeStore.testRecipient ?? "" }
                TextField("Message", text: $testBody)
                    .onSubmit { NBProbeStore.testBody = testBody }
            } header: {
                Text("T7 test send")
            } footer: {
                Text(savedRecipient.isEmpty
                     ? "No recipient saved: NB Probe Get Pending Actions returns nothing, so NB Send sends nothing."
                     : "NB Send will text \(savedRecipient).")
            }
            Section("Captures (\(captures.count))") {
                if captures.isEmpty {
                    Text("Nothing yet. Run the NB Probe shortcut.").foregroundStyle(.secondary)
                }
                ForEach(captures) { c in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(c.name).font(.footnote.weight(.semibold))
                        Text("\(c.bytes) bytes, \(c.date.formatted(date: .abbreviated, time: .standard))")
                            .font(.caption).foregroundStyle(.secondary)
                        Text(c.preview).font(.system(.caption2, design: .monospaced))
                            .lineLimit(12).textSelection(.enabled)
                    }
                    .padding(.vertical, 2)
                }
            }
            Section {
                Button("Save test send") {
                    NBProbeStore.testRecipient = recipient
                    NBProbeStore.testBody = testBody
                    savedRecipient = NBProbeStore.testRecipient ?? ""
                }
                Button("Refresh") { captures = NBProbeStore.captures() }
                Button("Clear all", role: .destructive) { NBProbeStore.clear(); captures = [] }
            }
        }
        .navigationTitle("NB Probe")
        .onAppear { captures = NBProbeStore.captures() }
    }
}
#endif
