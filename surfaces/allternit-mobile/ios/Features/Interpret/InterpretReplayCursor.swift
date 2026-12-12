import Foundation

/// Session confirmation is an ephemeral snapshot, not an acknowledgement of
/// durable history. Its envelope can be newer than every replay event.
struct InterpretReplayCursor: Sendable {
  enum Delivery: Equatable { case confirmation, event, ignored }
  private(set) var afterSeq: Int
  private var confirmed = false
  init(afterSeq: Int) { self.afterSeq = max(0, afterSeq) }
  mutating func beginConnection() { confirmed = false }
  mutating func accept(type: String, seq: Int) -> Delivery {
    guard seq >= 0 else { return .ignored }
    if !confirmed {
      guard type == "session.updated" else { return .ignored }
      confirmed = true
      return .confirmation
    }
    guard seq > afterSeq else { return .ignored }
    afterSeq = seq
    return .event
  }
}
