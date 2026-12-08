import SwiftUI

/// The rail's Big previews: up to two cards (Eoj 12-07), the same ones in every
/// drawer by default; Home, Code, Bots and ACI can each have their own. Bound to
/// ACIHomeStore.big(for:),
/// so the Edit rail sheet and ACI's Edit views sheet stay in sync. Hidden when
/// no view is Big. A tap opens the view; `onOpen` is the drawer's own opener
/// (it closes the drawer). Sheet views open here.
struct RailBigPreviews: View {
    var onOpen: (String) -> Void

    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var store = ACIHomeStore.shared
    @ObservedObject private var live = ACIHomeLive.shared
    @ObservedObject private var nav = ACINavStore.shared
    @ObservedObject private var sheetTracker = ACIViewSheetTracker.shared
    @State private var viewSheet: ACIViewRoute.LocalSheet?

    private func open(_ id: String) {
        if let sheet = ACIViewRoute.localSheet(for: id) {
            viewSheet = sheet
        } else {
            onOpen(id)
        }
    }

    var body: some View {
        let ids = Array(store.big(for: modeStore.shellMode).filter { !store.isHidden($0) }.prefix(ShellIA.aciMaxBig))
        if !ids.isEmpty {
            HStack(spacing: 8) {
                ForEach(ids, id: \.self) { card($0) }
                if ids.count == 1 { Color.clear.frame(maxWidth: .infinity) }
            }
            .padding(.bottom, 4)
            // The live lines: load once if ACI home has not yet.
            .task { if live.computers == .loading { await live.refresh() } }
            .aciViewSheets($viewSheet)
            .accessibilityIdentifier("railBigPreviews")
        }
    }

    private func lit(_ id: String) -> Bool { ACIViewRoute.isOnScreen(id, store: modeStore, nav: nav) }

    private func card(_ id: String) -> some View {
        Button {
            Haptics.light()
            open(id)
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                if ACIViewMeta.mode(id) != nil {
                    ACIModeCardHero(id: id)
                } else {
                    ACICardPreview(id: id)
                }
                ACIViewIcon(id: id, size: 16)
                    .foregroundColor(Color("TextPrimary"))
                Text(ACIViewMeta.label(id))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(ACIViewLine.of(id, live: live))
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(lit(id) ? Color("FillNeutral") : Color("BgPanel"))
            )
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(lit(id) ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("aciDrawerBig\(id)")
    }
}

/// The Big card's picture for a mode item (no preview video exists for modes):
/// the mode glyph replaying every 2.4 s over a small live scene. Home types in
/// a composer, Code types a terminal line, Bots pulse three avatars. Reduce
/// Motion: a still. The timeline pauses when the card is off screen or the app
/// is not active.
struct ACIModeCardHero: View {
    let id: String

    @ReducedMotion private var reduced
    @Environment(\.scenePhase) private var scenePhase
    @State private var onScreen = false

    private static let period = 2.4

