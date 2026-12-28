import SwiftUI
import UIKit

// -----------------------------------------------------------------------------
// A computer drawn as the hardware it is, with its own picture in the display
// (Eoj's pick C1, 12-27). Card → sheet → live screen is one continuous move:
//
//   tap card      card grows into the sheet, the hardware slides to its middle   ~0.36 s
//                 the sheet's rows fade in 0.1 s behind it
//   See the screen the picture leaves the display and fills the phone            ~0.40 s
//                 then the viewer opens underneath it, without its own animation
//   back / close  the same path in reverse, from wherever it is
//   Reduce Motion everything is a 0.15 s fade
//
// The images are ours, rendered from our own 3D models. The display area is
// transparent; `screen` is where it sits in the image.
// -----------------------------------------------------------------------------

enum ComputerArt: String, CaseIterable {
    case laptop, air, winlaptop, studio = "studio-screen", mini = "mini-screen", imac, pc, box = "box-screen", server, cloud

    var image: Image { Image("computer-\(rawValue)") }

    /// The Mac this is, in words; nil when the image is only a stand-in.
    var family: String? {
        switch self {
        case .laptop: return "MacBook Pro"
        case .air: return "MacBook Air"
        case .studio: return "Mac Studio"
        case .mini: return "Mac mini"
        case .imac: return "iMac"
        default: return nil
        }
    }

    /// Width over height of the image.
    var aspect: CGFloat {
        switch self {
        case .laptop, .winlaptop: return 1.4938
        case .air: return 1.5
        case .studio: return 1.8228
        case .mini: return 1.6107
        case .imac: return 1.1355
        case .pc: return 1.5799
        case .box: return 1.6418
        case .server: return 2.4309
        case .cloud: return 1.2996
        }
    }

    /// The display, as a share of the image. A server has none.
    var screen: CGRect? {
        func r(_ x: CGFloat, _ y: CGFloat, _ x2: CGFloat, _ y2: CGFloat) -> CGRect { CGRect(x: x, y: y, width: x2 - x, height: y2 - y) }
        switch self {
        case .laptop: return r(0.0819, 0.0643, 0.9181, 0.8589)
        case .air: return r(0.0819, 0.0646, 0.9181, 0.8625)
        case .winlaptop: return r(0.0889, 0.0747, 0.9111, 0.8485)
        case .studio: return r(0.0319, 0.0557, 0.6472, 0.7519)
        case .mini: return r(0.0333, 0.0604, 0.7292, 0.7562)
        case .imac: return r(0.05, 0.0787, 0.95, 0.6735)
        case .pc: return r(0.0352, 0.0826, 0.7205, 0.7092)
        case .box: return r(0.033, 0.0597, 0.7148, 0.7556)
        case .cloud: return r(0.0458, 0.0884, 0.9542, 0.8032)
        case .server: return nil
        }
    }

    /// Picks the hardware from what the computer reports. `model` is the Mac's model
    /// name or code ("MacBook Pro", "MacBookPro18,3") or the PC's maker, model and case
    /// type. Without one the computer's name often says it; else a plain machine of its system.
    static func match(model: String?, name: String, os: String, cloud: Bool) -> ComputerArt {
        if cloud { return .cloud }
        let system = os.lowercased()
        let mac = system.contains("mac") || system.contains("darwin")
        for text in [model, name].compactMap({ $0?.lowercased().replacingOccurrences(of: " ", with: "") }) {
            if text.contains("macbookair") { return .air }
            if text.contains("macbook") { return .laptop }
            if text.contains("macmini") { return .mini }
            if text.contains("macstudio") || text.contains("macpro") { return .studio }
            if text.contains("imac") { return .imac }
            if let art = appleCodes[text] { return art }
        }
        if mac { return .laptop }
        // A small desktop box, by its model or by what its owner called it.
        let words = "\(model ?? "") \(name)".lowercased()
        if smallBoxes.contains(where: words.contains) { return .box }
        let hint = (model ?? "").lowercased()
        let portable = ["laptop", "notebook", "portable", "convertible", "thinkpad", "surface"].contains { hint.contains($0) }
        if portable { return .winlaptop }
        if system.contains("win") { return .pc }
        return ["desktop", "tower", "workstation"].contains { hint.contains($0) } ? .pc : .server
    }

