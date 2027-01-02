import SwiftUI
import UIKit

// -----------------------------------------------------------------------------
// The live computer on a phone (Eoj's picks 12-27: portrait T1, landscape A).
//
//   Portrait   the picture fills the phone and the whole screen is the trackpad.
//              Back · keys · Files float at the bottom, Fit / 2× / Fill above them.
//   Landscape  the whole desktop, with the full glass rail at the trailing edge.
//
// One finger moves the pointer the same distance on the glass at every zoom.
// The picture slides to keep the pointer in the middle part of the screen, and
// far enough that the Mac's Dock clears the keys and its menu bar the island.
// Tap = click at the pointer · two-finger tap or long press = right click ·
// two fingers = scroll · pinch = zoom.
// iPad and the setup preview keep `ComputerScreenCanvas`.
// -----------------------------------------------------------------------------

/// The trackpad arithmetic, apart from the view so it can be tested.
enum ComputerTrackpad {
    /// Points the pointer travels on the glass for one point of finger travel.
    static let speed: CGFloat = 1.5
    /// Share of the free area, at each edge, where the picture starts to slide.
    static let edge: CGFloat = 0.32

    static func moved(_ pointer: CGPoint, by finger: CGSize, map: ComputerViewportTransform) -> CGPoint {
        guard map.rect.width > 0 else { return pointer }
        let perPoint = map.framebuffer.width / map.rect.width * speed
        return CGPoint(x: min(map.framebuffer.width - 1, max(0, pointer.x + finger.width * perPoint)),
                       y: min(map.framebuffer.height - 1, max(0, pointer.y + finger.height * perPoint)))
    }

    /// Where a desktop pixel is on the glass.
    static func position(_ pointer: CGPoint, map: ComputerViewportTransform) -> CGPoint {
        guard map.framebuffer.width > 0, map.framebuffer.height > 0 else { return .zero }
        return CGPoint(x: map.rect.minX + pointer.x * map.rect.width / map.framebuffer.width,
                       y: map.rect.minY + pointer.y * map.rect.height / map.framebuffer.height)
    }

    /// The pan that brings the pointer back into the middle part. The caller's
    /// transform clamps it, so the picture never leaves a gap.
    static func follow(_ pointer: CGPoint, map: ComputerViewportTransform, viewport: CGSize, insets: EdgeInsets) -> CGSize {
        let p = position(pointer, map: map)
        let free = CGRect(x: 0, y: insets.top, width: viewport.width, height: max(1, viewport.height - insets.top - insets.bottom))
        let middle = free.insetBy(dx: free.width * edge, dy: free.height * edge)
        return CGSize(width: map.offset.width + max(0, middle.minX - p.x) - max(0, p.x - middle.maxX),
                      height: map.offset.height + max(0, middle.minY - p.y) - max(0, p.y - middle.maxY))
    }
}

struct ComputerPhoneScreen: View {
    /// What one finger does while driving.
    enum Finger: String, CaseIterable, Identifiable {
        case trackpad = "Move the pointer", hold = "Hold and drag", touch = "Touch the screen", view = "Move the view"
        var id: String { rawValue }
        var icon: String {
            switch self {
            case .trackpad: return "cursorarrow"
            case .hold: return "cursorarrow.and.square.on.square.dashed"
            case .touch: return "hand.tap"
            case .view: return "arrow.up.and.down.and.arrow.left.and.right"
            }
        }
    }

    @ObservedObject var session: BotDesktopSession
    let controls: ComputerScreenCanvas.Controls

    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @ReducedMotion private var reduceMotion
    @StateObject private var dictation = DictationController()
    @State private var viewport: CGSize = .zero
    @State private var zoom: CGFloat = 1
    @State private var pan: CGSize = .zero
    @State private var pointer: CGPoint?
    @State private var finger: Finger = .trackpad
    @State private var pressed: CGPoint?
    @State private var scrolled: CGSize = .zero
    @State private var ring = 0
    @State private var keyboard = false
    @State private var railOpen = true
    @State private var glow: UIImage?
    @State private var spoken = false

