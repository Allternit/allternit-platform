import XCTest

@testable import Allternit

final class InterpretReplayCursorTests: XCTestCase {
  /// Regression: backend confirmation seq=900 used to suppress replay 41/42.
  /// Assert deliveries and recovery cursor, not implementation or mock calls.
  func testHighSequenceConfirmationDoesNotAcknowledgeUnseenReplay() {
    var cursor = InterpretReplayCursor(afterSeq: 40)
    cursor.beginConnection()
    XCTAssertEqual(cursor.accept(type: "session.updated", seq: 900), .confirmation)
    XCTAssertEqual(cursor.afterSeq, 40)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 41), .event)
    XCTAssertEqual(cursor.accept(type: "transcript.final", seq: 42), .event)
    XCTAssertEqual(cursor.afterSeq, 42)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 41), .ignored)
    XCTAssertEqual(cursor.accept(type: "speech.chunk", seq: 901), .event)
    XCTAssertEqual(cursor.afterSeq, 901)
    cursor.beginConnection()
    XCTAssertEqual(cursor.accept(type: "session.updated", seq: 1800), .confirmation)
    XCTAssertEqual(cursor.afterSeq, 901)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 902), .event)
    XCTAssertEqual(cursor.afterSeq, 902)
  }

  func testGapAndRepeatedConfirmationDoNotCreateDuplicateDelivery() {
    var cursor = InterpretReplayCursor(afterSeq: 12)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 13), .ignored)
    XCTAssertEqual(cursor.accept(type: "session.updated", seq: 100), .confirmation)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 16), .event)
    XCTAssertEqual(cursor.accept(type: "turn.updated", seq: 16), .ignored)
    XCTAssertEqual(cursor.accept(type: "session.updated", seq: 17), .event)
    XCTAssertEqual(cursor.accept(type: "session.updated", seq: 17), .ignored)
    XCTAssertEqual(cursor.afterSeq, 17)
  }
  func testTwoDeviceRecipientsHearPeerInTheirOwnSourceLanguage() {
    XCTAssertTrue(
      InterpretPlaybackPolicy.accepts(
        mode: "two_person", localTrack: "a", emittedTrack: "b", outputLanguage: .so,
        localSourceLanguage: .so))
    XCTAssertTrue(
      InterpretPlaybackPolicy.accepts(
        mode: "two_person", localTrack: "b", emittedTrack: "a", outputLanguage: .en,
        localSourceLanguage: .en))
    XCTAssertFalse(
      InterpretPlaybackPolicy.accepts(
        mode: "two_person", localTrack: "a", emittedTrack: "a", outputLanguage: .en,
        localSourceLanguage: .so))
    XCTAssertFalse(
      InterpretPlaybackPolicy.accepts(
        mode: "two_person", localTrack: "a", emittedTrack: "b", outputLanguage: .en,
        localSourceLanguage: .so))
    XCTAssertTrue(
      InterpretPlaybackPolicy.accepts(
        mode: "single", localTrack: "a", emittedTrack: "a", outputLanguage: .om,
        localSourceLanguage: .om))
  }

}
