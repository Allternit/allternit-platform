import PhotosUI
import SwiftUI

// MARK: - Controls

/// Chips that wrap onto more lines; none is ever wider than the row.
private struct LookFlow: Layout {
    var spacing: CGFloat = 8

    private func frames(_ width: CGFloat, _ subviews: Subviews) -> [CGRect] {
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0
        return subviews.map { view in
            var size = view.sizeThatFits(.unspecified)
            if size.width > width { size = view.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if x > 0, x + size.width > width {
                x = 0
                y += line + spacing
                line = 0
            }
            let frame = CGRect(origin: CGPoint(x: x, y: y), size: size)
            x += size.width + spacing
            line = max(line, size.height)
            return frame
        }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let all = frames(proposal.width ?? .infinity, subviews)
        return CGSize(width: proposal.width ?? all.map(\.maxX).max() ?? 0, height: all.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, frame) in zip(subviews, frames(bounds.width, subviews)) {
            view.place(at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY), proposal: ProposedViewSize(frame.size))
        }
    }
}

/// A segmented picker while every label fits in it, else wrapping chips. Its
/// text does not grow with the text size, so large sizes always get chips.
/// A nil value selects nothing.
struct LookSegments<T: Hashable>: View {
    let label: String
    let value: T?
    let options: [(T, String)]
    let set: (T) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        if typeSize.isAccessibilitySize {
            chips
        } else {
            ViewThatFits(in: .horizontal) {
                Picker(label, selection: Binding(get: { value }, set: { next in
                    if let next, next != value { set(next) }
                })) {
                    ForEach(options, id: \.0) { Text($0.1).tag(T?.some($0.0)) }
                }
                .pickerStyle(.segmented)
                chips
            }
        }
    }

    private var chips: some View {
        LookFlow {
            ForEach(options, id: \.0) { option in
                let on = option.0 == value
                Button { if !on { set(option.0) } } label: {
                    Text(option.1)
                        .fontWeight(on ? .semibold : .regular)
                        .foregroundColor(Color("TextPrimary"))
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .frame(minHeight: 44)
                        .background(Color("FillNeutral"), in: Capsule())
                        .overlay(Capsule().strokeBorder(on ? Color("TextPrimary") : Color.clear, lineWidth: 2))
                        .contentShape(Capsule())
                }
                .buttonStyle(.borderless)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

private struct LookSlider: View {
    let label: String
    let value: Double
    var range: ClosedRange<Double> = 0...100
    var step = 1.0
    /// While Look is off a slider applies on release: one dragged away and back turns nothing on.
    let hold: Bool
    let set: (Double) -> Void

    @State private var dragging = false
    @State private var draft: Double?

    private var current: Double { draft ?? value }
    private var shown: String {
        step < 1 ? current.formatted(.number.precision(.fractionLength(1))) : "\(Int(current.rounded()))"
    }

    /// A slider can snap an off-step value by itself; less than a step is no choice.
    private func moved(_ next: Double) -> Bool { abs(next - value) >= step * 0.99 }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ViewThatFits(in: .horizontal) {
                HStack {
                    Text(label).lineLimit(1)
                    Spacer()
                    number
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(label).fixedSize(horizontal: false, vertical: true)
                    number
                }
            }
            .accessibilityHidden(true)
            Slider(value: Binding(get: { current }, set: { next in
                if dragging, hold {
                    draft = next
                } else if dragging ? next != value : moved(next) {
                    set(next)
                }
            }), in: range, step: step, onEditingChanged: { editing in
                dragging = editing
                guard !editing, let next = draft else { return }
                draft = nil
                if moved(next) { set(next) }
            })
            .accessibilityLabel(label)
            .accessibilityValue(shown)
        }
    }

    private var number: some View {
        Text(shown).foregroundColor(Color.lookSecondary).monospacedDigit()
    }
}

private struct LookChoice<T: Hashable>: View {
    let label: String
    let value: T
    let options: [(T, String)]
    let set: (T) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityHidden(true)
            LookSegments(label: label, value: value, options: options, set: set)
        }
    }
}