    private var landscape: Bool { verticalSizeClass == .compact }
    private var ready: Bool { session.state == .live && session.frame != nil && !session.blankScreenHelp }
    private var driving: Bool { session.allowsInput }
    /// The H.264 capture includes the pointer (sc_capture.swift, showsCursor); over RFB the phone draws its own.
    private var macDrawsPointer: Bool { session.transport == .video }
    /// The device's own margins (island, home bar), never the keyboard's.
    @State private var safe = EdgeInsets()
    /// Room the picture can slide into, so nothing on the desktop is stuck under our keys.
    private var insets: EdgeInsets {
        let line: CGFloat = session.connectionLine == nil ? 0 : 14
        return landscape ? EdgeInsets() : EdgeInsets(top: safe.top, leading: 0, bottom: line + (keyboard ? 70 : safe.bottom + 106), trailing: 0)
    }
    private var fill: CGFloat { ComputerViewportTransform.fillZoom(framebuffer: session.framebufferSize, viewport: viewport) }

    private func map(_ z: CGFloat? = nil, _ p: CGSize? = nil) -> ComputerViewportTransform {
        ComputerViewportTransform(framebuffer: session.framebufferSize, viewport: viewport,
                                  zoom: z ?? zoom, pan: p ?? pan, insets: insets)
    }

    var body: some View {
        GeometryReader { outer in
            canvas.onChange(of: outer.safeAreaInsets, initial: true) { _, now in
                // The keyboard shows up here as a tall bottom margin; keep the home bar's.
                safe = EdgeInsets(top: now.top, leading: now.leading, bottom: now.bottom > 60 ? safe.bottom : now.bottom, trailing: now.trailing)
                follow()
            }
        }
        .background(Color.black.ignoresSafeArea())
        .persistentSystemOverlays(.hidden)
        .defersSystemGestures(on: .bottom)
        .onChange(of: ready, initial: true) { _, now in
            guard now else { release(); keyboard = false; return }
            // A reconnect or a change of control keeps the view as it was.
            if pointer == nil { settle() }
            // Only the Mac's own pointer shows over H.264, so bring it to where a tap will land.
            if macDrawsPointer, driving, finger != .touch, let pointer {
                session.movePointer(x: Int(pointer.x), y: Int(pointer.y), buttonMask: 0)
            }
        }
        // The pointer is in desktop pixels, and another stream can have another size.
        .onChange(of: session.framebufferSize) { was, now in
            guard let at = pointer, was.width > 0, was.height > 0, now.width > 0, now.height > 0 else { return }
            pointer = CGPoint(x: at.x * now.width / was.width, y: at.y * now.height / was.height)
            follow()
        }
        .onChange(of: driving) { _, now in if !now { release(); keyboard = false; dictation.stop() } }
        .onChange(of: dictation.isRecording) { was, now in if was && !now { typeSpoken() } }
        .task(id: ready) { await refreshGlow() }
        .onDisappear { release(); dictation.stop() }
    }

    private var canvas: some View {
        GeometryReader { geometry in
            ZStack(alignment: .topLeading) {
                backdrop
                if let frame = session.frame {
                    let rect = map().rect
                    ComputerScreenPicture(session: session, frame: frame)
                        .frame(width: rect.width, height: rect.height)
                        .position(x: rect.midX, y: rect.midY)
                }
                if ready, driving, let pointer, finger != .touch { arrow(at: ComputerTrackpad.position(pointer, map: map())) }
                DesktopInteractionOverlay(
                    isKeyboardVisible: keyboard && driving,
                    onTap: { click($0, mask: 1) },
                    onRightClick: { click($0, mask: 4) },
                    onKeysym: { session.sendKey(keysym: $0, down: $1) },
                    onTouch: touch
                )
                .accessibilityLabel(driving ? "Trackpad for \(name)" : "\(name) screen")
                ComputerScreenStatus(session: session, dim: controls.placeholder == nil ? 0.85 : 0.5)
                chrome
            }
            .onChange(of: geometry.size, initial: true) { old, size in
                let turned = viewport == .zero || (old.width > old.height) != (size.width > size.height)
                viewport = size
                if turned { settle() } else { follow() }
            }
        }
        .ignoresSafeArea(.container)
    }

    private var name: String { controls.navigation?.name ?? "computer" }

    // MARK: Picture

    @ViewBuilder private var backdrop: some View {
        if let still = session.frame == nil ? controls.placeholder : nil {
            Image(uiImage: still).resizable().scaledToFill()
                .frame(width: viewport.width, height: viewport.height).clipped()
        } else if let glow {
            Image(uiImage: glow).resizable().interpolation(.high).scaledToFill()
                .frame(width: viewport.width, height: viewport.height).clipped()
                .blur(radius: 30, opaque: true)
                .overlay(Color.black.opacity(0.5))
        }
    }

