import SwiftUI

// -----------------------------------------------------------------------------
// The Customize section hero for Skills and Plugins: the web's SectionHero
// (allternit-ai src/views/customize/SectionHero.tsx + hero.css). One panel,
// ink in light mode and white in dark mode, led by the section's A://TERNIT
// lockup and its sweep. It shows the official Allternit items in turn (every
// 4.5 s), each with its cover art on the right fading in from a blurred copy;
// dots jump to an item. Items with no art show only the copy. Reduced motion:
// no cycling.
// -----------------------------------------------------------------------------

/// OFFICIAL_COVERS (OfficialShelf.tsx): cover art per official item, keyed by
/// display name without "Allternit". Served from the web app's public folder.
enum OfficialCovers {
    private static let files: [String: String] = [
        "alabs course pipeline": "alabs",
        "codebase to course": "course",
        "excel": "excel",
        "powerpoint": "powerpoint",
        "word": "word",
        "chrome": "chrome",
        "word documents": "word",
        "powerpoint decks": "powerpoint",
        "agent orchestrator": "orchestrator",
        "steer parallel agent": "steer",
        "clone website": "clone",
        "mobile app design": "mobile",
    ]

    /// "Allternit for Excel" → "Excel".
    static func displayName(_ name: String) -> String {
        let trimmed = name.replacingOccurrences(of: #"^Allternit\s+(for\s+)?"#, with: "", options: [.regularExpression, .caseInsensitive])
            .trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? name : trimmed
    }

    /// The cover for a panel: dark art on the ink panel, light art on the white one.
    @MainActor static func art(for name: String, darkPanel: Bool) -> URL? {
        guard let file = files[displayName(name).lowercased()] else { return nil }
        return URL(string: "/official-covers/\(file)\(darkPanel ? "" : "-light").jpg", relativeTo: ArtifactLiveWebView.webOrigin)
    }
}

struct CustomizeSectionHero<Actions: View>: View {
    /// Section name for the lockup ("Skills" → A://TERNIT SKILLS).
    let lockup: String
    let items: [CustomizeItem]
    let eyebrow: (CustomizeItem) -> String
    @ViewBuilder let actions: (CustomizeItem, HeroPalette) -> Actions

    @Environment(\.colorScheme) private var colorScheme
    @ReducedMotion private var reduceMotion
    @State private var at = 0

    var body: some View {
        if !items.isEmpty {
            let palette = HeroPalette(dark: colorScheme == .dark)
            let index = min(at, items.count - 1)
            let item = items[index]
            let art = OfficialCovers.art(for: item.name, darkPanel: colorScheme != .dark)
            ZStack(alignment: .topLeading) {
                if let art {
                    // Blurred copy behind everything, then the sharp art, faded in from the left.
                    CoverImage(url: art)
                        .blur(radius: 40)
                        .scaleEffect(1.35)
                        .opacity(0.5)
                    CoverImage(url: art)
                        .opacity(0.4)
                        .mask(LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: UnitPoint(x: 0.48, y: 0.5)))
                    LinearGradient(stops: [.init(color: palette.bg, location: 0.22), .init(color: palette.bg.opacity(0), location: 0.7)],
                                   startPoint: .leading, endPoint: .trailing)
                }
                VStack(alignment: .leading, spacing: 24) {
                    LockupSweep(suffix: lockup.uppercased(), height: 12, ink: palette.fg)
                    copy(item, palette: palette)
                        .id(item.id)
                        .transition(.asymmetric(insertion: .opacity.combined(with: .offset(y: 8)), removal: .identity))
                    if items.count > 1 {
                        HStack(spacing: 6) {
                            ForEach(Array(items.enumerated()), id: \.element.id) { k, other in
                                let on = k == index
                                Button {
                                    withAnimation(.easeOut(duration: 0.3)) { at = k }
                                } label: {
                                    Capsule()
                                        .fill(on ? palette.fg : palette.dot)
                                        .frame(width: on ? 18 : 6, height: 6)
                                        .frame(minHeight: 24)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(other.name)
                                .accessibilityAddTraits(on ? .isSelected : [])
                            }
                        }
                    }
                }
                .padding(24)
            }
            .frame(maxWidth: .infinity, minHeight: 220, alignment: .topLeading)
            .background(palette.bg)
            .clipShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(palette.border, lineWidth: 1))
            .animation(reduceMotion ? nil : .easeOut(duration: 0.6), value: index)
            .task(id: items.count) {
                guard items.count > 1, !reduceMotion else { return }
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(4.5))
                    if Task.isCancelled { break }
                    at = (min(at, items.count - 1) + 1) % items.count
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Featured \(lockup.lowercased())")
        }
    }