    var body: some View {
        Color("FillNeutral")
            .aspectRatio(ACICardPreviewAsset.aspect, contentMode: .fit)
            .overlay {
                if reduced {
                    content(t: 0, play: 0)
                } else {
                    TimelineView(.animation(minimumInterval: 1.0 / 20.0, paused: !onScreen || scenePhase != .active)) { ctx in
                        let t = ctx.date.timeIntervalSinceReferenceDate
                        content(t: t.truncatingRemainder(dividingBy: Self.period) / Self.period,
                                play: Int(t / Self.period) + 1)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .onAppear { onScreen = true }
            .onDisappear { onScreen = false }
            .accessibilityHidden(true)
    }

    /// `t` is 0...1 through the loop; `play` bumps each loop to replay the glyph.
    @ViewBuilder
    private func content(t: Double, play: Int) -> some View {
        if let mode = ACIViewMeta.mode(id) {
            VStack(spacing: 8) {
                ModeGlyphView(kind: mode.glyph, size: 34, weight: .light, play: play)
                    .foregroundColor(Color("TextPrimary"))
                scene(mode, t: t)
            }
            .padding(.horizontal, 10)
        }
    }

    @ViewBuilder
    private func scene(_ mode: ShellMode, t: Double) -> some View {
        let still = reduced
        switch mode {
        case .home:
            HStack(spacing: 6) {
                PixelWordmark(height: 7)
                typed("Ask anything", t: t, still: still, caret: false)
            }
            .padding(.horizontal, 8).frame(height: 20)
            .background(Capsule().fill(Color("BgPanel")))
        case .code:
            HStack(spacing: 0) {
                typed("$ gizzi fix", t: t, still: still, caret: true, mono: true)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8).frame(height: 20)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(Color("BgPanel")))
        case .bots:
            HStack(spacing: 8) {
                ForEach(0..<3, id: \.self) { i in
                    let phase = still ? 0.0 : (sin((t - Double(i) * 0.18) * 2 * .pi) + 1) / 2
                    Circle()
                        .fill(Color("TextPrimary").opacity(0.25 + 0.5 * phase))
                        .frame(width: 14, height: 14)
                        .scaleEffect(0.85 + 0.25 * phase)
                }
            }
            .frame(height: 20)
        default:
            EmptyView()
        }
    }

    /// The line types over the first 70% of the loop, holds, then the loop restarts.
    private func typed(_ text: String, t: Double, still: Bool, caret: Bool, mono: Bool = false) -> some View {
        let n = still ? text.count : min(text.count, Int(max(0, t) / 0.7 * Double(text.count)))
        let shown = String(text.prefix(n))
        let blink = !still && caret && (Int(t * 8) % 2 == 0)
        return Text(shown + (caret ? (still || blink ? "▌" : " ") : ""))
            .font(.system(size: 10, design: mono ? .monospaced : .default))
            .foregroundColor(Color("TextSecondary"))
            .lineLimit(1)
    }
}


// MARK: Edit rail: Big previews slots

/// The Edit sheet's Widgets section (was "Big previews"): two slot cards, tap one to pick what goes in it.
/// `onPick` is called with the slot to open the picker for (the sheet pushes the picker).
struct BigPreviewSlots: View {
    var onPick: (Int) -> Void
    @ObservedObject private var store = ACIHomeStore.shared
    @EnvironmentObject private var modeStore: AppModeStore

    private static let scopes: [ShellMode] = [.home, .code, .bots, .aci]
    private static func title(_ m: ShellMode) -> String {
        switch m { case .home: return "Home"; case .code: return "Code"; case .bots: return "Bots"; case .aci: return "ACI" }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Widgets")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Up to two big cards at the top of the rail.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            }
            scopePicker
            if let scope = store.bigEditScope {
                if store.hasOverride(scope) {
                    Button {
                        Haptics.selection()
                        store.clearOverride(scope)
                    } label: {
                        Text("Use all-modes previews")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12).frame(height: 32)
                            .background(Capsule().fill(Color("FillNeutral")))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("editRailBigUseAll")
                } else {
                    Text("Same as all modes")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                }
            }
            HStack(spacing: 10) {
                ForEach(0..<ShellIA.aciMaxBig, id: \.self) { slot in
                    slotCard(slot)
                }
            }
        }
        .padding(.vertical, 4)
        .onAppear {
            let m = modeStore.shellMode
            store.bigEditScope = store.hasOverride(m) ? m : nil
        }
        .accessibilityIdentifier("editRailBigSlots")
    }

    private var scopePicker: some View {
        HStack(spacing: 4) {
            scopeChip("All modes", nil)
            ForEach(Self.scopes, id: \.self) { scopeChip(Self.title($0), $0) }
        }
        .padding(3)
        .background(Capsule().fill(Color("FillNeutral")))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editRailBigScope")
    }

    private func scopeChip(_ title: String, _ mode: ShellMode?) -> some View {
        let on = store.bigEditScope == mode
        return Button {
            Haptics.selection()
            store.bigEditScope = mode
        } label: {
            Text(title)
                .font(.system(size: 12, weight: on ? .semibold : .regular))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1).minimumScaleFactor(0.8)
                .frame(maxWidth: .infinity).frame(height: 30)
                .background(Capsule().fill(on ? Color("BgPanel") : Color.clear))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("editRailBigScope\(mode?.rawValue ?? "all")")
    }

    @ViewBuilder
    private func slotCard(_ slot: Int) -> some View {
        let list = store.bigList(scope: store.bigEditScope)
        let id: String? = slot < list.count ? list[slot] : nil
        ZStack(alignment: .topTrailing) {
            Button {
                Haptics.light()
                onPick(slot)
            } label: {
                if let id {
                    VStack(alignment: .leading, spacing: 6) {
                        if ACIViewMeta.mode(id) != nil {
                            ACIModeCardHero(id: id)
                        } else {
                            ACICardPreview(id: id)
                        }
                        HStack(spacing: 6) {
                            ACIViewIcon(id: id, size: 14)
                            Text(ACIViewMeta.label(id))
                                .font(.system(size: 13, weight: .semibold))
                                .lineLimit(1)
                        }
                        .foregroundColor(Color("TextPrimary"))
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                } else {
                    VStack(spacing: 6) {
                        Image(systemName: "plus").font(.system(size: 18, weight: .medium))
                        Text("Add").font(.system(size: 13, weight: .medium))
                    }
                    .foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity, minHeight: 96)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
                    )
                }
            }
            .buttonStyle(.plain)
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .accessibilityLabel(id.map { "Slot \(slot + 1): \(ACIViewMeta.label($0)). Change" } ?? "Slot \(slot + 1): empty. Add")
            .accessibilityIdentifier("editRailBigSlot\(slot)")

            if id != nil {
                Button {
                    Haptics.selection()
                    store.removeBig(slot, mode: store.bigEditScope)
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 20, height: 20)
                        .background(Circle().fill(Color("FillNeutral")))
                        .overlay(Circle().stroke(Color("BorderSubtle"), lineWidth: 1))
                        .frame(width: 36, height: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(.top, 0).padding(.trailing, 0)
                .accessibilityLabel("Remove \(ACIViewMeta.label(id ?? ""))")
                .accessibilityIdentifier("editRailBigRemove\(slot)")
            }
        }
    }
}

/// Pushed inside the Edit rail's NavigationStack: choose what fills a Big slot.
struct BigPreviewPickerView: View {
    let slot: Int
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var store = ACIHomeStore.shared

