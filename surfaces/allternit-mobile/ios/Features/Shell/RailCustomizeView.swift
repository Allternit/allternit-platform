import SwiftUI

// Shell IA 2026-12-04 (I3): the parts of the drawer's arrange mode, started
// from Customize > Sidebar > Put chats into sections (same rules as web W3, allternit-ai #1652). Every
// action is a tap: the grip opens Move up / Move down, + opens the picker,
// − asks before it deletes, × removes an item.

/// "Tap a chat, then a section · Done". While a chat waits for a section the line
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
            Text(hint ?? "Tap a chat, then a section")
                .font(.system(size: 14))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.updatesFrequently)
            if hint != nil {
                Button("Cancel", action: onCancelHint)
                    .font(.system(size: 14))
                    .foregroundColor(Color.lookSecondary)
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
                .foregroundColor(Color.lookTertiary)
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
                        .foregroundColor(Color.lookSecondary)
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
                    .foregroundColor(Color.lookSecondary)
                    .frame(width: 22)
                Text(title)
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: isIn ? "checkmark" : "plus")
                    .font(.system(size: 14, weight: isIn ? .bold : .regular))
                    .foregroundColor(isIn ? Color("AccentPrimary") : Color.lookTertiary)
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

/// The locked bottom row of the Home and Code drawers: "ACI" with its subtitle opens ACI.
struct DrawerAciRow: View {
    let onOpenAci: () -> Void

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
                            .foregroundColor(Color.lookTertiary)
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
        }
        .padding(.horizontal, 8)
    }
}

// MARK: - Sidebar editor (Customize > Sidebar)

extension View {
    /// A Customize page: the sheet's plain colour, no cards.
    func customizeList() -> some View {
        listStyle(.grouped)
            .listSectionSpacing(.compact)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .toggleStyle(CustomizeSwitchStyle())
    }

    /// Rows straight on the page, with no card or lines.
    func customizeRows() -> some View {
        listRowBackground(Color.clear).listRowSeparator(.hidden)
    }
}

/// The system switch, green when on; a grey track under it keeps off easy to see on a plain page.
struct CustomizeSwitchStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 10) {
            configuration.label
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityHidden(true)
            Toggle(isOn: configuration.$isOn) { configuration.label }
                .labelsHidden()
                .toggleStyle(.switch)
                .tint(Color(hex: "#2E9E5B"))
                .background(Capsule().fill(Color("TextPrimary").opacity(configuration.isOn ? 0 : 0.2)))
        }
        .frame(minHeight: 44)
    }
}

/// A Customize section title, with its one action on the right.
struct CustomizeHeader<Action: View>: View {
    let title: String
    let action: Action

    init(_ title: String, @ViewBuilder action: () -> Action) {
        self.title = title
        self.action = action()
    }

    var body: some View {
        HStack(spacing: 8) {
            Text(title)
                .font(.subheadline.weight(.medium))
                .foregroundColor(Color("TextSecondary"))
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            action
                .font(.subheadline.weight(.medium))
                .foregroundColor(Color("TextSecondary"))
                .buttonStyle(.borderless)
        }
        .textCase(nil)
    }
}

extension CustomizeHeader where Action == EmptyView {
    init(_ title: String) { self.init(title) { EmptyView() } }
}

/// Edits one mode's drawer without changing the app's mode (web SidebarTab.tsx): tabs in two groups,
/// widgets, recents, sections and the mode switcher. Every change applies at once.
struct SidebarEditor: View {
    @Binding var mode: ShellMode
    /// Closes the sheet and starts the drawer's "Put chats into sections".
    let onArrange: () -> Void
    /// Opens the ACI tab (dock and widgets).
    let onOpenAci: () -> Void

    @EnvironmentObject private var modeStore: AppModeStore
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var sessionStore = ShellSessionsStore.shared
    @ObservedObject private var sections = RailSectionsStore.shared
    @ObservedObject private var pins = RailPinsStore.shared
    @ObservedObject private var aciStore = ACIHomeStore.shared
    @ObservedObject private var railViews = RailViewsStore.shared
    @ObservedObject private var modes = ModesPrefs.shared
    @State private var adding = false
    @State private var picker: PickerTarget?
    @State private var renameId: String?
    @State private var renameDraft = ""
    @State private var deleteId: String?

    private struct PickerTarget: Identifiable { let id: String }

