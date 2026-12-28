// Reports where this app's icon sits on the macOS Dock.
//
// `DockSpot --bundle <App.app> [--interval-ms 250]` prints one JSON line each
// time something changes (see DockReading in src/main/dock-spot.ts).
// Coordinates are global points with a top-left origin. It never asks for
// Accessibility, and exits when its stdin closes (the parent is gone).

import AppKit
import ApplicationServices

func normalizedPath(_ url: URL) -> String {
    var path = url.resolvingSymlinksInPath().standardizedFileURL.path
    while path.count > 1 && path.hasSuffix("/") { path.removeLast() }
    return path
}

func argument(_ name: String) -> String? {
    let args = CommandLine.arguments
    guard let i = args.firstIndex(of: name), i + 1 < args.count else { return nil }
    return args[i + 1]
}

guard let bundleArgument = argument("--bundle") else {
    FileHandle.standardError.write("usage: DockSpot --bundle <App.app> [--interval-ms 250]\n".data(using: .utf8)!)
    exit(2)
}
let bundlePath = normalizedPath(
    bundleArgument.hasPrefix("file:")
        ? (URL(string: bundleArgument) ?? URL(fileURLWithPath: bundleArgument))
        : URL(fileURLWithPath: bundleArgument))
let interval = Double(max(50, argument("--interval-ms").flatMap { Int($0) } ?? 250)) / 1000

// MARK: - Accessibility reads

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func children(_ element: AXUIElement) -> [AXUIElement] {
    attribute(element, "AXChildren") as? [AXUIElement] ?? []
}

func frame(_ element: AXUIElement) -> CGRect? {
    guard let p = attribute(element, "AXPosition"), let s = attribute(element, "AXSize"),
          CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
    var origin = CGPoint.zero
    var size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &origin), AXValueGetValue(s as! AXValue, .cgSize, &size),
          size.width > 0, size.height > 0 else { return nil }
    return CGRect(origin: origin, size: size)
}

// Matched by URL only: minimized windows are Dock items too and can carry our name in their title.
func isOurs(_ item: AXUIElement) -> Bool {
    guard let url = attribute(item, "AXURL") as? URL else { return false }
    return normalizedPath(url) == bundlePath
}

var cached: (list: AXUIElement, item: AXUIElement)?
var ticksSinceScan = 0

func scan() -> (list: AXUIElement, item: AXUIElement)? {
    // Looked up every time: the Dock gets a new pid when it restarts.
    guard let dock = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock").first
    else { return nil }
    let app = AXUIElementCreateApplication(dock.processIdentifier)
    AXUIElementSetMessagingTimeout(app, 0.5)
    for list in children(app) {
        for item in children(list) where isOurs(item) { return (list, item) }
    }
    return nil
}

// MARK: - Reading

func displays() -> [CGRect] {
    var ids = [CGDirectDisplayID](repeating: 0, count: 16)
    var count: UInt32 = 0
    guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return [] }
    return ids.prefix(Int(count)).map { CGDisplayBounds($0) }  // already top-left global points
}

// The display whose Dock edge is closest to the icon. An auto-hidden Dock
// reports a frame just past that edge, so containment alone is not enough.
func screen(for icon: CGRect, edge: String) -> CGRect? {
    func distance(_ d: CGRect) -> CGFloat {
        let across: CGFloat = edge == "bottom"
            ? max(0, d.minX - icon.midX, icon.midX - d.maxX)
            : max(0, d.minY - icon.midY, icon.midY - d.maxY)
        let along: CGFloat
        switch edge {
        case "left": along = abs(icon.midX - d.minX)
        case "right": along = abs(d.maxX - icon.midX)
        default: along = abs(d.maxY - icon.midY)
        }
        return across * 1000 + along
    }
    return displays().min { distance($0) < distance($1) }
}

func edge(of list: AXUIElement, dock: CGRect) -> String {
    guard attribute(list, "AXOrientation") as? String == "AXVerticalOrientation" else { return "bottom" }
    let toLeft = displays().map { abs(dock.midX - $0.minX) }.min() ?? 0
    let toRight = displays().map { abs($0.maxX - dock.midX) }.min() ?? 0
    return toLeft <= toRight ? "left" : "right"
}

func json(_ r: CGRect) -> [String: Any] {
    ["x": Double(r.minX), "y": Double(r.minY), "width": Double(r.width), "height": Double(r.height)]
}

func reading() -> [String: Any] {
    guard AXIsProcessTrusted() else {
        cached = nil
        return ["v": 1, "trusted": false, "found": false]
    }
    let missing: [String: Any] = ["v": 1, "trusted": true, "found": false]

    ticksSinceScan += 1
    // A cached item that stopped being ours was removed, moved, or the Dock restarted.
    if let c = cached, !isOurs(c.item) || frame(c.item) == nil { cached = nil; ticksSinceScan = Int.max / 2 }
    // Not found: look again once a second. Found: a slow safety rescan.
    let every = Int(((cached == nil ? 1.0 : 10.0) / interval).rounded(.up))
    if ticksSinceScan >= every { cached = scan(); ticksSinceScan = 0 }

    guard let c = cached, let icon = frame(c.item) else { return missing }
    let dock = frame(c.list)
    let side = edge(of: c.list, dock: dock ?? icon)
    guard let display = screen(for: icon, edge: side) else { return missing }
    var out: [String: Any] = [
        "v": 1, "trusted": true, "found": true, "icon": json(icon), "edge": side,
        "hidden": !display.contains(CGPoint(x: icon.midX, y: icon.midY)), "screen": json(display),
    ]
    if let dock = dock { out["dock"] = json(dock) }
    return out
}

// MARK: - Loop

var last = Data()

func tick() {
    guard let line = try? JSONSerialization.data(withJSONObject: reading(), options: [.sortedKeys]),
          line != last else { return }
    last = line
    FileHandle.standardOutput.write(line + Data([0x0A]))
}

DispatchQueue.global().async {
    while !FileHandle.standardInput.availableData.isEmpty {}
    exit(0)
}

ticksSinceScan = Int.max / 2
tick()
Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { _ in tick() }
RunLoop.main.run()
