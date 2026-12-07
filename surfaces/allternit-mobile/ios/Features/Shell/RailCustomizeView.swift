import SwiftUI

// Shell IA 2026-12-04 (I3): the parts of the drawer's customize mode, started
// from the ⋯ beside More (same rules as web W3, allternit-ai #1652). Every
// action is a tap: the grip opens Move up / Move down, + opens the picker,
// − asks before it deletes, × removes an item.

/// "Customizing your rail · Done". While a chat waits for a section the line
/// becomes the hint, with Cancel.
struct RailCustomizeBanner: View {
    /// "Tap a section to add …" while a chat is picked, else nil.
    let hint: String?
    let onCancelHint: () -> Void
    let onDone: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "slider.horizontal.3")
                .font(.system(size: 13, weight: .medium))
                .accessibilityHidden(true)
            Text(hint ?? "Customizing your rail")
                .font(.system(size: 14))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.updatesFrequently)
            if hint != nil {
                Button("Cancel", action: onCancelHint)
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("railCustomizeCancelPick")
            }
            Button("Done", action: onDone)
                .font(.system(size: 14, weight: .semibold))
                .frame(minHeight: 44)
                .accessibilityIdentifier("railCustomizeDone")
        }
        .foregroundColor(Color("TextPrimary"))
        .buttonStyle(.plain)
        .padding(.leading, 12)
        .padding(.trailing, 12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("railCustomizing")
    }
}

/// The grip on a section or an item. A tap opens Move up / Move down.
struct RailGripMenu: View {
    /// What moves, e.g. "Work" or "Projects".
    let label: String
    let canUp: Bool
    let canDown: Bool
    let onMove: (_ delta: Int) -> Void

    var body: some View {
        Menu {
            Button { onMove(-1) } label: { Label("Move up", systemImage: "arrow.up") }
                .disabled(!canUp)
            Button { onMove(1) } label: { Label("Move down", systemImage: "arrow.down") }
                .disabled(!canDown)
        } label: {
            Image(systemName: "line.3.horizontal")
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(Color("TextTertiary"))
                .frame(width: 32, height: 44)
                .contentShape(Rectangle())
        }
        .disabled(!canUp && !canDown)
        .accessibilityLabel("Move \(label)")
        .accessibilityHint("Opens Move up and Move down")
    }
}

/// "+ New section", at the end of the sections while customizing.
struct RailNewSectionRow: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: "plus")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(width: 20)
                Text("New section")
                    .font(.system(size: 16, weight: .medium))
                Spacer(minLength: 0)
            }
            .foregroundColor(Color("AccentPrimary"))
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(DrawerRowPressStyle())
        .accessibilityIdentifier("railNewSection")
    }
}

/// "Recents · show 3 5 10": how many recents the drawer shows (device-local).
struct RailRecentsCountSetting: View {
    let value: Int
    let onChange: (Int) -> Void

    var body: some View {
        HStack(spacing: 4) {
            ForEach(ShellIA.recentsOptions, id: \.self) { n in
                let on = value == n
                Button {
                    Haptics.selection()
                    onChange(n)
                } label: {
                    Text("\(n)")
                        .font(.system(size: 13, weight: .semibold))
                        .monospacedDigit()
                        .foregroundColor(on ? Color("BgPrimary") : Color("TextSecondary"))
                        .frame(minWidth: 30, minHeight: 26)
                        .background(Capsule().fill(on ? Color("TextPrimary") : Color("FillNeutral")))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Show \(n) recents")
                .accessibilityAddTraits(on ? .isSelected : [])
                .accessibilityIdentifier("railRecentsCount\(n)")
            }
        }
    }
}

/// The + picker of a section: ACI views and chats, with search. A tap adds
/// the row; a tap on a row already in the section takes it out again.
struct RailAddToSectionSheet: View {
    @ObservedObject var store: RailSectionsStore
    let sectionId: String
    /// Chats that can live in a section, newest first.
    let chats: [AgentSession]

    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    private static let chatLimitIdle = 8
    private static let chatLimitSearch = 30