    /// Back to the shipped tabs, dock, widgets and recents of one drawer.
    @MainActor
    static func reset(_ mode: ShellMode) {
        RailViewsStore.shared.reset(mode)
        if mode == .aci { ACIHomeStore.shared.resetAciLayout() } else { ACIHomeStore.shared.resetBig(for: mode) }
    }

    private var tabs: SidebarTabs { mode == .aci ? aciStore.tabs : railViews.tabs(for: mode) }
    private func change(_ edit: (inout SidebarTabs) -> Void) {
        var next = tabs
        edit(&next)
        guard next != tabs else { return }
        if mode == .aci { aciStore.setTabs(next) } else { railViews.setTabs(next, in: mode) }
    }
    private var addable: [String] {
        let shown = tabs.all
        return (mode == .aci ? ShellIA.aciItemIds : ShellIA.aciViewIds).filter { !shown.contains($0) }
    }
    private var modeChats: [AgentSession] {
        sessionStore.sessions.filter { $0.active && !$0.archived && ShellSessionsStore.belongs($0, to: mode) }
    }

    var body: some View {
        VStack(spacing: 0) {
            SidebarModePicker(mode: $mode)
                .padding(.horizontal, 20)
                .padding(.top, 14)
                .padding(.bottom, 4)
            List {
                tabRows
                widgetSlots
                if mode == .home || mode == .code {
                    recents
                    sectionRows
                }
                if mode == .aci {
                    Section {
                        Button(action: onOpenAci) { linkRow("Dock and widgets", symbol: "desktopcomputer") }
                            .accessibilityIdentifier("customizeOpenAci")
                    }
                    .customizeRows()
                }
                switcher
            }
            .customizeList()
            // An open Add list belongs to the drawer it was opened for.
            .onChange(of: mode) { _, _ in adding = false }
            // Escape closes the open Add list first, then the sheet.
            .accessibilityAction(.escape) { if adding { adding = false } else { dismiss() } }
        }
        .task { if !sessionStore.hasLoaded { await sessionStore.load() } }
        .sheet(item: $picker) { target in
            RailAddToSectionSheet(store: sections, sectionId: target.id, chats: modeChats)
        }
        .alert("Section name", isPresented: Binding(get: { renameId != nil }, set: { if !$0 { renameId = nil } })) {
            TextField("Name", text: $renameDraft)
            Button("Cancel", role: .cancel) { renameId = nil }
            Button("Save") {
                if let id = renameId { sections.renameSection(id, to: renameDraft) }
                renameId = nil
            }
        }
        .alert("Delete this section?", isPresented: Binding(get: { deleteId != nil }, set: { if !$0 { deleteId = nil } })) {
            Button("Cancel", role: .cancel) { deleteId = nil }
            Button("Delete", role: .destructive) {
                if let id = deleteId { sections.removeSection(id) }
                deleteId = nil
            }
        } message: {
            Text("The views and chats in it stay where they are.")
        }
        .accessibilityIdentifier("customizeSidebar")
    }

    // MARK: Tabs