/// Colour circles, and a well for any colour. nil is "no own colour".
private struct LookSwatches: View {
    let label: String
    let value: String?
    let options: [(hex: String?, name: String)]
    let set: (String?) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 44), spacing: 4)], spacing: 4) {
                ForEach(options, id: \.name) { item in
                    let on = value?.uppercased() == item.hex?.uppercased()
                    Button { set(item.hex) } label: {
                        Circle()
                            .fill(item.hex.map { Color(hex: $0) } ?? Color("BgPrimary"))
                            .frame(width: 28, height: 28)
                            .overlay(Circle().strokeBorder(Color("BorderStrong"), lineWidth: 1.5))
                            .overlay(Circle().stroke(Color("TextPrimary"), lineWidth: on ? 2 : 0).padding(-3))
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(item.name)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            ColorPicker("Pick any colour", selection: Binding(
                get: { Color(hex: value ?? "#FFFFFF") },
                set: {
                    let hex = BotAccentPalette.hex($0)
                    // The well writes its starting colour back; that is no choice.
                    if hex.uppercased() != (value?.uppercased() ?? "#FFFFFF") { set(hex) }
                }
            ), supportsOpacity: false)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

// MARK: - Wallpaper

struct LookWallpaperSections: View {
    let editor: LookEditor

    private enum Source: Hashable { case photo, ascii, classic }

    /// A type being looked through: nothing to select in it yet, or Look is off.
    @State private var browse: Source?
    @State private var picked: PhotosPickerItem?
    @State private var busy = false
    @State private var error: String?

    private static let colours: [(hex: String?, name: String)] = [
        (nil, "Theme"), ("#F3F4F6", "Mist"), ("#E8EEF9", "Sky"), ("#E6F2EC", "Mint"), ("#F6EAE4", "Blush"), ("#EFE8F5", "Lilac"),
        ("#F7F1D8", "Butter"), ("#DCE9F7", "Ice"), ("#1F1F1E", "Graphite"), ("#23283A", "Midnight"), ("#1D2A24", "Pine"),
    ]

    private var look: Look { editor.look }
    private var drawn: Source { StageBackdrops.isAscii(look.wallpaper.variant) ? .ascii : .classic }
    private var source: Source { browse ?? (look.wallpaper.kind == .photo ? .photo : drawn) }

    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        Section {
            LookSegments(label: "Wallpaper type", value: source,
                         options: [(Source.photo, "Photo"), (.ascii, "ASCII"), (.classic, "Classic")]) { setSource($0) }
            if source == .photo { photos } else { tiles }
        }
        .onChange(of: "\(look.wallpaper.kind.rawValue) \(look.wallpaper.variant)") { _, _ in browse = nil }
        .onChange(of: picked) { _, item in
            guard let item else { return }
            picked = nil
            add(item)
        }
        Section {
            LookSlider(label: "Blur", value: look.tune.blur, hold: !editor.showing) { editor.patch(.blur($0)) }
            LookSlider(label: "Dim", value: look.tune.dim, hold: !editor.showing) { editor.patch(.dim($0)) }
            LookSlider(label: source == .photo ? "Moving light" : "Movement", value: look.tune.light, hold: !editor.showing) { editor.patch(.light($0)) }
            if source != .photo {
                LookChoice(label: "Speed", value: look.art.motion, options: [(.still, "Still"), (.slow, "Slow"), (.normal, "Normal")]) {
                    editor.patch(.motion($0))
                }
            }
        } footer: {
            if source != .photo { Text("Still draws one frame. Reduce motion always wins.") }
        }
        if source == .ascii { ascii }
        if source == .classic {
            Section("Background colour") {
                LookSwatches(label: "Background colour", value: look.wallpaper.baseColor, options: Self.colours) { editor.pickColor($0) }
            }
        }
        showOn
    }

    private func setSource(_ next: Source) {
        guard next != source else { return }
        browse = next
        // Looking is not choosing: with Look off, only a pick turns it on.
        guard editor.showing else { return }
        if next == .photo {
            if let id = editor.photos.first(where: { $0.id == look.wallpaper.photoId })?.id ?? editor.photos.last?.id {
                editor.pickPhoto(id)
            }
            return
        }
        let list = StageBackdrops.list(next == .ascii ? .ascii : .classic)
        editor.pickDrawn(drawn == next ? look.wallpaper.variant : list[0].id)
    }

    // MARK: Photo

    @ViewBuilder
    private var photos: some View {
        if editor.photos.isEmpty {
            Text("No photos yet. Add one to use it as your wallpaper.")
                .foregroundColor(Color.lookSecondary)
        } else {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 8)], spacing: 8) {
                ForEach(editor.photos) { photo in
                    let on = photo.id == editor.photo?.id
                    let name = photo.name.isEmpty ? "Photo" : photo.name
                    Button { editor.pickPhoto(photo.id) } label: { LookThumb(id: photo.id, on: on) }
                        .buttonStyle(.borderless)
                        .contextMenu {
                            Button("Remove", systemImage: "trash", role: .destructive) { LookStore.shared.removePhoto(photo.id) }
                        }
                        .accessibilityLabel(name)
                        .accessibilityAddTraits(on ? .isSelected : [])
                        .accessibilityAction(named: "Remove") { LookStore.shared.removePhoto(photo.id) }
                }
            }
        }
        PhotosPicker(selection: $picked, matching: .images) {
            Label("Add a photo", systemImage: "plus")
        }
        .disabled(busy)
        if let photo = editor.photo {
            Button("Remove this photo", role: .destructive) { LookStore.shared.removePhoto(photo.id) }
        }
        if busy { ProgressView("Preparing your photo…") }
        if let error { Text(error).foregroundColor(Theme.statusError) }
        if editor.photos.count >= LookLimits.photos {
            Text("You have \(LookLimits.photos) photos. A new one replaces the oldest unused.")
                .font(.footnote).foregroundColor(Color.lookSecondary)
        }
    }

    private func add(_ item: PhotosPickerItem) {
        busy = true
        error = nil
        let editor = self.editor
        Task {
            defer { busy = false }
            do {
                guard let data = try await item.loadTransferable(type: Data.self) else {
                    self.error = "The photo could not be added. Try again."
                    return
                }
                let photo = try await LookStore.shared.addPhoto(data, name: "Photo")
                editor.pickPhoto(photo.id)
            } catch let failure as LookPhotoError {
                self.error = failure.message
            } catch {
                self.error = "The photo could not be added. Try again."
            }
        }
    }

    // MARK: Drawn looks

    private var tiles: some View {
        let colors: [String?] = editor.colors.isEmpty ? StageBackdrops.sampleColors : editor.colors
        let page = look.wallpaper.baseColor.map { Color(hex: $0) } ?? Color("BgPrimary")
        let width: CGFloat = typeSize.isAccessibilitySize ? 200 : 92
        return LazyVGrid(columns: [GridItem(.adaptive(minimum: width), spacing: 10, alignment: .top)], spacing: 12) {
            ForEach(StageBackdrops.list(source == .ascii ? .ascii : .classic)) { option in
                let on = look.wallpaper.kind == .look && option.id == look.wallpaper.variant
                Button { editor.pickDrawn(option.id) } label: {
                    VStack(spacing: 6) {
                        StageBackdropView(variant: option.id, colors: colors, size: .tile, still: !on, veil: false, veilColor: page, art: look.art)
                            .frame(height: 64)
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: on ? 2 : 1))
                        Text(option.name)
                            .font(.caption)
                            .fontWeight(on ? .semibold : .regular)
                            .foregroundColor(on ? Color("TextPrimary") : Color.lookSecondary)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(option.name)
                .accessibilityHint(option.note)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(.vertical, 4)
    }

    private var ascii: some View {
        Section {
            LookChoice(label: "Colours", value: look.art.colour, options: [(.scene, "As designed"), (.accent, "Bot's colour"), (.mono, "Mono")]) {
                editor.patch(.colour($0))
            }
            LookChoice(label: "Characters", value: look.art.chars, options: [(.design, "As designed"), (.text, "Text"), (.tiles, "Tiles")]) {
                editor.patch(.chars($0))
            }
            LookChoice(label: "Character size", value: look.art.charSize, options: [(.small, "Small"), (.medium, "Medium"), (.large, "Large")]) {
                editor.patch(.charSize($0))
            }
            LookSlider(label: "Density", value: look.art.density, range: 0.4...1.6, step: 0.1, hold: !editor.showing) {
                editor.patch(.density(($0 * 10).rounded() / 10))
            }
            LookSlider(label: "Veil behind messages", value: look.art.veil, range: 20...70, step: 2, hold: !editor.showing) { editor.patch(.veil($0)) }
        } footer: {
            Text("The veil is a soft fade behind messages.")
        }
    }

    // MARK: Show on

    @ViewBuilder
    private var showOn: some View {
        if editor.scope != nil {
            Section {} footer: { Text("\u{201C}Show on\u{201D} is set under All screens.") }
        } else {
            Section {
                ForEach(LookSurface.allCases) { surface in
                    Toggle(Self.surfaceName(surface), isOn: Binding(
                        get: { look.surfaces[surface] ?? true },
                        set: { editor.patch(.showOn(surface, $0)) }
                    ))
                }
            } header: {
                Text("Show on")
            } footer: {
                Text("Off shows the plain app colour there.")
            }
        }
    }

    private static func surfaceName(_ surface: LookSurface) -> String {
        switch surface {
        case .home: return "Home"
        case .bot: return "Bot chats"
        case .group: return "Group chats"
        case .project: return "Bot project homes"
        case .code: return "Code mode"
        case .other: return "Other screens"
        }
    }
}

private struct LookThumb: View {
    let id: String
    let on: Bool
    @State private var image: UIImage?

    var body: some View {
        RoundedRectangle(cornerRadius: 8, style: .continuous)
            .fill(Color("FillNeutral"))
            .aspectRatio(4 / 3, contentMode: .fit)
            .overlay {
                if let image { Image(uiImage: image).resizable().scaledToFill() }
            }
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: on ? 2 : 1))
            .task(id: id) {
                guard let data = await LookSync.shared.photoData(id), let full = UIImage(data: data) else { return }
                let height = 240 * full.size.height / max(1, full.size.width)
                image = await full.byPreparingThumbnail(ofSize: CGSize(width: 240, height: height))
            }
    }
}

