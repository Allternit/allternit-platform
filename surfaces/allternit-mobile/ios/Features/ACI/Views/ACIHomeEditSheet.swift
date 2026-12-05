import SwiftUI

/// ✎ Edit ACI home (Shell IA 12-04; web AciEditSheet): Layout (List · Grid ·
/// Deck), Widgets on/off, Views (drag to reorder, Big, hide), Reset to the
/// default order O5. The ACI drawer's "Views ⋯" opens the same sheet; both
/// write ACIHomeStore, so ACI home and the drawer list stay one list.
struct ACIHomeEditSheet: View {
    @ObservedObject private var store = ACIHomeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var confirmReset = false

    private static let widgetLabels: [String: String] = [
        "computers": "Computers online",
        "needs-you": "Needs you",
        "next-task": "Next task",
    ]

    var body: some View {
        NavigationStack {
            List {
                Section("Layout") {
                    HStack {
                        Text("Show as \(store.layout.label)")
                            .font(.system(size: 16))
                            .foregroundColor(Color("TextPrimary"))
                        Spacer(minLength: 0)
                        // The one cycling control: shows the current layout, a tap goes to the next.
                        OverviewLayoutSwitch(
                            value: Binding(get: { store.layout }, set: { store.setLayout($0) })
                        )
                        .accessibilityIdentifier("aciEditLayoutSwitch")
                    }
                    .listRowBackground(Color("BgPanel"))
                }

                Section("Widgets") {
                    ForEach(ACIHomeStore.widgetIds, id: \.self) { id in
                        Toggle(Self.widgetLabels[id] ?? id, isOn: Binding(
                            get: { store.showsWidget(id) },
                            set: { _ in store.toggleWidget(id) }
                        ))
                        .tint(Color("AccentPrimary"))
                        .listRowBackground(Color("BgPanel"))
                    }
                }

                Section {
                    ForEach(store.order, id: \.self) { id in
                        viewRow(id)
                            .listRowBackground(Color("BgPanel"))
                    }
                    .onMove { store.move(fromOffsets: $0, toOffset: $1) }
                } header: {
                    Text("Views")
                } footer: {
                    Text("Drag to reorder. Big views get wide cards on ACI home and sit on top of the ACI list.")
                }

                Section {
                    Button("Reset to default", role: .destructive) { confirmReset = true }
                        .listRowBackground(Color("BgPanel"))
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .environment(\.editMode, .constant(.active))
            .navigationTitle("Edit ACI home")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog("Reset ACI home?", isPresented: $confirmReset, titleVisibility: .visible) {
                Button("Reset", role: .destructive) { store.reset() }
            } message: {
                Text("Puts every view back in the default order, shows them all, makes Browser and Computers Big, and turns every widget on.")
            }
        }
    }

    private func viewRow(_ id: String) -> some View {
        let hidden = store.isHidden(id)
        let big = store.isBig(id)
        return HStack(spacing: 10) {
            Image(systemName: ACIViewMeta.symbol(id))
                .font(.system(size: 15))
                .foregroundColor(Color(hidden ? "TextTertiary" : "TextSecondary"))
                .frame(width: 24)
            Text(ACIViewMeta.label(id))
                .font(.system(size: 16))
                .foregroundColor(Color(hidden ? "TextTertiary" : "TextPrimary"))
                .lineLimit(1)
            Spacer(minLength: 4)
            Button {
                Haptics.selection()
                store.toggleBig(id)
            } label: {
                Text("Big")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color(big ? "OnAccent" : "TextSecondary"))
                    .padding(.horizontal, 10)
                    .frame(height: 28)
                    .background(Capsule().fill(big ? Color("TextPrimary") : Color("FillNeutral")))
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(big ? "Big, on" : "Big, off")
            .accessibilityHint("Wide card on ACI home")
            Menu {
                Button("Move up") { store.move(id, by: -1) }
                Button("Move down") { store.move(id, by: 1) }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 36, height: 36)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Move \(ACIViewMeta.label(id))")
            Button {
                Haptics.selection()
                store.toggleHidden(id)
            } label: {
                Image(systemName: hidden ? "plus.circle.fill" : "minus.circle.fill")
                    .font(.system(size: 20))
                    .foregroundColor(Color(hidden ? "AccentPrimary" : "TextTertiary"))
                    .frame(width: 36, height: 36)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(hidden ? "Show \(ACIViewMeta.label(id))" : "Hide \(ACIViewMeta.label(id))")
        }
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: "Move up") { store.move(id, by: -1) }
        .accessibilityAction(named: "Move down") { store.move(id, by: 1) }
        .accessibilityIdentifier("aciEditRow\(id)")
    }
}
