import ActivityKit
import Foundation

/// Shared between the app (`InterpretActivityManager` starts, updates and ends
/// it) and the `AllternitWidgets` extension (`InterpretLiveActivity` draws it).
/// One activity per live interpretation session.
struct InterpretActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        /// `listening | paused | speaking | ended`.
        var phase: String
        /// When the session started; drives the elapsed timer.
        var startedAt: Date
        /// A headset is the audio route.
        var headsetConnected: Bool

        var isPaused: Bool { phase == "paused" }
        var isEnded: Bool { phase == "ended" }

        var label: String {
            switch phase {
            case "listening": return "Listening"
            case "paused": return "Paused"
            case "speaking": return "Speaking"
            case "ended": return "Ended"
            default: return phase.capitalized
            }
        }

        var glyph: String {
            switch phase {
            case "paused": return "pause.fill"
            case "speaking": return "speaker.wave.2.fill"
            case "ended": return "checkmark"
            default: return "mic.fill"
            }
        }
    }

    /// Language codes of the pair, e.g. "en" and "so".
    var languageA: String
    var languageB: String

    var pairLabel: String { "\(languageA.uppercased()) \u{21C4} \(languageB.uppercased())" }
}
