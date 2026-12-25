import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

// MARK: - Cover

/// Customize > project > Cover (web ProjectCover.tsx).
struct CustomizeCoverSections: View {
    let title: String
    let mode: String
    @ObservedObject var model: ProjectCoverModel

    private enum Pick: Hashable { case symbols, brands, text, image }

    /// The art being looked through; nil shows the kind the cover has. Looking changes nothing.
    @State private var pick: Pick?
    @State private var search = ""
    @State private var photo: PhotosPickerItem?
    @State private var note: String?
    @State private var styleOpen = false
    @State private var iconOpen = false
    @State private var export: CoverPNG?

    private var draft: Appearance { model.shown }
    private var cover: Cover { Appearance.resolvedCover(draft) }
    private var hasImage: Bool { draft.image?.isEmpty == false }

    /// Cover fields. The preset's name drops once one is changed by hand.
    private func edit(_ change: @escaping (inout Cover) -> Void) {
        model.change { FolderLookEdit.patchCover($0, change) }
    }

    private func patch(_ change: @escaping (inout Appearance) -> Void) {
        model.change { FolderLookEdit.patch($0, change) }
    }

    var body: some View {
        switch model.phase {
        case .loading:
            Section { ProgressView("Loading the cover").frame(maxWidth: .infinity, minHeight: 88) }
        case .failed(let message):
            Section {
                Text(message).foregroundColor(Color("TextSecondary"))
                Button("Try again") { Task { await model.load() } }.frame(minHeight: 44)
            }
        case .ready:
            controls
        }
    }