    private static let smallBoxes = ["mini pc", "minipc", "mini-pc", "zgx", "dgx spark", "z2 mini", "thinkcentre tiny",
                                     "optiplex micro", "elitedesk mini", "prodesk mini", "beelink", "minisforum", "geekom"]

    /// True when a model code names a Mac we recognise (not a stand-in for an unknown one).
    static func knows(_ model: String) -> Bool {
        let m = model.lowercased().replacingOccurrences(of: " ", with: "")
        return appleCodes[m] != nil || ["macbook", "macmini", "imac"].contains { m.contains($0) }
    }

    /// Apple silicon codes that don't say what the machine is.
    private static let appleCodes: [String: ComputerArt] = {
        var out: [String: ComputerArt] = [:]
        for c in ["mac14,2", "mac14,15", "mac15,12", "mac15,13", "mac16,12", "mac16,13"] { out[c] = .air }
        for c in ["mac14,3", "mac14,12", "mac16,10", "mac16,11"] { out[c] = .mini }
        for c in ["mac13,1", "mac13,2", "mac14,8", "mac14,13", "mac14,14", "mac15,14", "mac16,9"] { out[c] = .studio }
        for c in ["mac14,5", "mac14,6", "mac14,7", "mac14,9", "mac14,10", "mac15,3", "mac15,6", "mac15,7", "mac15,8", "mac15,9", "mac15,10",
                  "mac15,11", "mac16,1", "mac16,5", "mac16,6", "mac16,7", "mac16,8", "mac17,2"] { out[c] = .laptop }
        for c in ["mac15,4", "mac15,5", "mac16,2", "mac16,3"] { out[c] = .imac }
        return out
    }()

    /// The image and its display inside a box, standing on the box's bottom edge.
    func frames(in box: CGSize) -> (device: CGRect, screen: CGRect?) {
        let w = min(box.width, box.height * aspect), h = w / aspect
        let d = CGRect(x: (box.width - w) / 2, y: box.height - h, width: w, height: h)
        return (d, screen.map { CGRect(x: d.minX + $0.minX * w, y: d.minY + $0.minY * h, width: $0.width * w, height: $0.height * h) })
    }
}

/// The last picture each computer sent while the app is open. Memory only: a
/// picture of someone's screen is never written to the phone, and it goes when the account changes.
@MainActor final class ComputerPictures: ObservableObject {
    static let shared = ComputerPictures()
    @Published private var pictures: [String: UIImage] = [:]
    private var account = NativeAccountSessionIdentity.current

    subscript(id: String) -> UIImage? {
        get { account == .current ? pictures[id] : nil }
        set {
            if account != .current { pictures = [:]; account = .current }
            pictures[id] = newValue
        }
    }

    /// The viewer knows a paired computer by its own record; the cards know it by its runtime.
    subscript(record: ComputerRecord) -> UIImage? {
        get { self[record.screenRoute?.runtimeId ?? record.id] ?? self[record.id] }
        set {
            let small = newValue?.preparingThumbnail(of: Self.size(newValue)) ?? newValue
            self[record.id] = small
            if let runtime = record.screenRoute?.runtimeId, record.kind == "local" { self[runtime] = small }
        }
    }

    private static func size(_ image: UIImage?) -> CGSize {
        guard let s = image?.size, s.width > 0 else { return CGSize(width: 1, height: 1) }
        let k = min(1, 1440 / s.width)
        return CGSize(width: s.width * k, height: s.height * k)
    }
}

/// One computer, whichever list it came from.
struct ComputerCardModel: Identifiable, Equatable {
    enum Source: Equatable {
        case console(ACIComputersClient.ConsoleComputer)
        case paired(RelayRuntimeDevice)
    }
    let source: Source
    /// Agents working on it right now.
    var agents: [String] = []

    var id: String { switch source { case .console(let c): return c.id; case .paired(let d): return d.id } }
    var name: String { switch source { case .console(let c): return c.name; case .paired(let d): return d.displayName } }
    /// The runtime device behind it, for the screen route and the picture.
    var runtimeId: String { switch source { case .console(let c): return c.relayId; case .paired(let d): return d.id } }