    private var section: RailSection? { store.sections.first { $0.id == sectionId } }

    private var q: String { query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }

    private var views: [String] {
        ShellIA.aciViewIds.filter { q.isEmpty || RailViewMeta.label($0).lowercased().contains(q) }
    }

    private var shownChats: [AgentSession] {
        let matches = chats.filter { q.isEmpty || $0.displayTitle.lowercased().contains(q) }
        return Array(matches.prefix(q.isEmpty ? Self.chatLimitIdle : Self.chatLimitSearch))
    }

    var body: some View {
        NavigationStack {
            List {
                if !views.isEmpty {
                    Section("Views from ACI") {
                        ForEach(views, id: \.self) { id in
                            row(title: RailViewMeta.label(id), symbol: RailViewMeta.symbol(id), item: .view(id))
                                .accessibilityIdentifier("railPickerView-\(id)")
                        }
                    }
                }
                if !shownChats.isEmpty {
                    Section("Chats") {
                        ForEach(shownChats) { session in
                            row(title: session.displayTitle, symbol: "bubble.left", item: .session(session.id))
                                .accessibilityIdentifier("railPickerChat")
                        }
                    }
                }
                if views.isEmpty && shownChats.isEmpty {
                    Text("No views or chats match")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(maxWidth: .infinity, alignment: .center)
                        .padding(.vertical, 16)
                        .listRowBackground(Color.clear)
                }
            }
            .listStyle(.insetGrouped)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search views and chats")
            .navigationTitle("Add to \(section?.name ?? "section")")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                        .accessibilityIdentifier("railPickerDone")
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        // The section was deleted elsewhere: nothing to add to.
        .onChange(of: section == nil) { _, gone in if gone { dismiss() } }
    }

    private func row(title: String, symbol: String, item: RailSectionItem) -> some View {
        let isIn = section?.items.contains(item) ?? false
        return Button {
            Haptics.selection()
            store.toggleItem(item, in: sectionId)
        } label: {
            HStack(spacing: 12) {
                Image(systemName: symbol)
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 22)
                Text(title)
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: isIn ? "checkmark" : "plus")
                    .font(.system(size: 14, weight: isIn ? .bold : .regular))
                    .foregroundColor(isIn ? Color("AccentPrimary") : Color("TextTertiary"))
            }
            .frame(minHeight: 36)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityValue(isIn ? "In this section" : "")
        .accessibilityHint(isIn ? "Tap to take it out" : "Tap to add it")
        .accessibilityAddTraits(isIn ? .isSelected : [])
    }
}

/// The one bottom row of every drawer (Home, Code and Bots): "ACI" with its subtitle opens ACI,
/// the ⋯ opens Edit rail. Shared so the three drawers sit at the same height.
struct DrawerAciRow: View {
    let onOpenAci: () -> Void
    let onMore: () -> Void

    var body: some View {
        HStack(spacing: 0) {
            Button {
                Haptics.light()
                onOpenAci()
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "square.grid.2x2")
                        .font(.system(size: 15, weight: .medium))
                        .frame(width: 24)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("ACI")
                            .font(.system(size: 16))
                        Text("Allternit Computer Interface")
                            .font(.system(size: 11))
                            .foregroundColor(Color("TextTertiary"))
                    }
                    Spacer(minLength: 0)
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.leading, 12)
                .frame(minHeight: 48)
                .contentShape(Rectangle())
            }
            .buttonStyle(DrawerRowPressStyle())
            .accessibilityHint("Opens ACI, where every view lives")
            .accessibilityIdentifier("drawerMore")

            Button {
                Haptics.light()
                onMore()
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextTertiary"))
                    .padding(.horizontal, 12)
                    .frame(minWidth: 64, minHeight: 48)
                    .contentShape(Rectangle())
            }
            .buttonStyle(DrawerRowPressStyle())
            .accessibilityLabel("Edit rail")
            .accessibilityHint("Add sections, views and pinned chats, and set how many recents show")
            .accessibilityIdentifier("drawerMoreCustomize")
        }
        .padding(.horizontal, 8)
    }
}
