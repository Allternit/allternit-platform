import Foundation

/// Reject malformed identifiers and enum/size violations before route building,
/// presentation, caching or playback. Media remains untrusted data.
enum InterpretWire {
  static func uuid(_ value: String) -> Bool { UUID(uuidString: value) != nil }
  static func require(_ condition: Bool) throws {
    if !condition { throw URLError(.cannotParseResponse) }
  }
  static func validate<T>(_ value: T) throws {
    if let session = value as? InterpretSession {
      try require(
        uuid(session.id) && session.revision >= 0 && session.lastSeq >= 0
          && ["open", "closed"].contains(session.state))
      try require(
        ["single", "two_person"].contains(session.mode)
          && session.tracks.count == (session.mode == "single" ? 1 : 2))
      try require(session.contextIds.count <= 20 && session.contextIds.allSatisfy(uuid))
      try require(Set(session.tracks.map(\.track)).count == session.tracks.count)
      for track in session.tracks {
        try require(["a", "b"].contains(track.track) && (track.epoch ?? -1) >= 0)
        if let id = track.participantId { try require(uuid(id)) }
      }
      if session.mode == "two_person", let a = session.tracks.first(where: { $0.track == "a" }),
        let b = session.tracks.first(where: { $0.track == "b" })
      {
        try require(a.sourceLanguage == b.targetLanguage && a.targetLanguage == b.sourceLanguage)
      }
    }
    if let context = value as? InterpretContext {
      try require(
        uuid(context.id) && uuid(context.source.fileId)
          && ["ready", "processing", "failed"].contains(context.state))
      try require(
        ["image", "video", "document", "text"].contains(context.source.kind)
          && ["image", "pages", "text", "sampled_frames", "frames_and_audio"].contains(context.coverage))
      if context.source.kind == "video" {
        let duration = context.source.durationMs ?? 0
        let frames = context.source.frames ?? []
        try require(duration > 0 && duration <= 120000 && !frames.isEmpty && frames.count <= 24)
        try require(Set(frames.map(\.atMs)).count == frames.count)
        try require(frames.allSatisfy { uuid($0.fileId) && $0.atMs >= 0 && $0.atMs < duration })
      }
    }
    if let turn = value as? InterpretTurn {
      try require(
        uuid(turn.id) && uuid(turn.sessionId) && ["a", "b"].contains(turn.track) && turn.epoch >= 0)
      try require(
        ["queued", "running", "completed", "failed", "interrupted", "outcome_unknown"].contains(
          turn.status))
      try require(["reserved", "pending", "settled", "released"].contains(turn.settlement))
      if let result = turn.result {
        try require(
          result.text.unicodeScalars.count <= 16000
            && result.sourceText.unicodeScalars.count <= 16000 && result.evidence.count <= 16)
        try require(
          ["none_reported", "uncertain", "needs_better_source"].contains(result.uncertainty))
        try require(
          ["pending", "ready", "unavailable", "interrupted"].contains(result.speech.state))
        if let resolved = result.resolvedOperation {
          try require(["read", "translate", "explain", "follow_up"].contains(resolved))
        }
        for evidence in result.evidence {
          try require(
            uuid(evidence.contextId) && (evidence.quote?.unicodeScalars.count ?? 0) <= 512)
        }
      }
    }
    if let page = value as? InterpretPage<InterpretTurn> {
      try require(page.items.count <= 50 && (page.nextCursor?.utf8.count ?? 0) <= 1024)
      for item in page.items { try validate(item) }
    }
    if let connection = value as? InterpretConnection {
      try require(
        uuid(connection.connectionId) && connection.epoch >= 0 && !connection.ticket.isEmpty
          && connection.ticket.utf8.count <= 1024)
    }
    if let invitation = value as? InterpretInvitation {
      try require(
        uuid(invitation.inviteId) && !invitation.secret.isEmpty
          && invitation.secret.utf8.count <= 512 && invitation.track == "b")
    }
    if let event = value as? InterpretEvent {
      if let session = event.body.session { try validate(session) }
      if let context = event.body.context { try validate(context) }
      if let turn = event.body.turn { try validate(turn) }
      try require((event.body.text?.unicodeScalars.count ?? 0) <= 8000)
    }
  }
}