    private var hardware: String? { switch source { case .console(let c): return c.hardwareModel; case .paired(let d): return d.hardwareModel } }
    private var isCloud: Bool { switch source { case .console(let c): return c.kind == "cloud"; case .paired(let d): return d.accountCloud == true } }
    private var system: String { switch source { case .console(let c): return c.osFamily.isEmpty ? c.os : c.osFamily; case .paired(let d): return d.platform ?? "" } }

    var art: ComputerArt { .match(model: hardware, name: name, os: system, cloud: isCloud) }

    var online: Bool {
        switch source {
        case .console(let c): return ["running", "online", "ready"].contains(c.status.lowercased())
        case .paired(let d): return d.status != "offline"
        }
    }

    var status: String {
        if online, let first = agents.first { return agents.count == 1 ? "\(first) is working" : "\(agents.count) agents working" }
        switch source {
        case .paired: return online ? "Online" : "Offline"
        case .console(let c): return online ? "Online" : c.status.capitalized
        }
    }

    /// What it is: the model when it says so, else its system.
    var detail: String {
        if isCloud { return "Allternit Cloud" }
        if let hardware, !hardware.isEmpty, ComputerArt.knows(hardware) || !hardware.contains(",") {
            // "Mac13,1" says nothing to a person; "Mac Studio" does.
            guard hardware.contains(",") else { return hardware }
            if let family = art.family { return family }
        }
        if case .console(let c) = source, !c.os.isEmpty { return c.os }
        return system.isEmpty ? "" : (system.lowercased() == "darwin" ? "macOS" : system.capitalized)
    }

    @MainActor var picture: UIImage? { ComputerPictures.shared[runtimeId] ?? ComputerPictures.shared[id] }
}

/// The hardware with a picture in its display.
struct ComputerDevice: View {
    let art: ComputerArt
    var picture: UIImage?
    var awake = true
    let box: CGSize

    var body: some View {
        let f = art.frames(in: box)
        ZStack(alignment: .topLeading) {
            if let s = f.screen {
                ComputerGlass(picture: picture)
                    .frame(width: s.width + 2, height: s.height + 2).clipped()
                    .saturation(awake ? 1 : 0.4).brightness(awake ? 0 : -0.45)
                    .offset(x: s.minX - 1, y: s.minY - 1)
            }
            art.image.resizable().frame(width: f.device.width, height: f.device.height)
                .offset(x: f.device.minX, y: f.device.minY)
        }
        .frame(width: box.width, height: box.height, alignment: .topLeading)
        .compositingGroup()
        .shadow(color: .black.opacity(0.18), radius: box.height * 0.05, y: box.height * 0.045)
        .accessibilityHidden(true)
    }
}

/// A display's contents: its picture, or a plain dark display when it hasn't sent one. Never a made-up desktop.
private struct ComputerGlass: View {
    let picture: UIImage?
    var body: some View {
        if let picture {
            Color.clear.overlay { Image(uiImage: picture).resizable().scaledToFill() }
        } else {
            LinearGradient(colors: [Color(white: 0.24), Color(white: 0.11)], startPoint: .topLeading, endPoint: .bottomTrailing)
        }
    }
}