    private func copy(_ item: CustomizeItem, palette: HeroPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(eyebrow(item).uppercased())
                .font(.system(size: 11, design: .monospaced))
                .tracking(1.3)
                .foregroundColor(palette.sub)
            Text(OfficialCovers.displayName(item.name))
                .font(.system(size: 22, weight: .medium))
                .tracking(-0.3)
                .foregroundColor(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 4)
            if !item.description.isEmpty {
                Text(item.description)
                    .font(.system(size: 14))
                    .lineSpacing(3)
                    .lineLimit(2)
                    .foregroundColor(palette.sub)
                    .padding(.top, 6)
            }
            HStack(spacing: 8) { actions(item, palette) }
                .padding(.top, 16)
        }
        .frame(maxWidth: 440, alignment: .leading)
    }
}

/// Cover art filling the panel; nothing while it loads or when it fails.
private struct CoverImage: View {
    let url: URL

    var body: some View {
        AsyncImage(url: url) { phase in
            if let image = phase.image {
                image.resizable().scaledToFill()
            } else {
                Color.clear
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipped()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Hero buttons: solid (Add) and outline (View), coloured for the panel.
struct HeroButtonLabel: View {
    let title: String
    var icon: String? = nil
    var solid = true
    var busy = false
    let palette: HeroPalette

    var body: some View {
        HStack(spacing: 6) {
            if busy {
                ProgressView().controlSize(.mini).tint(palette.bg)
            } else if let icon {
                PhIcon(icon, size: 13)
            }
            Text(title).font(.system(size: 13, weight: solid ? .medium : .regular))
        }
        .foregroundColor(solid ? palette.bg : palette.fg)
        .padding(.horizontal, 16)
        .frame(height: 36)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(solid ? palette.fg : .clear))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(solid ? .clear : palette.line, lineWidth: 1))
    }
}

// MARK: - Catalog tab hero (featured spotlight)

/// One featured item in a Catalog tab's hero: real catalog data only (a
/// connector, an MCP server, a skill, a plugin, a command, a CLI tool), each
/// with a small scene of the moment it is used in.
struct CatalogSpot: Identifiable {
    enum Icon {
        case app(id: String, name: String, url: String?)
        case plugin(String)
        case text(String)
        case ph(String)
    }

    enum Scene {
        /// Gizzi answering in a chat, using the app.
        case connector(logo: Icon)
        /// The app's own card opened in the chat.
        case mcpApp(logo: Icon, category: String)
        /// The skill's SKILL.md.
        case skill(slug: String, description: String)
        /// A document the Office add-in just edited.
        case office(ArtifactStudioKind)
        /// The browser companion working on a page.
        case chrome
        /// An official cover: the whole picture behind the block word (C).
        case cover(file: String, word: String, kind: String)
        /// The / list with this command picked.
        case slash(triggers: [(String, String)], picked: String)
        /// Install, then sign in with your own plan.
        case cli(name: String?)
        /// Event → bot starts → asks before it acts.
        case webhook
    }

    let id: String
    let kind: String
    let name: String
    let line: String
    let icon: Icon
    let scene: Scene
    var action: (() -> Void)? = nil
}

/// OFFICIAL Commands (web section-official.ts COMMANDS): name, trigger,
/// description and cover. Added on the computer from Desktop.
enum OfficialCommands {
    static let all: [(trigger: String, name: String, description: String, word: String, cover: String)] = [
        ("review", "Review", "Review the current changes for bugs, risky edits and missing tests, most severe first.", "REVIEW", "review"),
        ("handoff", "Handoff", "Write a handoff note so another person or session can pick this work up cold.", "HANDOFF", "handoff"),
        ("standup", "Standup", "Summarise what changed in this project since yesterday, for a standup or status update.", "STANDUP", "standup"),
        ("explain", "Explain", "Explain a file, function or folder: what it does, how data moves through it, and what depends on it.", "EXPLAIN", "explain"),
    ]
}

/// The Catalog's hero on every tab: the bundled web hero loop
/// (aci_preview_catalog_<light|graphite>.mp4, played by ACICardPreview, poster
/// PNG under Reduce Motion), then the tab's lockup, headline and line.
struct CatalogVideoHero: View {
    let suffix: String
    let title: String
    let line: String

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ACICardPreview(id: "catalog")
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            LockupSweep(suffix: suffix, height: 12)
                .padding(.top, 16)
            Text(title)
                .font(.system(size: 18, weight: .semibold))
                .tracking(-0.2)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
            Text(line)
                .font(.system(size: 13.5))
                .lineSpacing(2)
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 4)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The Catalog's top card on every tab (web CatalogHero): a scene frame that
/// shows the featured item in its real moment, the tab's A://TERNIT lockup,
/// headline and line, then the featured item with ‹ › and its place. Items
/// turn every 7 s; a touch holds the current one; Reduce Motion never turns.
struct CatalogTabHero: View {
    /// The lockup suffix ("CATALOG", "MCP", "CLI TOOLS").
    let suffix: String
    let title: String
    let line: String
    let spots: [CatalogSpot]
    /// The scene to show when the tab has no featured item yet.
    var fallback: CatalogSpot.Scene? = nil

    @ReducedMotion private var reduceMotion
    @State private var at = 0
    @State private var lastTouch = Date.distantPast

    static let interval: Double = 7

    var body: some View {
        let index = spots.isEmpty ? 0 : min(at, spots.count - 1)
        let spot = spots.isEmpty ? nil : spots[index]
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                if let scene = spot?.scene ?? fallback {
                    CatalogSpotScene(scene: scene, name: spot?.name)
                        .id(spot?.id ?? "fallback")
                        .transition(.opacity)
                }
            }
            .frame(maxWidth: .infinity)
            .frame(height: 164)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .accessibilityHidden(true)

            LockupSweep(suffix: suffix, height: 12)
                .padding(.top, 16)
            Text(title)
                .font(.system(size: 18, weight: .semibold))
                .tracking(-0.2)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
            Text(line)
                .font(.system(size: 13.5))
                .lineSpacing(2)
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 4)

            if let spot {
                Rectangle().fill(Color("BorderSubtle")).frame(height: 1).padding(.top, 14)
                featured(spot)
                    .id(spot.id)
                    .transition(.opacity)
                    .padding(.top, 12)
                controls(spot, index: index)
                    .padding(.top, 12)
            }
        }
        .padding(12)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 20, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .animation(reduceMotion ? nil : .easeOut(duration: 0.35), value: index)
        // A touch anywhere on the card holds the current item.
        .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in lastTouch = Date() }.onEnded { _ in lastTouch = Date() })
        .task(id: "\(spots.count)-\(reduceMotion)") {
            guard spots.count > 1, !reduceMotion else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.interval))
                if Task.isCancelled { break }
                guard Date().timeIntervalSince(lastTouch) >= Self.interval else { continue }
                at = (min(at, spots.count - 1) + 1) % spots.count
            }
        }
        .onChange(of: suffix) { _, _ in at = 0 }
    }

    private func featured(_ spot: CatalogSpot) -> some View {
        HStack(alignment: .top, spacing: 12) {
            CatalogSpotIcon(icon: spot.icon, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(spot.name)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(spot.kind)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
                Text(spot.line)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    // Two lines always reserved, so a one-line item doesn't change the
                    // card's height and move the doors below when the spotlight turns.
                    .lineLimit(2, reservesSpace: true)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Featured \(spot.kind.lowercased()): \(spot.name). \(spot.line)")
    }

    private func controls(_ spot: CatalogSpot, index: Int) -> some View {
        HStack(spacing: 8) {
            if let action = spot.action {
                Button {
                    Haptics.light()
                    action()
                } label: {
                    Text("Open")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundColor(Color("BgPrimary"))
                        .padding(.horizontal, 16)
                        .frame(minHeight: 34)
                        .background(Capsule().fill(Color("TextPrimary")))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open \(spot.name)")
            }
            if spots.count > 1 {
                stepButton("chevron.left", label: "Previous featured item") { step(-1) }
                stepButton("chevron.right", label: "Next featured item") { step(1) }
                Text("\(index + 1) / \(spots.count)")
                    .font(.system(size: 12).monospacedDigit())
                    .foregroundColor(Color("TextTertiary"))
                    .accessibilityLabel("Item \(index + 1) of \(spots.count)")
            }
            Spacer(minLength: 0)
        }
    }

    private func stepButton(_ symbol: String, label: String, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.selection()
            lastTouch = Date()
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 12, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 34, height: 34)
                .background(Circle().fill(Color("FillNeutral")))
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func step(_ by: Int) {
        guard !spots.isEmpty else { return }
        at = (min(at, spots.count - 1) + by + spots.count) % spots.count
    }
}

/// A featured item's icon: the app's real logo, a plugin's real mark, a
/// short text tile ("MD", "/") or a Phosphor glyph.
struct CatalogSpotIcon: View {
    let icon: CatalogSpot.Icon
    var size: CGFloat = 36

    var body: some View {
        Group {
            switch icon {
            case .app(let id, let name, let url):
                AppLogoView(id: id, name: name, url: url, size: size)
            case .plugin(let id):
                FeaturePluginMark(id: id, size: size)
            case .text(let t):
                Text(t)
                    .font(.system(size: size * 0.33, weight: .bold, design: .monospaced))
                    .foregroundColor(Color("BgPrimary"))
                    .frame(width: size, height: size)
                    .background(RoundedRectangle(cornerRadius: size * 0.23, style: .continuous).fill(Color("TextPrimary")))
            case .ph(let name):
                PhIcon(name, size: size * 0.45)
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: size, height: size)
                    .overlay(RoundedRectangle(cornerRadius: size * 0.23, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            }
        }
        .accessibilityHidden(true)
    }
}

/// The small scenes. Neutral tokens, so they read in light and dark; the
/// terminal and covers are ink in both. Reduce Motion: final frame.
struct CatalogSpotScene: View {
    let scene: CatalogSpot.Scene
    let name: String?

    @ReducedMotion private var reduceMotion
    @State private var shown = false

    private static let ink = Color(hex: "#141413")
    private static let coral = Color(hex: "#D97757")

    var body: some View {
        content
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onAppear {
                if reduceMotion { shown = true } else { withAnimation(.easeOut(duration: 0.9).delay(0.25)) { shown = true } }
            }
    }

    @ViewBuilder
    private var content: some View {
        switch scene {
        case .connector(let logo):
            VStack(alignment: .leading, spacing: 8) {
                bubble("What changed in \(name ?? "my app") this week?", mine: true)
                HStack(alignment: .top, spacing: 8) {
                    CatalogSpotIcon(icon: logo, size: 22)
                    VStack(alignment: .leading, spacing: 5) {
                        Text("Checked \(name ?? "the app"). Here is what changed:")
                            .font(.system(size: 11.5))
                            .foregroundColor(Color("TextPrimary"))
                        bar(0.9); bar(0.7); bar(0.5)
                    }
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                    .opacity(shown ? 1 : 0)
                    .offset(y: shown ? 0 : 6)
                }
            }
            .frame(maxWidth: .infinity, alignment: .top)
        case .mcpApp(let logo, let category):
            VStack(alignment: .leading, spacing: 8) {
                bubble("Open \(name ?? "the app") here", mine: true)
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        CatalogSpotIcon(icon: logo, size: 16)
                        Text(name ?? "App").font(.system(size: 11, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        Text(category).font(.system(size: 10)).foregroundColor(Color("TextTertiary"))
                        Spacer(minLength: 0)
                        Text("MCP app").font(.system(size: 9.5)).foregroundColor(Color("TextSecondary"))
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Capsule().fill(Color("FillNeutral")))
                    }
                    ForEach(0..<3, id: \.self) { i in
                        HStack(spacing: 6) {
                            Circle().fill(i == 0 ? Self.coral : Color("TextTertiary").opacity(0.5)).frame(width: 6, height: 6)
                            bar([0.62, 0.48, 0.55][i])
                            Capsule().fill(Color("TextTertiary").opacity(0.35)).frame(width: 28, height: 4)
                        }
                    }
                }
                .padding(10)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                .opacity(shown ? 1 : 0)
                .scaleEffect(shown ? 1 : 0.97, anchor: .top)
            }
            .frame(maxWidth: .infinity, alignment: .top)
        case .skill(let slug, let description):
            window(title: "SKILL.md") {
                VStack(alignment: .leading, spacing: 3) {
                    mono("---", Color("TextTertiary"))
                    (Text("name: ").foregroundColor(Color("TextTertiary")) + Text(slug).foregroundColor(Color("TextPrimary")).bold())
                        .font(.system(size: 10.5, design: .monospaced)).lineLimit(1)
                    (Text("description: ").foregroundColor(Color("TextTertiary")) + Text(description).foregroundColor(Color("TextSecondary")))
                        .font(.system(size: 10.5, design: .monospaced)).lineLimit(3)
                    mono("---", Color("TextTertiary"))
                }
            }
        case .office(let kind):
            window(title: kind == .docs ? "Report.docx" : kind == .sheets ? "Budget.xlsx" : "Deck.pptx", icon: AnyView(ArtifactKindIcon(kind: kind, size: 14))) {
                VStack(alignment: .leading, spacing: 6) {
                    bar(0.45, height: 6, color: Color("TextPrimary"))
                    bar(0.9); bar(0.75)
                    HStack {
                        Spacer()
                        Label("Edited by Allternit", systemImage: "checkmark")
                            .font(.system(size: 10))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(Capsule().fill(Color("BgPrimary")))
                            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                            .opacity(shown ? 1 : 0)
                    }
                }
            }
        case .chrome:
            window(title: "Your browser", icon: AnyView(FeaturePluginMark(id: "allternit-chrome", size: 14))) {
                VStack(alignment: .leading, spacing: 6) {
                    bar(0.8); bar(0.6); bar(0.7)
                    HStack(spacing: 6) {
                        Image("MatrixLogo").resizable().scaledToFit().frame(width: 12, height: 12)
                        Text("Summarizing this page")
                            .font(.system(size: 10.5))
                            .foregroundColor(Color("TextPrimary"))
                    }
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(Capsule().fill(Color("BgPrimary")))
                    .opacity(shown ? 1 : 0)
                }
            }
        case .cover(let file, let word, let kind):
            CatalogCoverArt(file: file, word: word, kind: kind)
                .padding(-14)
        case .slash(let triggers, let picked):
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(triggers.prefix(4).enumerated()), id: \.offset) { _, t in
                    HStack(spacing: 10) {
                        Text("/\(t.0)").font(.system(size: 11, weight: .semibold, design: .monospaced)).foregroundColor(Color("TextPrimary"))
                            .frame(width: 76, alignment: .leading).lineLimit(1)
                        Text(t.1).font(.system(size: 10.5)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                    .padding(.horizontal, 8).frame(height: 24)
                    .background(RoundedRectangle(cornerRadius: 6).fill(t.0 == picked ? Color("FillNeutral") : .clear))
                }
                Spacer(minLength: 6)
                HStack(spacing: 4) {
                    Text("/\(picked)").font(.system(size: 11, weight: .semibold, design: .monospaced)).foregroundColor(Color("TextPrimary"))
                    Rectangle().fill(Color("TextPrimary")).frame(width: 1.5, height: 12).opacity(shown ? 1 : 0)
                }
                .padding(.horizontal, 10).frame(height: 30).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("BgPrimary")))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            }
            .padding(8)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        case .cli(let cliName):
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 4) {
                    ForEach(0..<3, id: \.self) { _ in Circle().fill(Color.white.opacity(0.3)).frame(width: 6, height: 6) }
                    Text("Terminal").font(.system(size: 10, design: .monospaced)).foregroundColor(.white.opacity(0.6)).padding(.leading, 4)
                }
                Text("Installing \(cliName ?? "a coding CLI")").font(.system(size: 11, design: .monospaced)).foregroundColor(.white)
                GeometryReader { g in
                    Capsule().fill(Color.white.opacity(0.15))
                        .overlay(alignment: .leading) { Capsule().fill(Self.coral).frame(width: g.size.width * (shown ? 1 : 0.1)) }
                }
                .frame(height: 4)
                Group {
                    Text("✓ Installed").foregroundColor(.white.opacity(0.75))
                    Text("Signing in with your own plan").foregroundColor(.white)
                    Text("✓ Signed in, ready as a brain").foregroundColor(.white.opacity(0.75))
                }
                .font(.system(size: 11, design: .monospaced))
                .opacity(shown ? 1 : 0)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Self.ink))
        case .webhook:
            VStack(alignment: .leading, spacing: 6) {
                step("An event arrives", sub: "The app calls your bot's private address", icon: AnyView(PhIcon("webhooks-logo", size: 13).foregroundColor(Color("TextPrimary"))))
                step("Bot started", sub: "It reads the event", icon: AnyView(AProtocolMark(height: 7)))
                    .opacity(shown ? 1 : 0.35)
                HStack(spacing: 6) {
                    Image(systemName: "checkmark").font(.system(size: 9, weight: .bold)).foregroundColor(Color("TextPrimary"))
                    Text("Asks before it acts").font(.system(size: 11, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    Spacer(minLength: 0)
                    Text("Approve").font(.system(size: 10, weight: .medium)).foregroundColor(Color("BgPrimary"))
                        .padding(.horizontal, 8).padding(.vertical, 3).background(Capsule().fill(Color("TextPrimary")))
                    Text("Skip").font(.system(size: 10)).foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 8).padding(.vertical, 3).background(Capsule().fill(Color("FillNeutral")))
                }
                .padding(8)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("BgPanel")))
                .opacity(shown ? 1 : 0)
            }
            .frame(maxWidth: .infinity, alignment: .top)
        }
    }

    private func bubble(_ text: String, mine: Bool) -> some View {
        HStack {
            if mine { Spacer(minLength: 40) }
            Text(text)
                .font(.system(size: 11.5))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
                .padding(.horizontal, 10).padding(.vertical, 6)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        }
    }

    private func bar(_ fraction: CGFloat, height: CGFloat = 4, color: Color = Color("TextTertiary").opacity(0.35)) -> some View {
        GeometryReader { g in
            Capsule().fill(color).frame(width: g.size.width * fraction)
        }
        .frame(height: height)
    }

    private func mono(_ text: String, _ color: Color) -> some View {
        Text(text).font(.system(size: 10.5, design: .monospaced)).foregroundColor(color)
    }

    private func step(_ title: String, sub: String, icon: AnyView) -> some View {
        HStack(spacing: 8) {
            icon.frame(width: 24, height: 24).background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.system(size: 11, weight: .medium)).foregroundColor(Color("TextPrimary"))
                Text(sub).font(.system(size: 9.5)).foregroundColor(Color("TextTertiary")).lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .padding(6)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("BgPanel")))
    }

    private func window<Body: View>(title: String, icon: AnyView? = nil, @ViewBuilder body: () -> Body) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 5) {
                ForEach(0..<3, id: \.self) { _ in Circle().fill(Color("TextTertiary").opacity(0.35)).frame(width: 5, height: 5) }
                if let icon { icon.padding(.leading, 4) }
                Text(title).font(.system(size: 10, design: .monospaced)).foregroundColor(Color("TextTertiary")).padding(.leading, icon == nil ? 4 : 0)
            }
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            body()
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }
}