    private var tabRows: some View {
        Section {
            if adding {
                ForEach(addable, id: \.self) { id in
                    Button {
                        Haptics.selection()
                        change { $0.add(id) }
                        say("\(ACIViewMeta.label(id)) added at the top")
                        if addable.isEmpty { adding = false }
                    } label: {
                        HStack(spacing: 12) {
                            tabName(id).foregroundColor(Color("TextSecondary"))
                            Image(systemName: "plus").foregroundColor(Color("TextSecondary")).accessibilityHidden(true)
                        }
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Add \(ACIViewMeta.label(id))")
                    .accessibilityIdentifier("customizeAddTab-\(id)")
                }
            }
            // One list with the split inside it, so a drag can cross from one group to the other.
            ForEach(tabs.rows, id: \.self) { id in
                if id == SidebarTabs.split {
                    Text("Tabs at the bottom")
                        .font(.subheadline.weight(.medium))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(minHeight: 36, alignment: .bottomLeading)
                        .accessibilityAddTraits(.isHeader)
                        .moveDisabled(true)
                } else {
                    tabRow(id, low: tabs.bottom.contains(id))
                }
            }
            .onMove { source, destination in change { $0.move(fromOffsets: source, toOffset: destination) } }
            if mode != .aci {
                HStack(spacing: 12) {
                    Image(systemName: mode == .bots ? "person.2" : "square.grid.2x2").frame(width: 24)
                    Text(mode == .bots ? "Group chats" : "ACI")
                    Spacer(minLength: 0)
                    Text("Always here").font(.footnote).foregroundColor(Color("TextSecondary"))
                    Image(systemName: "lock").font(.footnote).foregroundColor(Color("TextSecondary")).accessibilityHidden(true)
                }
                .foregroundColor(Color("TextPrimary"))
                .frame(minHeight: 44)
                .moveDisabled(true)
                .accessibilityElement(children: .combine)
            }
        } header: {
            CustomizeHeader("Tabs at the top") {
                if !addable.isEmpty || adding {
                    Button { adding.toggle() } label: {
                        Label(adding ? "Done" : "Add", systemImage: adding ? "xmark" : "plus")
                            .frame(minWidth: 44, minHeight: 44, alignment: .trailing)
                            .contentShape(Rectangle())
                    }
                    .keyboardShortcut(adding ? KeyboardShortcut.cancelAction : nil)
                    .accessibilityLabel(adding ? "Done adding tabs" : "Add a tab")
                    .accessibilityIdentifier("customizeAddTab")
                }
            }
        }
        .customizeRows()
        .environment(\.editMode, .constant(.active))
    }

    private func tabName(_ id: String) -> some View {
        HStack(spacing: 12) {
            ACIViewIcon(id: id).frame(width: 24).accessibilityHidden(true)
            Text(ACIViewMeta.label(id)).frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func tabRow(_ id: String, low: Bool) -> some View {
        let name = ACIViewMeta.label(id)
        return HStack(spacing: 0) {
            tabName(id).foregroundColor(Color("TextPrimary"))
            iconButton(low ? "arrow.up.to.line" : "arrow.down.to.line", label: "Move \(name) to the \(low ? "top" : "bottom")") {
                change { $0.flip(id) }
                say("\(name) moved to the \(low ? "top" : "bottom")")
            }
            .accessibilityIdentifier("customizeFlip-\(id)")
            iconButton("minus", label: "Remove \(name)") {
                change { $0.remove(id) }
                say("\(name) removed")
            }
        }
        .accessibilityIdentifier("editTabRow-\(id)")
    }

    private func iconButton(_ symbol: String, label: String, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.selection()
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(label)
    }

    private func say(_ text: String) { AccessibilityNotification.Announcement(text).post() }

    private func linkRow(_ title: String, symbol: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: symbol).frame(width: 24)
            Text(title).frame(maxWidth: .infinity, alignment: .leading)
            Image(systemName: "chevron.right").font(.footnote.weight(.semibold))
        }
        .foregroundColor(Color("TextSecondary"))
        .frame(minHeight: 44)
        .contentShape(Rectangle())
    }

    // MARK: Widgets

    private var widgetSlots: some View {
        Section {
            HStack(spacing: 10) {
                ForEach(0..<ShellIA.aciMaxBig, id: \.self) { widgetSlot($0) }
            }
            .fixedSize(horizontal: false, vertical: true)
        } header: { CustomizeHeader("Widgets") }
        .customizeRows()
    }

    private func widgetSlot(_ slot: Int) -> some View {
        let picked = aciStore.big(for: mode)
        let id: String? = picked.indices.contains(slot) ? picked[slot] : nil
        let options = (ShellIA.aciModeItemIds + ShellIA.aciViewIds).filter { $0 == id || !picked.contains($0) }
        return Menu {
            Picker("Widget \(slot + 1)", selection: Binding<String>(get: { id ?? "" }, set: { next in
                if next.isEmpty { aciStore.removeBig(slot, mode: mode) } else { aciStore.setBig(slot: slot, id: next, mode: mode) }
            })) {
                Text("None").tag("")
                ForEach(options, id: \.self) { option in
                    Label(ACIViewMeta.label(option), systemImage: ACIViewMeta.symbol(option)).tag(option)
                }
            }
            .pickerStyle(.inline)
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                if let id { ACIViewIcon(id: id, size: 18) } else { Image(systemName: "plus").font(.system(size: 18)) }
                Spacer(minLength: 0)
                HStack(spacing: 4) {
                    Text(id.map(ACIViewMeta.label) ?? "Add a widget")
                        .font(.subheadline.weight(.semibold))
                        .multilineTextAlignment(.leading)
                    Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
                }
                if let id {
                    Text(ACIViewMeta.mode(id) == nil ? "Live view" : "Latest chats")
                        .font(.footnote)
                        .foregroundColor(Color("TextSecondary"))
                }
            }
            .foregroundColor(Color(id == nil ? "TextSecondary" : "TextPrimary"))
            .padding(12)
            .frame(maxWidth: .infinity, minHeight: 104, maxHeight: .infinity, alignment: .leading)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: id == nil ? [4, 3] : [])))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .accessibilityLabel("Widget \(slot + 1)")
        .accessibilityValue(id.map(ACIViewMeta.label) ?? "None")
        .accessibilityIdentifier("customizeWidget\(slot)")
    }

    // MARK: Recents and sections

    private func recentsFlag(_ field: String, _ value: Bool) -> Binding<Bool> {
        Binding(get: { value }, set: { railViews.set(field, $0, in: mode) })
    }

    private var recents: some View {
        Section {
            LookSegments(label: "Recents to show", value: railViews.recentsCount(for: mode),
                         options: RailRecentsPrefs.options.map { ($0, "\($0)") }) { railViews.set("recentsCount", $0, in: mode) }
                .accessibilityIdentifier("editRailCount")
            Toggle("Show more", isOn: recentsFlag("recentsMore", railViews.recentsMore(for: mode)))
                .accessibilityIdentifier("editRailMore")
            Toggle("See all in Sessions", isOn: recentsFlag("recentsSeeAll", railViews.recentsSeeAll(for: mode)))
                .accessibilityIdentifier("editRailSeeAll")
        } header: { CustomizeHeader("Recents to show") }
        .customizeRows()
    }

    @ViewBuilder
    private var sectionRows: some View {
        Section {
            ForEach(sections.sections) { section in
                HStack(spacing: 0) {
                    Button { picker = PickerTarget(id: section.id) } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "folder").frame(width: 24).accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(section.name)
                                Text(section.items.isEmpty ? "Empty" : "\(section.items.count) in this section")
                                    .font(.footnote).foregroundColor(Color("TextSecondary"))
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .foregroundColor(Color("TextPrimary"))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityHint("Choose the views and chats in it")
                    iconButton("pencil", label: "Rename \(section.name)") {
                        renameDraft = section.name
                        renameId = section.id
                    }
                    iconButton("minus", label: "Remove \(section.name)") { deleteId = section.id }
                }
            }
            .onMove { source, destination in
                guard let from = source.first else { return }
                sections.moveSection(from: from, to: destination > from ? destination - 1 : destination)
            }
        } header: {
            CustomizeHeader("Sections") {
                Button {
                    let id = sections.addSection()
                    renameDraft = sections.sections.first { $0.id == id }?.name ?? ""
                    renameId = id
                } label: {
                    Label("Add", systemImage: "plus")
                        .frame(minWidth: 44, minHeight: 44, alignment: .trailing)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Add a section")
                .accessibilityIdentifier("editRailNewSection")
            }
        }
        .customizeRows()
        .environment(\.editMode, .constant(.active))
        Section {
            // The drawer behind the sheet shows the app's own mode, so only that one can be arranged.
            if mode == modeStore.shellMode {
                Button(action: onArrange) { linkRow("Put chats into sections", symbol: "bubble.left") }
                    .accessibilityIdentifier("customizeArrange")
            }
            NavigationLink { RailPinPickerView(chats: modeChats) } label: {
                HStack(spacing: 12) {
                    Image(systemName: "pin").frame(width: 24)
                    Text("Pinned chats").frame(maxWidth: .infinity, alignment: .leading)
                    let count = modeChats.filter { pins.isPinned($0.id) }.count
                    if count > 0 { Text("\(count)") }
                }
                .foregroundColor(Color("TextSecondary"))
                .frame(minHeight: 44)
            }
            .accessibilityIdentifier("editRailPins")
        }
        .customizeRows()
    }

    // MARK: Mode switcher

    private var switcher: some View {
        Section {
            HStack(alignment: .top, spacing: 8) {
                ForEach(SwitcherPlace.allCases) { place in
                    let on = SwitcherPlace.current(modes) == place
                    Button {
                        Haptics.selection()
                        place.apply(to: modes)
                    } label: {
                        VStack(spacing: 6) {
                            SwitcherPlacePicture(place: place)
                            Text(place.title)
                                .font(.footnote.weight(on ? .semibold : .regular))
                                .multilineTextAlignment(.center)
                        }
                        .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
                        .padding(7)
                        .frame(maxWidth: .infinity)
                        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(on ? Color("TextPrimary") : Color.clear, lineWidth: 2))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(place.title)
                    .accessibilityAddTraits(on ? .isSelected : [])
                    .accessibilityIdentifier("editModeSwitcherPlace-\(place.rawValue)")
                }
            }
            Toggle("Show \(mode.label) in the switcher", isOn: Binding(
                get: { !modes.hidden.contains(mode) },
                set: { if $0 == modes.hidden.contains(mode) { modes.toggleHidden(mode) } }
            ))
            .disabled(!modes.canHide(mode))
            .accessibilityIdentifier("customizeShowMode")
        } header: {
            CustomizeHeader("Mode switcher")
        } footer: {
            Text(modes.canHide(mode) ? "Drag the modes at the top to reorder them." : "One mode always stays in the switcher.")
        }
        .customizeRows()
    }
}