// MARK: - Glass

struct LookGlassSections: View {
    let editor: LookEditor
    @ObservedObject private var shell = LookShell.shared

    private static func name(_ part: LookGlassPart) -> String {
        switch part {
        case .rail: return "Sidebar"
        case .main: return "Main view"
        case .side: return "Side pane"
        case .composer: return "Message box"
        case .cards: return "Cards"
        case .menus: return "Menus"
        }
    }

    private var readableNote: String {
        if !editor.look.readable { return "Off. Text can get hard to read." }
        let held = shell.active?.frost.held ?? []
        return held.isEmpty ? "No change needed" : "Holding back: " + held.map(Self.name).joined(separator: ", ")
    }

    var body: some View {
        Section {
            // With Look off the person has none of these yet.
            LookSegments(label: "Glass preset", value: editor.showing ? LookGlassPreset.matching(editor.look.glass) : nil,
                         options: [(LookGlassPreset.subtle, "Subtle"), (.balanced, "Balanced"), (.glass, "Glass"), (.solid, "Solid")]) {
                editor.patch(.glass($0))
            }
            ForEach(LookGlassPart.allCases) { part in
                LookSlider(label: Self.name(part), value: editor.look.glass[part] ?? 0, hold: !editor.showing) { editor.patch(.glass(part, $0)) }
            }
        } footer: {
            Text("Higher shows more of the wallpaper.")
        }
        Section {
            LookChoice(label: "Text", value: editor.look.text, options: [(.auto, "Auto"), (.dark, "Dark"), (.light, "Light")]) {
                editor.patch(.text($0))
            }
            Toggle("Keep text readable", isOn: Binding(get: { editor.look.readable }, set: { editor.patch(.readable($0)) }))
        } footer: {
            Text(readableNote)
        }
    }
}