    @ViewBuilder
    private var controls: some View {
        Section {
            HStack(alignment: .top, spacing: 18) {
                FolderCoverView(title: title, mode: mode, appearance: draft, width: 104)
                    .padding(.vertical, 8)
                VStack(alignment: .leading, spacing: 8) {
                    CustomizeHeader("Presets")
                    LookFlow(spacing: 6) {
                        ForEach(FolderCoverPreset.all) { preset in
                            LookChip(preset.name, on: cover.preset == preset.id) {
                                model.change { FolderLookEdit.applyPreset($0, preset) }
                            }
                        }
                    }
                }
            }
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if let error = model.error { Text(error).foregroundColor(Theme.statusError) }
                if let note { Text(note) }
            }
        }
        art
        Section {
            LookSwatches(label: "Colour", value: draft.bannerColor ?? draft.color, options: CustomizeBotTab.bannerColours) { hex in
                guard let hex else { return }
                patch { $0.color = hex; $0.bannerColor = hex }
            }
        } header: {
            CustomizeHeader("Colour")
        }
        style
        icon
        Section {
            HStack(spacing: 10) {
                exportButton("Download PNG") { data in export = CoverPNG(data: data) }
                exportButton("Copy image") { data in
                    UIPasteboard.general.setData(data, forPasteboardType: UTType.png.identifier)
                    note = "Icon copied."
                }
            }
            .fileExporter(isPresented: Binding(get: { export != nil }, set: { if !$0 { export = nil } }), document: export,
                          contentType: .png, defaultFilename: "allternit-folder-icon") { result in
                switch result {
                case .success: note = "Icon saved."
                case .failure: note = "The icon did not save. Try again."
                }
            }
        }
    }

    private func exportButton(_ label: String, _ use: @escaping (Data) -> Void) -> some View {
        Button {
            guard let data = FolderIconView.png(draft) else {
                note = "The picture could not be made. Try again."
                return
            }
            use(data)
        } label: {
            Text(label).frame(maxWidth: .infinity, minHeight: 32)
        }
        .buttonStyle(.bordered)
        .foregroundColor(Color("TextPrimary"))
    }

    // MARK: Art

    private var shownPick: Pick {
        if let pick { return pick }
        switch cover.art {
        case .text: return .text
        case .image: return .image
        default: return FolderBrands.path(draft.symbol) == nil ? .symbols : .brands
        }
    }

    private func names(_ kind: Pick) -> [String] {
        let all = kind == .brands ? FolderBrands.names : FolderSymbols.map.keys.filter { FolderBrands.path($0) == nil }.sorted()
        let q = search.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty ? all : all.filter { $0.contains(q) }
    }

    private var art: some View {
        Section {
            LookSegments(label: "Cover art", value: shownPick,
                         options: [(Pick.symbols, "Symbols"), (.brands, "Brands"), (.text, "Text"), (.image, "Image")]) {
                pick = $0
                search = ""
            }
            switch shownPick {
            case .symbols, .brands: marks(shownPick)
            case .text:
                TextField("Text or emoji, up to 12", text: Binding(get: { draft.text }, set: { next in
                    let clean = String(next.prefix(12))
                    guard clean != draft.text else { return }
                    // The field stays while it is empty, though the cover shows its title then.
                    pick = .text
                    model.change { current in
                        var next = current
                        next.text = clean
                        return FolderLookEdit.patchCover(next) { $0.art = clean.isEmpty ? .title : .text }
                    }
                }))
                .frame(minHeight: 44)
                .accessibilityLabel("Cover text")
            case .image:
                PhotosPicker(selection: $photo, matching: .images) {
                    Label(hasImage ? "Change image" : "Choose an image", systemImage: "photo").frame(minHeight: 44)
                }
                .onChange(of: photo) { _, item in
                    guard let item else { return }
                    photo = nil
                    Task { await addImage(item) }
                }
                if hasImage {
                    if cover.art != .image {
                        Button("Use this image") { edit { $0.art = .image } }.frame(minHeight: 44)
                    }
                    Button("Remove image", role: .destructive) {
                        model.change { current in
                            var next = current
                            next.image = nil
                            guard Appearance.resolvedCover(current).art == .image else { return next }
                            return FolderLookEdit.patchCover(next) { $0.art = .title }
                        }
                    }
                    .frame(minHeight: 44)
                }
            }
        }
    }

    @ViewBuilder
    private func marks(_ kind: Pick) -> some View {
        let found = names(kind)
        let noun = kind == .brands ? "brands" : "symbols"
        TextField("Search \(noun)", text: $search)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .frame(minHeight: 44)
        if found.isEmpty {
            Text("No \(noun) with that name.").font(.footnote).foregroundColor(Color("TextSecondary"))
        } else {
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHGrid(rows: Array(repeating: GridItem(.fixed(44), spacing: 4), count: min(3, max(1, (found.count + 5) / 6))), spacing: 4) {
                    ForEach(found, id: \.self) { name in mark(name, kind) }
                }
            }
        }
    }

    private func mark(_ name: String, _ kind: Pick) -> some View {
        let on = cover.art == .symbol && draft.symbol == name
        return Button {
            model.change { current in
                var next = current
                next.symbol = name
                return FolderLookEdit.patchCover(next) { $0.art = .symbol }
            }
        } label: {
            Group {
                if kind == .brands {
                    FolderBrandShape(name: name).fill(Color("TextPrimary")).frame(width: 20, height: 20)
                } else {
                    Image(systemName: FolderSymbols.systemName(for: name)).font(.system(size: 18)).foregroundColor(Color("TextPrimary"))
                }
            }
            .frame(width: 44, height: 44)
            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(on ? Color("FillNeutral") : Color.clear))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color("TextPrimary") : Color.clear, lineWidth: 2))
            .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("\(name) \(kind == .brands ? "brand" : "symbol")")
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func addImage(_ item: PhotosPickerItem) async {
        guard let data = try? await item.loadTransferable(type: Data.self), let url = FolderLookEdit.imageDataURL(from: data) else {
            note = "That image could not be used. Try another one."
            return
        }
        note = nil
        model.change { current in
            var next = current
            next.image = url
            return FolderLookEdit.patchCover(next) { $0.art = .image }
        }
    }

    // MARK: Folds

    /// Image is offered once there is one.
    private var artOptions: [(Cover.Art, String)] {
        var all: [(Cover.Art, String)] = [(Cover.Art.title, "Title"), (Cover.Art.symbol, "Symbol"), (Cover.Art.text, "Text")]
        if hasImage { all.append((Cover.Art.image, "Image")) }
        all.append((Cover.Art.none, "None"))
        return all
    }

    private var overlayOptions: [(String, String)] {
        var all = [("none", "None"), ("symbol", "Symbol"), ("text", "Text")]
        if hasImage { all.append(("image", "Image")) }
        return all
    }

    private var style: some View {
        CustomizeFold(title: "Cover style", note: "10 settings", open: $styleOpen) {
            LookChoice(label: "Art", value: cover.art, options: artOptions) { next in edit { $0.art = next } }
            LookChoice(label: "Font", value: cover.font, options: [(Cover.Font.mono, "Mono"), (.serif, "Serif"), (.sans, "Sans"), (.typewriter, "Typewriter")]) { next in
                edit { $0.font = next }
            }
            LookChoice(label: "Position", value: cover.place, options: [(Cover.Place.top, "Top"), (.center, "Centre"), (.bottom, "Bottom")]) { next in
                edit { $0.place = next }
            }
            LookChoice(label: "Pattern", value: cover.pattern,
                       options: [(Cover.Pattern.plain, "Plain"), (.grain, "Grain"), (.linen, "Linen"), (.grid, "Grid"), (.dots, "Dots"),
                                 (.stripes, "Stripes"), (.blueprint, "Blueprint"), (.circuit, "Circuit")]) { next in
                edit { $0.pattern = next }
            }
            LookChoice(label: "Frame", value: cover.frame, options: [(Cover.Frame.none, "None"), (.dotted, "Dotted"), (.double, "Double")]) { next in
                edit { $0.frame = next }
            }
            LookChoice(label: "Edge", value: cover.edge, options: [(Cover.Edge.ink, "Ink"), (.soft, "Soft"), (.shadow, "Shadow")]) { next in
                edit { $0.edge = next }
            }
            LookChoice(label: "Sheets of paper", value: cover.sheets, options: [(0, "0"), (1, "1"), (2, "2"), (3, "3")]) { next in
                edit { $0.sheets = next }
            }
            CustomizeColourRow(label: "Tab colour", hex: cover.tabColor ?? draft.color) { hex in edit { $0.tabColor = hex } }
            if cover.tabColor != nil {
                Button("Match tab to folder") { edit { $0.tabColor = nil } }.frame(minHeight: 44)
            }
            TextField("Tab label, up to \(Cover.tabLabelMax) letters", text: Binding(get: { cover.tabLabel }, set: { next in
                let clean = String(next.prefix(Cover.tabLabelMax))
                guard clean != cover.tabLabel else { return }
                edit { $0.tabLabel = clean }
            }))
            .frame(minHeight: 44)
            .accessibilityLabel("Tab label")
            Toggle("Show mode label", isOn: Binding(get: { cover.showMode }, set: { next in edit { $0.showMode = next } }))
        }
    }

    private var icon: some View {
        CustomizeFold(title: "Icon and overlay", note: "10 settings", open: $iconOpen) {
            FolderIconView(appearance: draft).frame(maxWidth: .infinity)
            CustomizeColourRow(label: "Folder colour", hex: draft.color) { hex in patch { $0.color = hex } }
            CustomizeColourRow(label: "Paper colour", hex: draft.paperColor) { hex in patch { $0.paperColor = hex } }
            CustomizeColourRow(label: "Overlay colour", hex: draft.overlayColor) { hex in patch { $0.overlayColor = hex } }
            CustomizeColourRow(label: "Banner colour", hex: draft.bannerColor ?? draft.color) { hex in patch { $0.bannerColor = hex } }
            if draft.bannerColor != nil {
                Button("Match banner to folder") { patch { $0.bannerColor = nil } }.frame(minHeight: 44)
            }
            Toggle("Show documents inside", isOn: Binding(get: { draft.documents }, set: { next in patch { $0.documents = next } }))
            LookChoice(label: "Overlay", value: draft.overlay, options: overlayOptions) { next in patch { $0.overlay = next } }
            LookSlider(label: "Left and right", value: draft.x, range: -60...60, hold: false) { next in patch { $0.x = next } }
            LookSlider(label: "Up and down", value: draft.y, range: -50...50, hold: false) { next in patch { $0.y = next } }
            LookSlider(label: "Size", value: draft.scale, range: 0.3...1.6, step: 0.05, hold: false) { next in patch { $0.scale = next } }
            LookSlider(label: "Rotation", value: draft.rotation, range: -180...180, hold: false) { next in patch { $0.rotation = next } }
            Button("Centre overlay") {
                patch { $0.x = 0; $0.y = 0; $0.scale = 1; $0.rotation = 0 }
            }
            .frame(minHeight: 44)
        }
    }
}