    /// The colours around the picture: a 24-pixel copy of the frame, so it costs next to nothing.
    private func refreshGlow() async {
        while ready, !Task.isCancelled {
            if let frame = session.frame, let small = CGContext(
                data: nil, width: 24, height: 16, bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) {
                small.interpolationQuality = .medium
                small.draw(frame, in: CGRect(x: 0, y: 0, width: 24, height: 16))
                glow = small.makeImage().map(UIImage.init(cgImage:))
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private func arrow(at point: CGPoint) -> some View {
        ZStack(alignment: .topLeading) {
            Circle().stroke(.white, lineWidth: 2).frame(width: 34, height: 34).offset(x: -17, y: -17)
                .phaseAnimator([0, 1], trigger: ring) { view, phase in
                    view.scaleEffect(phase == 1 && !reduceMotion ? 1 : 0.3, anchor: .topLeading).opacity(phase == 1 ? 0.7 : 0)
                } animation: { _ in .easeOut(duration: 0.18) }
            if !macDrawsPointer {
                Image(systemName: "cursorarrow").font(.system(size: 19, weight: .semibold))
                    .foregroundStyle(.black).shadow(color: .white, radius: 0.6).shadow(color: .white, radius: 0.6)
                    .offset(x: -4, y: -2)
            }
        }
        .frame(width: 0, height: 0, alignment: .topLeading)
        .position(point)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    // MARK: Zoom

    /// Portrait opens filled, landscape opens with the whole desktop.
    private func settle() {
        guard ready, viewport != .zero else { return }
        if pointer == nil {
            pointer = CGPoint(x: session.framebufferSize.width / 2, y: session.framebufferSize.height / 2)
        }
        zoom = landscape ? 1 : fill
        pan = .zero
        follow()
    }

    private func setZoom(_ value: CGFloat) {
        Haptics.light()
        withAnimation(reduceMotion ? nil : .spring(response: 0.35, dampingFraction: 0.88)) {
            zoom = min(8, max(1, value))
            if zoom <= 1.02 { pan = .zero }
            follow()
        }
    }

    private func follow() {
        guard let pointer, viewport != .zero else { return }
        pan = map(nil, ComputerTrackpad.follow(pointer, map: map(), viewport: viewport, insets: insets)).offset
    }

    // MARK: Touch

    private func touch(_ event: DesktopTouch) {
        guard ready else { return }
        // Two fingers have no reliable end, so each of their steps counts by itself.
        switch event {
        case .began, .moved: session.touch(down: true)
        case .ended, .scrolled, .pinched: session.touch(down: false)
        }
        switch event {
        case .began(let point):
            guard driving else { return }
            if finger == .hold { press(at: pointer) }
            if finger == .touch { press(at: map().pixel(point)) }
        case .moved(let delta, let point):
            if !driving || finger == .view {
                pan = map(nil, CGSize(width: pan.width + delta.width, height: pan.height + delta.height)).offset
            } else if finger == .touch {
                guard pressed != nil, let pixel = map().pixel(point, clamp: true) else { return }
                pressed = pixel
                pointer = pixel
                session.movePointer(x: Int(pixel.x), y: Int(pixel.y), buttonMask: 1)
            } else if let from = pointer {
                let to = ComputerTrackpad.moved(from, by: delta, map: map())
                pointer = to
                if pressed != nil { pressed = to }
                session.movePointer(x: Int(to.x), y: Int(to.y), buttonMask: pressed == nil ? 0 : 1)
                follow()
            }
        case .ended:
            release()
        case .scrolled(let delta, let point):
            guard driving, let at = finger == .touch ? map().pixel(point) : pointer else { return }
            scrolled = CGSize(width: scrolled.width + delta.width, height: scrolled.height + delta.height)
            while abs(scrolled.height) >= 18 {
                session.tap(x: Int(at.x), y: Int(at.y), buttonMask: scrolled.height < 0 ? 16 : 8)
                scrolled.height += scrolled.height < 0 ? 18 : -18
            }
            while abs(scrolled.width) >= 18 {
                session.tap(x: Int(at.x), y: Int(at.y), buttonMask: scrolled.width < 0 ? 64 : 32)
                scrolled.width += scrolled.width < 0 ? 18 : -18
            }
        case .pinched(let factor, let point):
            let next = min(8, max(1, zoom * factor))
            let anchor = UnitPoint(x: point.x / max(1, viewport.width), y: point.y / max(1, viewport.height))
            pan = map(next, ComputerViewportTransform.anchoredPan(pan, viewport: viewport, anchor: anchor, ratio: next / zoom)).offset
            zoom = next
        }
    }

    private func press(at pixel: CGPoint?) {
        guard let pixel else { return }
        pressed = pixel
        pointer = pixel
        session.sendPointer(x: Int(pixel.x), y: Int(pixel.y), buttonMask: 1)
    }

    /// Always lets go of a held button, whatever ended the touch.
    private func release() {
        if let pressed { session.sendPointer(x: Int(pressed.x), y: Int(pressed.y), buttonMask: 0) }
        pressed = nil
        scrolled = .zero
        session.touch(down: false)
    }

    private func click(_ point: CGPoint, mask: UInt8) {
        guard ready, driving, let pixel = finger == .touch ? map().pixel(point) : pointer else { return }
        pointer = pixel
        ring += 1
        if mask == 4 { Haptics.medium() } else { Haptics.light() }
        session.tap(x: Int(pixel.x), y: Int(pixel.y), buttonMask: mask)
    }

    // MARK: Keys

    private func tapKey(_ keysym: UInt32) {
        Haptics.light()
        session.sendKey(keysym: keysym, down: true)
        session.sendKey(keysym: keysym, down: false)
    }

    private func toggleDictation() {
        if dictation.isRecording { Task { await dictation.finish() } } else { spoken = true; Task { await dictation.start() } }
    }

    /// Types what was said once dictation stops, only while this phone still has control.
    private func typeSpoken() {
        defer { spoken = false }
        guard spoken, driving, ready else { return }
        for scalar in dictation.transcript.unicodeScalars {
            guard let key = RFBKeysym.forScalar(scalar) else { continue }
            session.sendKey(keysym: key, down: true)
            session.sendKey(keysym: key, down: false)
        }
    }

    private var chrome: some View {
        Group {
            if landscape { rail } else { bottomKeys }
        }
        .overlay(alignment: .top) { notice }
        // The rail is too narrow for words, so sideways the line sits in the other corner.
        .overlay(alignment: .bottomLeading) {
            if landscape, session.connectionLine != nil {
                connectionLine.padding(.horizontal, 9).padding(.vertical, 4)
                    .modifier(ScreenGlass(radius: 11))
                    .padding(.leading, 26).padding(.bottom, 14)
            }
        }
        .overlay {
            if landscape && driving && ready {
                RoundedRectangle(cornerRadius: safe.leading > 0 ? 55 : 0, style: .continuous)
                    .strokeBorder(.white.opacity(0.55), lineWidth: 1.5).allowsHitTesting(false)
            }
        }
        .frame(width: viewport.width, height: viewport.height)
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    /// Only when there is something to say: a problem, someone else driving, or the words being dictated.
    @ViewBuilder private var notice: some View {
        let text = controls.notice ?? dictation.errorMessage
            ?? (dictation.isRecording ? (dictation.transcript.isEmpty ? "Listening…" : dictation.transcript) : nil)
            ?? (ready && !driving ? controls.holder.map { "\($0) has control" } ?? "Watching" : nil)
        if let text {
            Text(text).font(.footnote.weight(.medium)).lineLimit(3).multilineTextAlignment(.center)
                .padding(.horizontal, 14).padding(.vertical, 8)
                .modifier(ScreenGlass(radius: 18))
                .padding(.top, landscape ? 12 : safe.top + 6).padding(.horizontal, landscape ? 120 : 60)
                .allowsHitTesting(false)
        }
    }

    /// How the live picture gets here.
    @ViewBuilder private var connectionLine: some View {
        if let line = session.connectionLine {
            Text(line).font(.system(size: 11, weight: .medium)).lineLimit(1).fixedSize()
                .foregroundStyle(.white.opacity(0.85))
                .allowsHitTesting(false)
                .accessibilityIdentifier("screenConnectionLine")
        }
    }

    private var bottomKeys: some View {
        VStack(spacing: 10) {
            HStack { Spacer(); miniMap }.padding(.trailing, 16).padding(.top, safe.top + 6)
            Spacer(minLength: 0)
            if ready && !keyboard { zoomPill }
            HStack {
                ScreenKey(icon: "chevron.left", label: "Back to computers", size: 46) { controls.navigation?.back() }
                    .modifier(ScreenGlass(radius: 23))
                Spacer(minLength: 6)
                VStack(spacing: -2) {
                    HStack(spacing: 0) {
                        controlKey(42)
                        ScreenKey(icon: keyboard ? "keyboard.chevron.compact.down" : "keyboard", label: keyboard ? "Hide keyboard" : "Show keyboard", on: keyboard) { keyboard.toggle() }.disabled(!canType)
                        ScreenKey(icon: "return", label: "Return") { tapKey(RFBKeysym.return) }.disabled(!canType)
                        ScreenKey(icon: "mic", label: dictation.isRecording ? "Stop dictation" : "Dictate", on: dictation.isRecording, action: toggleDictation).disabled(!canType)
                        Menu {
                            fingerPicker
                            Button("Delete") { tapKey(RFBKeysym.backSpace) }
                            Button("Escape") { tapKey(RFBKeysym.escape) }
                            Button("Tab") { tapKey(RFBKeysym.tab) }
                        } label: { ScreenKeyFace(icon: "ellipsis", size: 42) }
                        .accessibilityLabel("More controls").disabled(!canType)
                    }
                    connectionLine.padding(.bottom, 4)
                }
                .padding(4).modifier(ScreenGlass(radius: 26))
                Spacer(minLength: 6)
                ScreenKey(icon: "folder", label: "Browse files, read only", size: 46) { controls.navigation?.files() }
                    .modifier(ScreenGlass(radius: 23))
            }
            .padding(.horizontal, 14)
            .padding(.bottom, keyboard ? 10 : max(16, safe.bottom - 4))
        }
    }

    private var canType: Bool { ready && driving }

    private func controlKey(_ size: CGFloat) -> some View {
        ScreenKey(icon: driving ? "hand.raised.fill" : "eye", label: driving ? "Release control" : "Take control", on: driving, size: size,
                  action: controls.toggleControl)
            .disabled(controls.busy || (!ready && !driving))
            .overlay { if controls.busy { ProgressView().controlSize(.small).tint(driving ? .black : .white).padding(5).background(.regularMaterial, in: Circle()) } }
            .accessibilityIdentifier("computerControlKey")
    }

    private var fingerPicker: some View {
        Picker("One finger", selection: Binding(get: { finger }, set: { release(); finger = $0 })) {
            ForEach(Finger.allCases) { Label($0.rawValue, systemImage: $0.icon).tag($0) }
        }
    }

    private var zoomPill: some View {
        HStack(spacing: 0) {
            ForEach([("Fit", CGFloat(1)), ("2×", 2), ("Fill", fill)], id: \.0) { title, value in
                let on = abs(zoom - value) < 0.02
                Button { setZoom(value) } label: {
                    Text(title).font(.system(size: 13, weight: .semibold)).foregroundStyle(on ? .black : .white)
                        .frame(minWidth: 44, minHeight: 30).background(Capsule().fill(on ? .white : .clear))
                        .contentShape(Rectangle().inset(by: -7))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(3).modifier(ScreenGlass(radius: 18))
    }

    @ViewBuilder private var miniMap: some View {
        if ready, let frame = session.frame, zoom > 1.15 {
            let rect = map().rect, k = 92 / max(1, rect.width)
            Image(decorative: frame, scale: 1).resizable().frame(width: 92, height: rect.height * k)
                .overlay(Color.black.opacity(0.3))
                .overlay(alignment: .topLeading) {
                    let x = max(0, -rect.minX), y = max(0, -rect.minY)
                    RoundedRectangle(cornerRadius: 4).strokeBorder(.white, lineWidth: 1.5)
                        .background(RoundedRectangle(cornerRadius: 4).fill(.white.opacity(0.2)))
                        .frame(width: (min(viewport.width, rect.maxX) - max(0, rect.minX)) * k,
                               height: (min(viewport.height, rect.maxY) - max(0, rect.minY)) * k)
                        .offset(x: x * k, y: y * k)
                }
                .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(.white.opacity(0.5), lineWidth: 1))
                .shadow(color: .black.opacity(0.35), radius: 9, y: 5)
                .allowsHitTesting(false).accessibilityHidden(true)
                .transition(.opacity)
        }
    }

    // MARK: Landscape rail (pick A)

    private var railMargin: CGFloat { max(10, safe.trailing - 26) }

    private var rail: some View {
        HStack {
            Spacer()
            ViewThatFits(in: .vertical) {
                railKeys(34)
                railKeys(29)
                ScrollView(.vertical, showsIndicators: false) { railKeys(34) }.frame(width: 44)
            }
            .modifier(ScreenGlass(radius: 24))
            // All of it leaves: its own width, its margin, and a little for the shadow.
            .offset(x: railOpen ? 0 : 44 + railMargin + 12)
            .accessibilityHidden(!railOpen)
            .padding(.trailing, railMargin)
            .padding(.vertical, 8)
        }
        .frame(maxHeight: .infinity)
        .overlay(alignment: .trailing) {
            if !railOpen {
                Button { slideRail(true) } label: {
                    Capsule().fill(.white.opacity(0.7)).frame(width: 4, height: 44).frame(width: 44, height: 120).contentShape(Rectangle())
                }
                .buttonStyle(.plain).accessibilityLabel("Show controls")
            }
        }
    }

    private func slideRail(_ open: Bool) {
        Haptics.light()
        withAnimation(reduceMotion ? nil : .spring(response: 0.32, dampingFraction: 0.86)) { railOpen = open }
    }

    private func railKeys(_ size: CGFloat) -> some View {
        VStack(spacing: 1) {
            Button { slideRail(false) } label: {
                Capsule().fill(.white.opacity(0.6)).frame(width: 18, height: 4).frame(width: 44, height: 16).contentShape(Rectangle())
            }
            .buttonStyle(.plain).accessibilityLabel("Hide controls")
            controlKey(size)
            ScreenKey(icon: "macbook.and.iphone", label: "Back to computers", size: size) { controls.navigation?.back() }
            Menu {
                fingerPicker
                Button("Fit") { setZoom(1) }
                Button("Fill") { setZoom(fill) }
            } label: { ScreenKeyFace(icon: finger.icon, size: size) }
            .accessibilityLabel("Pointer and zoom").disabled(!ready)
            rule
            ScreenKey(icon: "return", label: "Return", size: size) { tapKey(RFBKeysym.return) }.disabled(!canType)
            ScreenKey(icon: "delete.left", label: "Delete", size: size) { tapKey(RFBKeysym.backSpace) }.disabled(!canType)
            ScreenKey(icon: "space", label: "Space", size: size) { tapKey(0x20) }.disabled(!canType)
            rule
            ScreenKey(icon: "keyboard", label: keyboard ? "Hide keyboard" : "Show keyboard", on: keyboard, size: size) { keyboard.toggle() }.disabled(!canType)
            ScreenKey(icon: "mic", label: dictation.isRecording ? "Stop dictation" : "Dictate", on: dictation.isRecording, size: size, action: toggleDictation).disabled(!canType)
            ScreenKey(icon: "folder", label: "Browse files, read only", size: size) { controls.navigation?.files() }
        }
        .padding(.bottom, 5)
    }

    private var rule: some View { Rectangle().fill(.white.opacity(0.18)).frame(width: 22, height: 1).padding(.vertical, 2) }
}

private struct ScreenKeyFace: View {
    let icon: String
    var on = false
    var size: CGFloat = 42
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Image(systemName: icon)
            .font(.system(size: size * 0.42, weight: .medium))
            .foregroundStyle(on ? .black : .white)
            .frame(width: size, height: size)
            .background(Circle().fill(on ? .white : .clear))
            .opacity(enabled ? 1 : 0.4)
            // The drawn key can be smaller than a finger; the touch area is not.
            .frame(minWidth: 44)
            .contentShape(Rectangle())
    }
}

private struct ScreenKey: View {
    let icon: String
    let label: String
    var on = false
    var size: CGFloat = 42
    let action: () -> Void

    var body: some View {
        Button(action: action) { ScreenKeyFace(icon: icon, on: on, size: size) }
            .buttonStyle(ScreenKeyPress())
            .accessibilityLabel(label)
    }
}

private struct ScreenKeyPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.scaleEffect(configuration.isPressed ? PolishTokens.pressButton : 1)
            .animation(.easeOut(duration: 0.1), value: configuration.isPressed)
    }
}

/// Glass over someone's desktop. Plain glass turns white over a white window and the white
/// keys vanish, so it carries its own dark tint.
private struct ScreenGlass: ViewModifier {
    let radius: CGFloat
    func body(content: Content) -> some View {
        content
            .background(RoundedRectangle(cornerRadius: radius, style: .continuous).fill(.black.opacity(0.42)))
            .glassSurface(cornerRadius: radius)
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(.white.opacity(0.16), lineWidth: 0.5).allowsHitTesting(false))
    }
}