/// Name and status under the hardware.
struct ComputerCardLabel: View {
    let model: ComputerCardModel
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(model.name).font(.system(size: 15, weight: .semibold)).foregroundStyle(Color("TextPrimary"))
            HStack(spacing: 6) {
                Circle().fill(model.online ? Theme.statusSuccess : Color("TextTertiary")).frame(width: 7, height: 7)
                Text(model.status).font(.system(size: 13)).foregroundStyle(Color("TextSecondary"))
            }
        }
        .lineLimit(1)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct ComputerCard<Over: View>: View {
    static var pad: CGFloat { 14 }
    static var deviceHeight: CGFloat { 102 }

    let model: ComputerCardModel
    /// Its place is empty while the sheet that grew from it is open.
    var lifted = false
    let onOpen: (CGRect) -> Void
    @ViewBuilder var over: () -> Over
    @ObservedObject private var pictures = ComputerPictures.shared
    @State private var frame: CGRect = .zero

    var body: some View {
        Button { Haptics.light(); onOpen(frame) } label: {
            VStack(alignment: .leading, spacing: 12) {
                GeometryReader { g in
                    ComputerDevice(art: model.art, picture: model.picture, awake: model.online, box: g.size)
                }
                .frame(height: Self.deviceHeight)
                ComputerCardLabel(model: model)
            }
            .padding(Self.pad)
            .background(RoundedRectangle(cornerRadius: 24, style: .continuous).fill(Color("BgPrimary")))
            .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
        }
        .buttonStyle(ComputerCardPress())
        .overlay(alignment: .top) { over().padding(.top, Self.pad).frame(height: Self.deviceHeight + Self.pad) }
        .opacity(lifted ? 0 : 1)
        .background(GeometryReader { g in
            Color.clear
                .onAppear { frame = g.frame(in: .global) }
                .onChange(of: g.frame(in: .global)) { _, now in frame = now }
        })
        .accessibilityLabel("\(model.name), \(model.status)")
        .accessibilityHint("Shows what you can do with this computer")
        .accessibilityIdentifier("computerCard-\(model.id)")
        #if DEBUG
        .task {
            guard ComputersGallery.isOn, ComputersGallery.openId == model.id else { return }
            try? await Task.sleep(for: .seconds(3))
            onOpen(frame)
        }
        #endif
    }
}

private struct ComputerCardPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.scaleEffect(configuration.isPressed ? PolishTokens.pressRow : 1)
            .animation(.easeOut(duration: 0.1), value: configuration.isPressed)
    }
}

/// What the sheet can open.
enum ComputerSheetAction: Equatable { case screen, terminal, files, agents, details }

/// The sheet a card grows into, and the picture that grows out of it.
struct ComputerCardSheet: View {
    struct Row: Identifiable { let action: ComputerSheetAction; let icon: String; let title: String; var note = ""; var id: String { title } }

    let model: ComputerCardModel
    /// The card's place on the glass.
    let from: CGRect
    let rows: [Row]
    /// True from "See the screen" until the picture is back in its display.
    @Binding var showsScreen: Bool
    /// The viewer has closed: the picture goes back.
    var gone = false
    let onAction: (ComputerSheetAction) -> Void
    /// The picture fills the phone: the viewer can open.
    let onFilled: () -> Void
    let onClosed: () -> Void

    @ReducedMotion private var reduceMotion
    @Environment(\.colorScheme) private var scheme
    @ObservedObject private var pictures = ComputerPictures.shared
    @State private var open = false
    @State private var filled = false
    @State private var closing = false
    @State private var drag: CGFloat = 0

    private let device = CGSize(width: 236, height: 168)
    private let deviceTop: CGFloat = 36
    private var spring: Animation { reduceMotion ? .easeOut(duration: 0.15) : .spring(response: 0.36, dampingFraction: 0.84) }
    private var sheetHeight: CGFloat { 296 + CGFloat(rows.count) * 50 + 26 }