/// The folder icon as a file, for the system's save sheet.
struct CoverPNG: FileDocument {
    static let readableContentTypes: [UTType] = [.png]
    let data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

// MARK: - Dashboard

/// Customize > project > Dashboard (web ProjectDashboard.tsx). Tile sizes and order stay on the dashboard, under Edit.
struct CustomizeDashboardSections: View {
    @ObservedObject var store: ProjectPadStore
    @Binding var pending: PendingPad?

    @ObservedObject private var templates = PadTemplatesStore.shared
    @State private var stylesOpen = false
    @State private var describeOpen = false
    @State private var mineOpen = false
    @State private var words = ""
    @State private var name = ""
    @State private var note: String?
    @State private var busy = false

    private var pad: ProjectPad { store.pad }
    private var style: ProjectLayoutKind? { pad.layout.style }
    private var own: CustomPadColors? { CustomPadColors.parse(pad.colors) }

    var body: some View {
        Section {
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                ForEach(templates.builtInTemplates) { templateButton($0) }
            }
            .task { if !templates.loaded && !templates.loading { templates.load() } }
        } header: {
            CustomizeHeader("Templates")
        } footer: {
            if let line = store.statusMessage ?? store.error { Text(line) }
        }
        colours
        tiles
        CustomizeFold(title: "Full page styles", note: style?.name ?? "10 styles", open: $stylesOpen) {
            LookFlow {
                ForEach(ProjectLayoutKind.builtIn) { kind in
                    // Tapped again, the style goes and the tiles are back.
                    LookChip(kind.name, on: style == kind) { store.save { $0.layout = style == kind ? .pad : PadLayout(kind) } }
                }
            }
        }
        CustomizeFold(title: "Describe one", note: "Built for you", open: $describeOpen) {
            TextField("Just decisions, notes and links", text: $words, axis: .vertical)
                .lineLimit(2...5)
                .accessibilityLabel("Describe your dashboard")
            Button("Build it") { build() }
                .buttonStyle(.bordered)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .trailing)
                .disabled(words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        CustomizeFold(title: "Your templates", note: "Save, default", open: $mineOpen) { mine }
    }