/// The four modes: tap one to edit its drawer, drag to reorder the switcher. A hidden mode is struck through.
private struct SidebarModePicker: View {
    @Binding var mode: ShellMode
    @ObservedObject private var modes = ModesPrefs.shared
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func move(_ m: ShellMode, to other: ShellMode) {
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { modes.move(m, to: other) }
    }

    private func neighbour(_ m: ShellMode, _ delta: Int) -> ShellMode? {
        guard let at = modes.order.firstIndex(of: m), modes.order.indices.contains(at + delta) else { return nil }
        return modes.order[at + delta]
    }

    var body: some View {
        HStack(spacing: 0) {
            ForEach(modes.order, id: \.self) { m in item(m) }
        }
        .padding(4)
        .background(Color("FillNeutral"), in: Capsule())
        .overlay(Capsule().strokeBorder(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Sidebar to edit")
    }

    private func item(_ m: ShellMode) -> some View {
        let on = mode == m
        let off = modes.hidden.contains(m)
        return Button {
            Haptics.selection()
            mode = m
        } label: {
            VStack(spacing: 2) {
                ModeGlyphView(kind: m.glyph, size: 18)
                Text(m.label)
                    .font(.system(size: 12, weight: .semibold))
                    .strikethrough(off)
                    .lineLimit(1)
            }
            .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
            .opacity(off ? 0.5 : 1)
            .frame(maxWidth: .infinity, minHeight: 52)
            .background {
                if on {
                    Capsule().fill(Color("BgPanel"))
                        .overlay(Capsule().strokeBorder(Color("BorderSubtle"), lineWidth: 1))
                        .shadow(color: .black.opacity(0.14), radius: 3, y: 1)
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .draggable(m.rawValue)
        .dropDestination(for: String.self) { items, _ in
            guard let dragged = items.first.flatMap(ShellMode.init(rawValue:)) else { return false }
            move(dragged, to: m)
            return true
        }
        .accessibilityLabel("\(m.label) sidebar")
        .accessibilityValue(off ? "Hidden from the switcher" : "")
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityAction(named: "Move left") { if let other = neighbour(m, -1) { move(m, to: other) } }
        .accessibilityAction(named: "Move right") { if let other = neighbour(m, 1) { move(m, to: other) } }
        .accessibilityIdentifier("editModeOrb-\(m.rawValue)")
    }
}

private enum SwitcherPlace: String, CaseIterable, Identifiable {
    case drawer, composer, both
    var id: String { rawValue }
    var title: String {
        switch self {
        case .drawer: return "Sidebar"
        case .composer: return "Message box"
        case .both: return "Both"
        }
    }

    @MainActor
    static func current(_ modes: ModesPrefs) -> SwitcherPlace {
        modes.inRail && modes.inComposer ? .both : modes.inComposer ? .composer : .drawer
    }

    /// On before off: turning off the only place is refused.
    @MainActor
    func apply(to modes: ModesPrefs) {
        if self != .composer { modes.setInRail(true) }
        if self != .drawer { modes.setInComposer(true) }
        if self == .composer { modes.setInRail(false) }
        if self == .drawer { modes.setInComposer(false) }
    }
}

/// A small drawing of the window, the switcher in the brand colour.
private struct SwitcherPlacePicture: View {
    let place: SwitcherPlace

    var body: some View {
        Canvas { context, size in
            let s = size.width / 72
            func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> Path {
                Path(roundedRect: CGRect(x: x * s, y: y * s, width: w * s, height: h * s), cornerRadius: r * s)
            }
            let ink = Color("TextPrimary"), brand = Color("BrandAccent")
            context.stroke(box(0.5, 0.5, 71, 45, 6), with: .color(ink.opacity(0.4)), lineWidth: 1)
            context.fill(box(22, 1, 0.8, 44, 0), with: .color(ink.opacity(0.3)))
            context.fill(box(30, 35, 34, 6, 3), with: .color(ink.opacity(0.28)))
            if place != .composer { context.fill(box(4, 5, 15, 6, 3), with: .color(brand)) }
            if place != .drawer { context.fill(box(30, 26, 17, 6, 3), with: .color(brand)) }
        }
        .aspectRatio(72.0 / 46.0, contentMode: .fit)
        .accessibilityHidden(true)
    }
}

extension Notification.Name {
    /// Customize > Sidebar > Put chats into sections: the drawer opens in its arrange mode.
    static let shellArrangeSections = Notification.Name("com.allternit.shellArrangeSections")
}

// MARK: - Bottom tabs in the drawer

/// The tabs a drawer keeps at the bottom, above its locked row. Past the cap the list scrolls
/// inside itself with a soft fade, so Recents keeps its room.
struct DrawerBottomTabs: View {
    let drawerHeight: CGFloat
    let onOpen: (String) -> Void

    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var railViews = RailViewsStore.shared
    @ObservedObject private var aciStore = ACIHomeStore.shared
    @ObservedObject private var nav = ACINavStore.shared
    @ObservedObject private var sheetTracker = ACIViewSheetTracker.shared
    private static let fade: CGFloat = 12
    private static let rowHeight: CGFloat = 44

    /// 30% of the drawer, less on a short window: Recents keeps at least 160 pt of what the header
    /// and footer leave. Never under a row and a half, so it still shows that it scrolls.
    private var cap: CGFloat { max(66, min(drawerHeight * 0.3, drawerHeight - 230 - 160)) }

    private var ids: [String] {
        modeStore.shellMode == .aci ? aciStore.tabs.bottom : railViews.tabs(for: modeStore.shellMode).bottom
    }

    /// The ACI drawer lights the view on screen, as its top rows do.
    private func lit(_ id: String) -> Bool {
        modeStore.shellMode == .aci && ACIViewRoute.isOnScreen(id, store: modeStore, nav: nav)
    }

    var body: some View {
        if !ids.isEmpty { list }
    }

    private var list: some View {
        let height = CGFloat(ids.count) * Self.rowHeight
        let scrolls = height > cap
        return ScrollView {
            VStack(spacing: 0) {
                ForEach(ids, id: \.self) { id in row(id) }
            }
        }
        .scrollBounceBehavior(.basedOnSize)
        .scrollIndicators(.hidden)
        .frame(height: min(height, cap))
        .mask {
            VStack(spacing: 0) {
                LinearGradient(colors: [.black.opacity(scrolls ? 0 : 1), .black], startPoint: .top, endPoint: .bottom).frame(height: Self.fade)
                Color.black
                LinearGradient(colors: [.black, .black.opacity(scrolls ? 0 : 1)], startPoint: .top, endPoint: .bottom).frame(height: Self.fade)
            }
        }
        .padding(.horizontal, 8)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Bottom tabs")
        .accessibilityIdentifier("drawerBottomTabs")
    }

    private func row(_ id: String) -> some View {
        Button {
            Haptics.light()
            onOpen(id)
        } label: {
            HStack(spacing: 10) {
                ACIViewIcon(id: id).frame(width: 24)
                Text(ACIViewMeta.label(id)).font(.system(size: 16)).lineLimit(1)
                Spacer(minLength: 0)
            }
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 12)
            .frame(height: Self.rowHeight)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(lit(id) ? Color("FillNeutral") : Color.clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(DrawerRowPressStyle())
        .accessibilityAddTraits(lit(id) ? .isSelected : [])
        .accessibilityIdentifier("drawerBottomTab-\(id)")
    }
}