/// An official cover in a compact card (C): the whole picture fills the
/// frame, a dark fade from the left keeps the block word readable, then the
/// A://TERNIT lockup, the word and the kind. Ink in both modes.
struct CatalogCoverArt: View {
    let file: String
    let word: String
    let kind: String

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            Color(hex: "#141413")
            if let url = URL(string: "/official-covers/\(file).jpg", relativeTo: ArtifactLiveWebView.webOrigin) {
                AsyncImage(url: url) { phase in
                    if let image = phase.image { image.resizable().scaledToFill() } else { Color.clear }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
            }
            LinearGradient(stops: [.init(color: .black.opacity(0.72), location: 0),
                                   .init(color: .black.opacity(0.35), location: 0.45),
                                   .init(color: .clear, location: 0.8)],
                           startPoint: .leading, endPoint: .trailing)
            VStack(alignment: .leading, spacing: 0) {
                LockupSweep(suffix: "", height: 8, ink: .white.opacity(0.75))
                Spacer(minLength: 0)
                BlockText(word, height: 20, color: .white)
                Text(kind.uppercased())
                    .font(.system(size: 9, design: .monospaced))
                    .tracking(1.2)
                    .foregroundColor(.white.opacity(0.6))
                    .padding(.top, 6)
            }
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .clipped()
        .accessibilityHidden(true)
    }
}