    // MARK: Templates

    private func apply(_ template: PadTemplate) {
        pending = PendingPad(title: "Use \(template.name)?") { $0 = ProjectPad.fromTemplate(template, base: $0) }
    }

    private func inUse(_ template: PadTemplate) -> Bool { pad.layout == .pad && pad.template == template.id }

    private func templateButton(_ template: PadTemplate) -> some View {
        let on = inUse(template)
        return Button { apply(template) } label: {
            VStack(alignment: .leading, spacing: 8) {
                PadTemplatePicture(tiles: template.tiles, accent: ProjectColorSet.named(pad.colors).accent)
                Text(template.name).font(.subheadline.weight(on ? .semibold : .regular)).foregroundColor(Color("TextPrimary"))
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: on ? 2 : 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("Apply \(template.name) template")
        .accessibilityHint(template.blurb ?? "")
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    @ViewBuilder
    private var mine: some View {
        if templates.loading {
            ProgressView("Loading your templates").frame(minHeight: 44)
        } else if let error = templates.error, !templates.loaded {
            Text(error).font(.footnote).foregroundColor(Color("TextSecondary"))
            Button("Retry") { templates.retry() }.frame(minHeight: 44)
        } else if templates.userTemplates.isEmpty {
            Text("Nothing saved yet.").font(.footnote).foregroundColor(Color("TextSecondary"))
        }
        ForEach(templates.userTemplates) { template in
            HStack(spacing: 10) {
                Button { apply(template) } label: {
                    HStack {
                        Text(template.name).foregroundColor(Color("TextPrimary"))
                        Spacer(minLength: 0)
                        if inUse(template) { Image(systemName: "checkmark").foregroundColor(Color("TextPrimary")) }
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityAddTraits(inUse(template) ? .isSelected : [])
                Button(holdTitle: "Delete") { run { try await templates.deleteTemplate(id: template.id) } }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Delete \(template.name)")
            }
        }
        if style == nil {
            HStack(spacing: 10) {
                TextField("Name this layout", text: $name).frame(minHeight: 44).accessibilityLabel("Template name")
                Button("Save") {
                    let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
                    let now = pad
                    run {
                        let saved = try await templates.saveTemplate(name: title, pad: now)
                        name = ""
                        note = "Saved \(saved.name)."
                    }
                }
                .buttonStyle(.bordered)
                .disabled(busy || !templates.loaded || pad.tiles.isEmpty || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        if let note { Text(note).font(.footnote).foregroundColor(Color("TextSecondary")) }
        CustomizeHeader("New projects start with")
        ForEach(PadMode.allCases, id: \.self) { mode in
            Picker(mode.rawValue.capitalized, selection: Binding(get: { templates.defaultTemplate(for: mode).id }, set: { id in
                run { try await templates.setModeDefault(mode, templateID: id) }
            })) {
                ForEach(templates.templates) { Text($0.name).tag($0.id) }
            }
            .pickerStyle(.menu)
            .tint(Color("TextPrimary"))
            .frame(minHeight: 44)
            .disabled(busy || !templates.loaded)
        }
    }

    /// What shows is always what is saved, so a refusal only needs saying.
    private func run(_ job: @escaping @MainActor () async throws -> Void) {
        busy = true
        note = nil
        Task { @MainActor in
            do { try await job() } catch {
                note = (error as? PadTemplatesClient.Failure)?.message ?? "That did not save. Try again."
            }
            busy = false
        }
    }

    // MARK: Colours

    private var colours: some View {
        Section {
            LookFlow {
                ForEach(ProjectColorSet.all) { set in
                    LookChip(set.name, on: own == nil && ProjectColorSet.named(pad.colors).id == set.id) {
                        store.save { $0.colors = set.id }
                    } icon: {
                        HStack(spacing: 0) {
                            Rectangle().fill(set.bright?.first ?? set.accent.opacity(0.3))
                            Rectangle().fill(set.accent)
                        }
                        .frame(width: 16, height: 16)
                        .clipShape(Circle())
                    }
                }
                LookChip("Your own", on: own != nil) {
                    guard own == nil else { return }
                    let base = BotAccentPalette.hex(ProjectColorSet.named(pad.colors).accent)
                    store.save { $0.colors = "\(base),\(base)" }
                }
            }
            if let own {
                CustomizeColourRow(label: "Main", hex: String(format: "#%06x", own.main)) { setOwn($0, \.main) }
                CustomizeColourRow(label: "Accent", hex: String(format: "#%06x", own.accent)) { setOwn($0, \.accent) }
            }
        } header: {
            CustomizeHeader("Colours")
        }
    }

    private func setOwn(_ hex: String, _ path: WritableKeyPath<CustomPadColors, UInt32>) {
        guard let value = UInt32(hex.dropFirst(), radix: 16) else { return }
        store.save {
            var next = CustomPadColors.parse($0.colors) ?? CustomPadColors(main: value, accent: value)
            next[keyPath: path] = value
            $0.colors = next.serialized
        }
    }

    // MARK: Tiles

    private var tiles: some View {
        Section {
            LookFlow {
                if style != nil {
                    // A full page style draws these eight.
                    ForEach(ProjectTile.allCases) { tile in
                        let id = PadTileID(tile)
                        LookChip(tile.name, on: !pad.hidden.contains(id)) {
                            store.save { if $0.hidden.contains(id) { $0.hidden.removeAll { $0 == id } } else { $0.hidden.append(id) } }
                        }
                    }
                } else {
                    ForEach(PadTileID.allCases) { id in
                        LookChip(id.name, on: pad.tiles.contains { $0.id == id }) { toggle(id) }
                    }
                }
            }
        } header: {
            CustomizeHeader("Tiles")
        } footer: {
            Text(style == nil ? "Change their order and size with Edit on the dashboard." : "The tiles this style shows.")
        }
    }

    private func toggle(_ id: PadTileID) {
        store.save { pad in
            pad.template = nil
            if pad.tiles.contains(where: { $0.id == id }) {
                pad.tiles.removeAll { $0.id == id }
            } else if pad.tiles.count < PadLimits.tiles {
                pad.tiles.append(PadTile(id: id, size: id.defaultSize))
            }
        }
    }

    private func build() {
        let ids = Self.tiles(for: words)
        pending = PendingPad(title: "Use this dashboard?") { pad in
            pad.layout = .pad
            pad.template = nil
            pad.tiles = ids.map { PadTile(id: $0, size: $0.defaultSize) }
        }
        words = ""
    }

    /// web `tilesForPrompt(words, { pad: true })`.
    static func tiles(for words: String) -> [PadTileID] {
        let text = words.lowercased()
        let rules: [(PadTileID, String)] = [
            (.decision, "decision|decide|needs? me|needs? you|approv|blocker|waiting"),
            (.countdown, "countdown|deadline|due|launch|days? left"),
            (.schedule, "date|schedule|calendar|deadline|upcoming|coming up|routine"),
            (.progress, "progress|steps?|percent|how far|done"),
            (.team, "team|bots?|who|people|crew"),
            (.chart, "chart|graph|activity|numbers?|trend"),
            (.files, "files?|made|artifacts?|documents?|docs?|assets?"),
            (.activity, "changes?|log|latest|feed|stream|history"),
            (.actions, "quick actions?|\\bactions?\\b|\\bbuttons?\\b|shortcuts?"),
            (.links, "\\blinks?\\b|\\burls?\\b|bookmarks?|websites?|\\bsites?\\b"),
            (.notes, "\\bnotes?\\b|\\bmemos?\\b|\\bjot|scratch ?pad|write ?down"),
            (.checklist, "check ?list|to-?dos?\\b|\\btasks?\\b|tick off"),
            (.threads, "\\bthreads?\\b|\\bchats?\\b|conversations?|messages?"),
        ]
        let found = rules.filter { text.range(of: $0.1, options: .regularExpression) != nil }.map { $0.0 }
        return found.isEmpty ? [.decision, .countdown, .progress, .schedule] : found
    }
}

/// A template's tiles on the dashboard's four columns, the first one in the accent colour.
private struct PadTemplatePicture: View {
    let tiles: [PadTile]
    let accent: Color

    private static let rows = 4

    /// First free place for each tile, row by row, as the dashboard's grid does it.
    private static func places(_ tiles: [PadTile]) -> [CGRect] {
        var taken = Set<Int>()
        return tiles.compactMap { tile -> CGRect? in
            let span = tile.size.span
            for row in 0...(rows - span.rows) {
                for column in 0...(4 - span.columns) {
                    let cells = (0..<span.rows).flatMap { y in (0..<span.columns).map { (row + y) * 4 + column + $0 } }
                    guard taken.isDisjoint(with: cells) else { continue }
                    taken.formUnion(cells)
                    return CGRect(x: column, y: row, width: span.columns, height: span.rows)
                }
            }
            return nil
        }
    }

    var body: some View {
        Canvas { ctx, size in
            let gap: CGFloat = 3
            let w = (size.width - gap * 3) / 4
            let h = (size.height - gap * CGFloat(Self.rows - 1)) / CGFloat(Self.rows)
            for (i, place) in Self.places(tiles).enumerated() {
                let rect = CGRect(x: place.minX * (w + gap), y: place.minY * (h + gap),
                                  width: place.width * (w + gap) - gap, height: place.height * (h + gap) - gap)
                ctx.fill(Path(roundedRect: rect, cornerRadius: 3), with: .color(i == 0 ? accent : Color("TextPrimary").opacity(0.12)))
            }
        }
        .frame(height: 60)
        .accessibilityHidden(true)
    }
}
