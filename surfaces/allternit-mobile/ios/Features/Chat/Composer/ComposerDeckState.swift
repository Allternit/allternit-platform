import CoreGraphics
import Foundation

/// Pure rules for the folded composer deck band (phone calm pass, contract
/// C1). Mirrors the web's `components/composer-deck/deck-open.ts`.

/// Upward travel (pt) on the composer that opens the folded band.
let deckSwipeDistance: CGFloat = 24

/// UserDefaults key for the person's choice (per device, Eoj 2026-11-18).
/// v2 (item 64): folds saved by earlier builds, often from a stray swipe
/// down, hid the deck at rest with no visible way back, so they reset once.
let deckFoldedDefaultsKey = "allternit.composer.deckFolded.v2"

/// The band is OPEN at rest. Only the "tools" tab (or a swipe) folds it, and
/// the choice persists. Focus, typing and armed modes never change it.
func deckOpen(folded: Bool) -> Bool {
    !folded
}

/// A vertical swipe's next `swipedOpen` (true = open): up by 24 pt or more opens,
/// down by 24 pt or more folds, anything shorter leaves it as it was.
func nextSwipedOpen(current: Bool, startY: CGFloat, endY: CGFloat) -> Bool {
    let dy = startY - endY
    if dy >= deckSwipeDistance { return true }
    if dy <= -deckSwipeDistance { return false }
    return current
}

/// Which registry mode the deck's Agent mode ▾ last picked, per surface.
/// Several registry kinds (Page, Design, App, Build) share one wire tile, so
/// the tile alone cannot say which row to check.
enum DeckModePick {
    private static func key(_ surface: AppMode) -> String { "allternit.composer.deckModeId.\(surface.rawValue)" }

    static func id(for surface: AppMode) -> String? {
        UserDefaults.standard.string(forKey: key(surface))
    }

    static func set(_ id: String?, for surface: AppMode) {
        UserDefaults.standard.set(id, forKey: key(surface))
    }
}
