import SwiftUI

// Shell IA 2026-12-04 (I3): the user's own sections in the Home and Code
// drawers, between Pinned and Recents (same rules as web W3, allternit-ai
// #1652). A section folds, renames inline, and holds ACI views (they open
// their iOS screens) and chats. Chats arrive from the + picker, or by tapping
// a chat in customize mode and then the section. Customize mode adds the
// grip (Move up / Move down), +, − (asks first) and × per item. Ships with
// no sections: with none and customize off, this draws nothing.
//
// Rows only: the drawer's List hosts them.

struct RailSectionsView<SessionRow: View>: View {
    @ObservedObject var store: RailSectionsStore
    let customizing: Bool
    /// Every loaded session, to draw chat items.
    let sessionsById: [String: AgentSession]
    /// Draws a chat item outside customize mode (the drawer's own row).
    @ViewBuilder let sessionRow: (AgentSession) -> SessionRow
    let onOpenView: (String) -> Void
    /// The + of a section (the host presents the picker).
    let onAdd: (String) -> Void
    /// Click path: the chat picked in customize mode, waiting for a section tap.
    let pendingSession: AgentSession?
    let onPendingConsumed: () -> Void
    /// The section whose name is being edited (a new section starts here).
    @Binding var renamingId: String?
    let onNewSection: () -> Void

    @EnvironmentObject private var modeStore: AppModeStore
    @State private var confirmDelete: String?
    @ReducedMotion private var reduceMotion

    var body: some View {
        ForEach(Array(store.sections.enumerated()), id: \.element.id) { index, section in
            header(section, index: index)
            if section.open || customizing {
                items(section)
            }
        }
        if customizing {
            RailNewSectionRow(action: onNewSection)
                .sectionRow()
        }
    }

    // MARK: Header