    private let cols = Array(repeating: GridItem(.flexible(), spacing: 10, alignment: .top), count: 4)

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                group("Modes", ["mode.home", "mode.bots", "mode.code"])
                group("Views", ShellIA.aciViewIds)
            }
            .padding(16)
        }
        .background(Color("BgPanel").ignoresSafeArea())
        .navigationTitle("Choose a preview")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func group(_ title: String, _ ids: [String]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
            LazyVGrid(columns: cols, spacing: 14) {
                ForEach(ids, id: \.self) { tile($0) }
            }
        }
    }

    private func tile(_ id: String) -> some View {
        let picked = store.bigList(scope: store.bigEditScope).contains(id)
        return Button {
            Haptics.selection()
            store.setBig(slot: slot, id: id, mode: store.bigEditScope)
            dismiss()
        } label: {
            VStack(spacing: 6) {
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(Color("FillNeutral"))
                    .aspectRatio(1, contentMode: .fit)
                    .overlay(ACIViewIcon(id: id, size: 24).foregroundColor(Color("TextPrimary")))
                    .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .overlay(alignment: .topTrailing) {
                        if picked {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextPrimary"))
                                .background(Circle().fill(Color("BgPanel")))
                                .offset(x: 4, y: -4)
                        }
                    }
                Text(ACIViewMeta.label(id))
                    .font(.system(size: 11))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(ACIViewMeta.label(id) + (picked ? ", in a slot" : ""))
        .accessibilityIdentifier("editRailBigPick\(id)")
    }
}