// MARK: - Logo

struct LookLogoSections: View {
    let editor: LookEditor

    /// Applied when typing is finished, so the first letter does not turn Look on.
    @State private var draft: String?
    @FocusState private var typing: Bool

    private func applyGreeting() {
        if let draft, draft != editor.look.greeting { editor.patch(.greeting(draft)) }
        draft = nil
    }

    private static let styles: [(LookLogoStyle, String)] = [
        (.original, "Original"), (.ink, "Ink"), (.ghost, "Ghost"), (.golden, "Golden"), (.terminal, "Terminal"), (.coral, "Coral"),
    ]
    private static let colours: [(hex: String?, name: String)] = [
        (nil, "From style"), ("#FFFFFF", "White"), ("#8E8E8A", "Grey"), ("#E8B84A", "Gold"), ("#E07A3F", "Orange"), ("#E5484D", "Red"),
        ("#D6409F", "Pink"), ("#8E6BE8", "Violet"), ("#4C8DF6", "Blue"), ("#2FB8A6", "Teal"), ("#3DDC84", "Green"),
    ]

    var body: some View {
        let logo = editor.look.logo
        Section("Style") {
            ForEach(Self.styles, id: \.0) { style, name in
                Button {
                    // Picking a style drops a custom colour, so the style shows as named.
                    editor.patch(LookPatch(json: ["logo": .object(["style": .string(style.rawValue), "color": .null])]))
                } label: {
                    HStack {
                        Text(name).foregroundColor(Color("TextPrimary"))
                        Spacer()
                        if logo.style == style { Image(systemName: "checkmark") }
                    }
                }
                .accessibilityAddTraits(logo.style == style ? .isSelected : [])
            }
        }
        Section("Colour") {
            LookSwatches(label: "Logo colour", value: logo.color, options: Self.colours) { editor.patch(.logoColor($0)) }
        }
        Section {
            LookSlider(label: "Opacity", value: logo.opacity, hold: !editor.showing) { editor.patch(.logoOpacity($0)) }
        }
        if editor.scope == nil {
            Section {
                TextField("Greeting", text: Binding(
                    get: { draft ?? editor.look.greeting },
                    set: { if $0 != (draft ?? editor.look.greeting) { draft = String($0.prefix(LookLimits.greeting)) } }
                ))
                .focused($typing)
                .onSubmit { applyGreeting() }
                .onChange(of: typing) { _, now in if !now { applyGreeting() } }
                .onDisappear { applyGreeting() }
            } header: {
                Text("Greeting")
            } footer: {
                Text("Empty changes with the day.")
            }
        } else {
            Section {} footer: { Text("The greeting is set under All screens.") }
        }
    }
}