    var body: some View {
        GeometryReader { g in
            let home = CGRect(x: 8, y: g.size.height - sheetHeight - 8, width: g.size.width - 16, height: sheetHeight)
            let start = reduceMotion ? home : from
            let now = open ? home.offsetBy(dx: 0, dy: max(0, drag)) : start
            let small = CGSize(width: from.width - ComputerCard<EmptyView>.pad * 2, height: ComputerCard<EmptyView>.deviceHeight)
            let art = CGPoint(x: (home.width - device.width) / 2, y: deviceTop)
            ZStack(alignment: .topLeading) {
                Color.black.opacity(open ? 0.3 : 0).onTapGesture(perform: close)
                    // The ✕ is the one "Close": this one's tap point is under the sheet, so activating it did nothing.
                    .accessibilityHidden(true)
                sheet(home: home, small: small, art: art)
                    .frame(width: now.width, height: now.height, alignment: .topLeading)
                    .background(Color("BgPrimary"))
                    .clipShape(RoundedRectangle(cornerRadius: open ? 40 : 24, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: open ? 40 : 24, style: .continuous).strokeBorder(Color("BorderSubtle"), lineWidth: 1))
                    .shadow(color: .black.opacity(open ? 0.22 : 0), radius: 30, y: 16)
                    .offset(x: now.minX, y: now.minY)
                    .opacity(reduceMotion && !open ? 0 : 1)
                    .gesture(DragGesture().onChanged { drag = $0.translation.height }.onEnded { v in
                        if v.translation.height > 90 || v.predictedEndTranslation.height > 260 { close() }
                        else { withAnimation(spring) { drag = 0 } }
                    })
                if showsScreen { leaving(home: home, art: art, full: g.size) }
            }
        }
        .ignoresSafeArea()
        .onAppear { withAnimation(spring) { open = true } }
        #if DEBUG
        .task {
            guard ComputersGallery.isOn, launchArgumentEnabled("computers-gallery-flow") else { return }
            try? await Task.sleep(for: .seconds(2))
            onAction(.screen)
        }
        #endif
        .onChange(of: showsScreen) { _, shown in if shown { fill() } }
        .onChange(of: gone) { _, now in
            guard now, filled else { return }
            withAnimation(spring) { filled = false } completion: { showsScreen = false }
        }
        // One modal container: without this the trait lands on every child and VoiceOver reaches only one of them.
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, close)
    }

    /// The hardware is where the sheet shows it; with Reduce Motion it never travels there.
    private var placed: Bool { open || reduceMotion }

    private func sheet(home: CGRect, small: CGSize, art: CGPoint) -> some View {
        ZStack(alignment: .topLeading) {
            // The computer's own colours, behind it.
            if let picture = model.picture {
                Image(uiImage: picture).resizable().scaledToFill().frame(width: home.width + 80, height: 380).clipped()
                    .blur(radius: 50).saturation(2).opacity(open ? (scheme == .dark ? 0.4 : 0.26) : 0).offset(x: -40, y: -70)
                    .mask(alignment: .top) { LinearGradient(colors: [.black, .clear], startPoint: UnitPoint(x: 0.5, y: 0.3), endPoint: .bottom).frame(height: 330) }
                    .allowsHitTesting(false)
            }
            ComputerDevice(art: model.art, picture: model.picture, awake: model.online, box: device)
                .scaleEffect(placed ? 1 : small.height / device.height, anchor: .topLeading)
                .offset(x: placed ? art.x : ComputerCard<EmptyView>.pad + (small.width - device.width * small.height / device.height) / 2,
                        y: placed ? art.y : ComputerCard<EmptyView>.pad)
            ComputerCardLabel(model: model).frame(width: max(0, small.width))
                .offset(x: ComputerCard<EmptyView>.pad, y: ComputerCard<EmptyView>.pad + small.height + 12)
                .opacity(placed ? 0 : 1).accessibilityHidden(true)
                // Gone before the hardware passes over it; back once the card has landed.
                .animation(open ? .easeOut(duration: 0.06) : .easeOut(duration: 0.14).delay(0.18), value: open)
            details.frame(width: home.width, height: home.height, alignment: .top)
                .opacity(open ? 1 : 0).blur(radius: open || reduceMotion ? 0 : 8)
                .animation(open ? .easeOut(duration: 0.2).delay(0.1) : .easeIn(duration: 0.1), value: open)
        }
    }

    private var details: some View {
        VStack(spacing: 0) {
            Capsule().fill(Color("TextTertiary").opacity(0.5)).frame(width: 36, height: 5).padding(.top, 8)
            Spacer().frame(height: deviceTop + device.height + 4)
            Text(model.name).font(.system(size: 23, weight: .semibold)).foregroundStyle(Color("TextPrimary")).lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 7) {
                Circle().fill(model.online ? Theme.statusSuccess : Color("TextTertiary")).frame(width: 7, height: 7)
                Text([model.detail, model.status].filter { !$0.isEmpty }.joined(separator: " · ")).lineLimit(1)
            }
            .font(.system(size: 15)).foregroundStyle(Color("TextSecondary")).padding(.top, 3)
            VStack(spacing: 0) {
                ForEach(rows) { row in
                    Button { Haptics.light(); onAction(row.action) } label: {
                        HStack(spacing: 12) {
                            Image(systemName: row.icon).font(.system(size: 17)).frame(width: 24)
                            Text(row.title).font(.system(size: 16, weight: .medium))
                            Spacer()
                            Text(row.note).font(.system(size: 14)).foregroundStyle(Color("TextSecondary"))
                            Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold)).foregroundStyle(Color("TextTertiary"))
                        }
                        .foregroundStyle(Color("TextPrimary")).padding(.horizontal, 14).frame(height: 50).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).disabled(showsScreen)
                    if row.id != rows.last?.id { Divider().padding(.leading, 50) }
                }
            }
            .background(RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color("BgPrimary")))
            .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(Color("BorderSubtle"), lineWidth: 1))
            .padding(.horizontal, 16).padding(.top, 20)
        }
        .overlay(alignment: .topTrailing) {
            Button(action: close) {
                Image(systemName: "xmark").font(.system(size: 14, weight: .semibold)).foregroundStyle(Color("TextPrimary"))
                    .frame(width: 38, height: 38).glassSurface(cornerRadius: 19, interactive: true).frame(width: 44, height: 44)
            }
            .buttonStyle(.plain).padding(12).accessibilityLabel("Close")
        }
    }

    /// The display's picture on its way to filling the phone, and back.
    private func leaving(home: CGRect, art: CGPoint, full: CGSize) -> some View {
        let s = model.art.frames(in: device).screen ?? CGRect(x: device.width / 2 - 30, y: device.height / 2, width: 60, height: 38)
        let start = s.offsetBy(dx: home.minX + art.x, dy: home.minY + art.y)
        // Reduce Motion: it fades in at full size instead of growing out of the display.
        let r = filled || reduceMotion ? CGRect(origin: .zero, size: full) : start
        return ComputerGlass(picture: model.picture)
            .frame(width: r.width, height: r.height)
            .clipShape(RoundedRectangle(cornerRadius: filled ? 0 : 3, style: .continuous))
            .offset(x: r.minX, y: r.minY)
            .opacity(reduceMotion && !filled ? 0 : 1)
            .allowsHitTesting(false).accessibilityHidden(true)
    }

    private func fill() {
        withAnimation(reduceMotion ? .easeOut(duration: 0.15) : .spring(response: 0.4, dampingFraction: 0.9)) { filled = true } completion: {
            if showsScreen { onFilled() }
        }
    }

    private func close() {
        guard !closing, !showsScreen else { return }
        closing = true
        withAnimation(spring) { open = false; drag = 0 } completion: { onClosed() }
    }
}

