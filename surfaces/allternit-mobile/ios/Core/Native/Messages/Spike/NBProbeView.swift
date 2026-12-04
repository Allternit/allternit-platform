#if DEBUG
import SwiftUI

/// Debug screen: lists what the NB probe intents captured on this device.
struct NBProbeView: View {
    @State private var captures: [NBProbeStore.Capture] = []

    var body: some View {
        List {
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
                Button("Refresh") { captures = NBProbeStore.captures() }
                Button("Clear all", role: .destructive) { NBProbeStore.clear(); captures = [] }
            }
        }
        .navigationTitle("NB Probe")
        .onAppear { captures = NBProbeStore.captures() }
    }
}
#endif