    @ViewBuilder
    private func header(_ section: RailSection, index: Int) -> some View {
        if customizing && confirmDelete == section.id {
            deleteConfirm(section)
        } else {
            HStack(spacing: 4) {
                if customizing {
                    RailGripMenu(
                        label: section.name,
                        canUp: index > 0,
                        canDown: index < store.sections.count - 1
                    ) { delta in
                        Haptics.selection()
                        store.moveSection(from: index, to: index + delta)
                        announce("\(section.name) moved to position \(index + delta + 1) of \(store.sections.count)")
                    }
                }
                if renamingId == section.id {
                    RailSectionNameField(initial: section.name) { name in
                        if let name { store.renameSection(section.id, to: name) }
                        renamingId = nil
                    }
                } else if let pending = pendingSession {
                    Button {
                        Haptics.light()
                        store.addItem(.session(pending.id), to: section.id)
                        announce("Added \(pending.displayTitle) to \(section.name)")
                        onPendingConsumed()
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "plus.circle")
                                .font(.system(size: 16))
                                .frame(width: 20)
                            Text("Add to \(section.name)")
                                .font(.system(size: 16, weight: .semibold))
                                .lineLimit(1)
                            Spacer(minLength: 0)
                        }
                        .foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44)
                        .background(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .fill(Color("FillNeutral"))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(Color("AccentPrimary"), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("railSectionTarget")
                } else if customizing {
                    Button {
                        renamingId = section.id
                    } label: {
                        HStack(spacing: 6) {
                            Text(section.name)
                                .font(.system(size: 16, weight: .semibold))
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Image(systemName: "pencil")
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextTertiary"))
                            Spacer(minLength: 0)
                        }
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Rename \(section.name)")
                    .accessibilityIdentifier("railSectionName")
                } else {
                    Button {
                        Haptics.light()
                        withAnimation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.86)) {
                            store.toggleSection(section.id)
                        }
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "folder")
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 20)
                            Text(section.name)
                                .font(.system(size: 16, weight: .semibold))
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.down")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundColor(Color("TextTertiary"))
                                .rotationEffect(.degrees(section.open ? 0 : -90))
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(DrawerRowPressStyle())
                    .accessibilityLabel(section.name)
                    .accessibilityValue(section.open ? "Expanded" : "Collapsed")
                    .accessibilityHint(section.open ? "Folds the section" : "Unfolds the section")
                    .accessibilityIdentifier("railSectionToggle")
                }
                if customizing && renamingId != section.id && pendingSession == nil {
                    iconButton("plus.circle", color: Color("AccentPrimary"), label: "Add views or chats to \(section.name)", id: "railSectionAdd") {
                        onAdd(section.id)
                    }
                    iconButton("minus.circle", color: Theme.statusError, label: "Delete \(section.name)", id: "railSectionDelete") {
                        confirmDelete = section.id
                    }
                }
            }
            .padding(.top, index == 0 ? 6 : 2)
            .sectionRow()
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("railSection-\(section.id)")
        }
    }

    private func deleteConfirm(_ section: RailSection) -> some View {
        HStack(spacing: 10) {
            Text("Delete “\(section.name)”?")
                .font(.system(size: 15))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Delete") {
                Haptics.medium()
                confirmDelete = nil
                store.removeSection(section.id)
                announce("\(section.name) deleted")
            }
            .font(.system(size: 15, weight: .semibold))
            .foregroundColor(Theme.statusError)
            .frame(minHeight: 44)
            .accessibilityIdentifier("railSectionDeleteConfirm")
            Button("Cancel") { confirmDelete = nil }
                .font(.system(size: 15))
                .foregroundColor(Color("TextSecondary"))
                .frame(minHeight: 44)
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        .padding(.vertical, 2)
        .sectionRow()
        .accessibilityElement(children: .contain)
    }

    // MARK: Items

    @ViewBuilder
    private func items(_ section: RailSection) -> some View {
        if section.items.isEmpty {
            Text(customizing ? "Tap + to add views or chats" : "Nothing here yet")
                .font(.system(size: 13))
                .foregroundColor(Color("TextTertiary"))
                .padding(.leading, 44)
                .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                .sectionRow()
        } else if customizing {
            ForEach(Array(section.items.enumerated()), id: \.element) { i, item in
                customizeItemRow(section, item: item, index: i)
            }
            .onMove { from, to in store.moveItems(in: section.id, fromOffsets: from, toOffset: to) }
        } else {
            ForEach(section.items, id: \.self) { item in
                // A view that is a Big preview shows only as its card at the top.
                if item.kind == .view, ACIHomeStore.shared.isBig(item.id, in: modeStore.shellMode) {
                    EmptyView()
                } else if item.kind == .view, RailViewMeta.isView(item.id) {
                    Button {
                        Haptics.light()
                        onOpenView(item.id)
                    } label: {
                        QuietSessionRow(title: RailViewMeta.label(item.id), glyph: RailViewMeta.symbol(item.id)) { EmptyView() }
                    }
                    .buttonStyle(DrawerRowPressStyle())
                    .padding(.leading, 12)
                    .sectionRow()
                    .accessibilityIdentifier("railSectionView-\(item.id)")
                } else if item.kind == .session, let session = sessionsById[item.id] {
                    // A deleted (or not yet loaded) chat shows nothing; customize mode can still remove it.
                    sessionRow(session)
                        .padding(.leading, 12)
                        .sectionRow()
                }
            }
        }
    }

    private func customizeItemRow(_ section: RailSection, item: RailSectionItem, index: Int) -> some View {
        let label = itemLabel(item)
        let known = item.kind == .view ? RailViewMeta.isView(item.id) : sessionsById[item.id] != nil
        return HStack(spacing: 6) {
            RailGripMenu(label: label, canUp: index > 0, canDown: index < section.items.count - 1) { delta in
                Haptics.selection()
                store.moveItem(in: section.id, from: index, to: index + delta)
                announce("\(label) moved to position \(index + delta + 1) of \(section.items.count)")
            }
            Image(systemName: item.kind == .view ? RailViewMeta.symbol(item.id) : "bubble.left")
                .font(.system(size: 15))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 20)
                .accessibilityHidden(true)
            Text(label)
                .font(.system(size: 16))
                .foregroundColor(known ? Color("TextPrimary") : Color("TextTertiary"))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            iconButton("xmark", color: Color("TextTertiary"), size: 12, label: "Remove \(label) from \(section.name)", id: "railSectionItemRemove") {
                Haptics.light()
                store.removeItem(item, from: section.id)
                announce("\(label) removed from \(section.name)")
            }
        }
        .padding(.leading, 12)
        .frame(minHeight: 44)
        .sectionRow()
        .accessibilityElement(children: .contain)
    }

    // MARK: Helpers

    private func itemLabel(_ item: RailSectionItem) -> String {
        switch item.kind {
        case .view: return RailViewMeta.label(item.id)
        case .session: return sessionsById[item.id]?.displayTitle ?? "Chat"
        }
    }

    private func iconButton(_ symbol: String, color: Color, size: CGFloat = 18, label: String, id: String,
                            action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: size, weight: .medium))
                .foregroundColor(color)
                .frame(width: 40, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private func announce(_ text: String) {
        UIAccessibility.post(notification: .announcement, argument: text)
    }
}

/// Inline name field of a section. Return or leaving the field saves; a
/// blank name keeps the old one. `onDone(nil)` = cancelled.
struct RailSectionNameField: View {
    let initial: String
    let onDone: (String?) -> Void

    @State private var draft: String
    @State private var finished = false
    @FocusState private var focused: Bool

    init(initial: String, onDone: @escaping (String?) -> Void) {
        self.initial = initial
        self.onDone = onDone
        _draft = State(initialValue: initial)
    }

    var body: some View {
        HStack(spacing: 6) {
            TextField("Section name", text: $draft)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .textInputAutocapitalization(.words)
                .submitLabel(.done)
                .focused($focused)
                .onSubmit { finish(draft) }
                .padding(.horizontal, 10)
                .frame(minHeight: 40)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("FillNeutral")))
                .accessibilityIdentifier("railSectionNameField")
            Button("Save") { finish(draft) }
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .frame(minHeight: 44)
                .buttonStyle(.plain)
        }
        .padding(.leading, 8)
        .onAppear {
            // Give the List a beat to place the row before the keyboard comes up.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { focused = true }
        }
        .onChange(of: focused) { was, now in
            if was && !now { finish(draft) }
        }
    }

    private func finish(_ name: String?) {
        guard !finished else { return }
        finished = true
        onDone(name)
    }
}

private extension View {
    /// A drawer List row (the drawer's `drawerRow()`).
    func sectionRow() -> some View { drawerRow() }
}