#if DEBUG
/// Simulator only: `-computers-gallery` shows Computers with made-up machines, no account and no Mac.
/// Add `-computers-gallery-open <id>` (opens that card), `-computers-gallery-flow` (then its screen),
/// `-computers-gallery-screen` (only the screen), `-computers-gallery-direct` (its line says so),
/// `-computers-gallery-network` (the settings page with the private network) or `-computers-gallery-dark`.
@MainActor enum ComputersGallery {
    static let isOn = launchArgumentEnabled("computers-gallery")
    private static var window: UIWindow?
    static var openId: String? {
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-computers-gallery-open"), i + 1 < a.count else { return nil }
        return a[i + 1]
    }

    static func installIfRequested() {
        guard isOn else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
            guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
            for (i, row) in rows.enumerated() where row.status != "offline" && i != 5 {
                ComputerPictures.shared[row.id] = desktop(hue: Double([0, 325, 20, 300, 340, 345, 60][i]))
            }
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            w.overrideUserInterfaceStyle = launchArgumentEnabled("computers-gallery-dark") ? .dark : .light
            w.rootViewController = UIHostingController(rootView: launchArgumentEnabled("computers-gallery-network")
                ? AnyView(NavigationStack { AllternitMobileSettingsPage() }) : launchArgumentEnabled("computers-gallery-screen")
                ? AnyView(ACIComputerDesktopCover(computer: record(rows[0].id), backTitle: "Computers")) : AnyView(ACIComputersPane().environmentObject(AppModeStore()).environmentObject(AgentModeStore()).environmentObject(AuthManager.shared)))
            w.makeKeyAndVisible()
            window = w
            if launchArgumentEnabled("computers-gallery-landscape") {
                scene.requestGeometryUpdate(.iOS(interfaceOrientations: .landscapeRight)) { print("[gallery] \($0)") }
            }
        }
    }

    static let rows: [ACIComputersClient.ConsoleComputer] = {
        let list: [(String, String, String, String, String?, String)] = [
            ("mbp", "MacBook Pro", "paired", "macos", "MacBook Pro", "online"), ("studio", "Studio Mac", "paired", "macos", "Mac13,1", "online"),
            ("imac", "Office iMac by the front window", "paired", "macos", "iMac", "online"), ("mini", "Mac mini", "paired", "macos", "Mac mini", "online"),
            ("pc", "Front desk PC", "paired", "windows", nil, "asleep"), ("cloud", "Cloud computer 1", "cloud", "linux", nil, "running"),
            ("box", "zgx1", "paired", "linux", "HP ZGX Nano", "online")]
        return list.compactMap { id, name, kind, os, model, status in
            var j: [String: Any] = ["id": id, "kind": kind, "group": "All", "name": name, "provider": "allternit", "os": os == "macos" ? "macOS 27" : os.capitalized,
                                    "osFamily": os, "reach": "direct", "status": status]
            if let model { j["hardwareModel"] = model }
            return (try? JSONSerialization.data(withJSONObject: j)).flatMap { try? JSONDecoder().decode(ACIComputersClient.ConsoleComputer.self, from: $0) }
        }
    }()

    static func record(_ id: String) -> ComputerRecord {
        let name = rows.first { $0.id == id }?.name ?? "Computer"
        let data = Data(#"{"id":"\#(id)","kind":"gallery","provider":"gallery","status":"running","name":"\#(name)"}"#.utf8)
        return try! JSONDecoder().decode(ComputerRecord.self, from: data)
    }

    static func desktop(hue: Double) -> UIImage? {
        let r = ImageRenderer(content: Desk(hue: hue).frame(width: 1440, height: 900))
        r.scale = 1.5
        return r.uiImage
    }

    private struct Desk: View {
        let hue: Double
        var body: some View {
            ZStack(alignment: .top) {
                LinearGradient(colors: [Color(hex: "#4b49b8"), Color(hex: "#8a83f0"), Color(hex: "#ffb48a"), Color(hex: "#ff6b6b"), Color(hex: "#0b4ea2")],
                               startPoint: .topLeading, endPoint: .bottomTrailing).hueRotation(.degrees(hue))
                HStack(spacing: 26) { Text("Finder").bold(); Text("File"); Text("Edit"); Text("View"); Spacer(); Text("9:41") }
                    .font(.system(size: 18)).padding(.horizontal, 24).frame(height: 36).background(.white.opacity(0.36))
                HStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 22) {
                        HStack(spacing: 9) { ForEach(["#ff6059", "#ffbc34", "#28c940"], id: \.self) { Circle().fill(Color(hex: $0)).frame(width: 16) } }
                        ForEach(["Recents", "Desktop", "Documents", "Downloads", "Shared"], id: \.self) { Text($0) }
                        Spacer()
                    }
                    .padding(24).frame(width: 220, alignment: .leading).background(Color(hex: "#ebecf4"))
                    VStack(alignment: .leading, spacing: 40) {
                        Text("Documents").font(.system(size: 23, weight: .bold))
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 4), spacing: 40) {
                            ForEach(["Projects", "Design", "Media", "Reports", "Archive", "Drafts", "Research", "Templates"], id: \.self) { n in
                                VStack(spacing: 12) { RoundedRectangle(cornerRadius: 9).fill(Color(hex: "#55bdff")).frame(width: 98, height: 70); Text(n) }
                            }
                        }
                        Spacer()
                    }
                    .padding(28).background(.white)
                }
                .font(.system(size: 19)).frame(width: 980, height: 590).clipShape(RoundedRectangle(cornerRadius: 22)).padding(.top, 120)
                HStack(spacing: 14) {
                    ForEach(["#3b99fc", "#f2f2f7", "#34c759", "#ff9f0a", "#8e5cf7", "#ff453a", "#1c1c1e", "#5ac8fa"], id: \.self) { RoundedRectangle(cornerRadius: 15).fill(Color(hex: $0)).frame(width: 58, height: 58) }
                }
                .padding(12).background(RoundedRectangle(cornerRadius: 26).fill(.white.opacity(0.4))).frame(maxHeight: .infinity, alignment: .bottom).padding(.bottom, 12)
            }
            .foregroundStyle(Color(hex: "#1d2024"))
        }
    }
}
#endif
