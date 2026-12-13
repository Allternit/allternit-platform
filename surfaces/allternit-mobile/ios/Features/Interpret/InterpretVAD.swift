// Hands-free speech detector.
//
// Ported from Cicada's `HandsFreeDetector`
// (https://github.com/wquguru/cicada, Sources/Cicada/HandsFree.swift),
// licensed under the Apache License, Version 2.0
// (http://www.apache.org/licenses/LICENSE-2.0). Modified: renamed, added a
// frame helper that takes PCM samples. Same algorithm as the web port in
// allternit-ai `src/lib/interpret/vad.ts`.
import Foundation

struct InterpretVAD {
  struct Tuning: Equatable {
    var onset = 0.1
    var bridge = 0.15
    var hangover = 1.0
    var longest = 20.0
    var margin: Float = 4
    var lowest: Float = 0.004
    var hold: Float = 0.5
    static let standard = Tuning()
  }

  enum Event: Equatable { case none, began, ended(cut: Bool) }

  var tuning: Tuning
  private(set) var talking = false
  private(set) var length = 0.0
  private var voiced = 0.0
  private var gap = 0.0
  private var quiet = 0.0
  private var quietest: [Float] = []
  private var second: Float = .infinity
  private var elapsed = 0.0

  init(tuning: Tuning = .standard) { self.tuning = tuning }

  /// Estimated noise floor: the 20th percentile of the last ten one-second minimums.
  var floor: Float {
    quietest.count < 3 ? tuning.lowest / tuning.margin : quietest.sorted()[quietest.count / 5]
  }
  var line: Float { max(tuning.lowest, floor * tuning.margin) }
  var ready: Bool { quietest.count >= 3 }

  mutating func reset() {
    talking = false
    length = 0
    voiced = 0
    gap = 0
    quiet = 0
  }

  /// Feed one block of mono samples. Hook point for the capture loop's frames.
  mutating func feed(samples: [Float], sampleRate: Double) -> Event {
    guard !samples.isEmpty, sampleRate > 0 else { return .none }
    var sum: Float = 0
    for value in samples { sum += value * value }
    return feed(rms: (sum / Float(samples.count)).squareRoot(), seconds: Double(samples.count) / sampleRate)
  }

  mutating func feed(rms: Float, seconds: Double) -> Event {
    learn(rms, seconds)
    guard ready else { return .none }
    if !talking {
      if rms >= line {
        voiced += seconds
        gap = 0
      } else {
        gap += seconds
        if gap > tuning.bridge { voiced = 0 }
      }
      guard voiced >= tuning.onset else { return .none }
      talking = true
      length = voiced
      quiet = 0
      voiced = 0
      gap = 0
      return .began
    }
    length += seconds
    quiet = rms >= line * tuning.hold ? 0 : quiet + seconds
    if quiet >= tuning.hangover {
      reset()
      return .ended(cut: false)
    }
    if length >= tuning.longest {
      length = 0
      return .ended(cut: true)
    }
    return .none
  }

  private mutating func learn(_ rms: Float, _ seconds: Double) {
    second = min(second, rms)
    elapsed += seconds
    guard elapsed >= 1 - 1e-9 else { return }
    quietest.append(second)
    if quietest.count > 10 { quietest.removeFirst() }
    second = .infinity
    elapsed = 0
  }
}
