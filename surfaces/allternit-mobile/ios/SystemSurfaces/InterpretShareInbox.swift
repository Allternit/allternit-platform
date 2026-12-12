import Foundation

/// Private one-item handoff, compiled into app and share extension. No upload
/// occurs in the extension. The receiving account must match the captured owner.
enum InterpretShareInbox {
  private static let ownerKey = "interpret.share.owner"
  private static var directory: URL? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.identifier)?
      .appendingPathComponent("InterpretInbox", isDirectory: true)
  }
  struct Manifest: Codable {
    let owner: String
    let name: String
    let createdAt: Date
  }
  static var boundOwner: String? { AppGroup.defaults?.string(forKey: ownerKey) }
  static func bind(_ owner: String?) {
    if boundOwner != owner { clear() }
    AppGroup.defaults?.set(owner, forKey: ownerKey)
  }
  static func clear() {
    if let directory { try? FileManager.default.removeItem(at: directory) }
    AppGroup.defaults?.removeObject(forKey: ownerKey)
  }
  static func save(_ source: URL, owner: String) throws {
    guard boundOwner == owner, let directory else {
      throw failure("Sign in to Allternit, then share again.")
    }
    let size = try source.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    guard size > 0, size <= 104_857_600 else { throw failure("Share a source under 100 MiB.") }
    try FileManager.default.createDirectory(
      at: directory, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.complete])
    // The manifest is the atomic commit point. Unique names prevent readers
    // from seeing partially replaced content during a second share.
    let name = UUID().uuidString + "." + source.pathExtension
    let copy = directory.appendingPathComponent(name)
    try FileManager.default.copyItem(at: source, to: copy)
    try FileManager.default.setAttributes(
      [.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
    guard boundOwner == owner else {
      try? FileManager.default.removeItem(at: copy)
      throw failure("The account changed. Share again.")
    }
    let data = try JSONEncoder().encode(Manifest(owner: owner, name: name, createdAt: Date()))
    try data.write(
      to: directory.appendingPathComponent("pending.json"),
      options: [.atomic, .completeFileProtection])
    for url in try FileManager.default.contentsOfDirectory(
      at: directory, includingPropertiesForKeys: nil)
    where url.lastPathComponent != name && url.lastPathComponent != "pending.json" {
      try? FileManager.default.removeItem(at: url)
    }
  }
  static func consume(owner: String?) throws -> URL? {
    guard let owner, boundOwner == owner, let directory else { return nil }
    let manifestURL = directory.appendingPathComponent("pending.json")
    guard FileManager.default.fileExists(atPath: manifestURL.path) else { return nil }
    let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: manifestURL))
    guard manifest.owner == owner,
      manifest.name == URL(fileURLWithPath: manifest.name).lastPathComponent,
      Date().timeIntervalSince(manifest.createdAt) < 86400
    else {
      clear()
      bind(owner)
      throw failure("The saved share expired or belongs to a different account. Share again.")
    }
    let source = directory.appendingPathComponent(manifest.name)
    let target = FileManager.default.temporaryDirectory.appendingPathComponent(
      "interpret-share-" + manifest.name)
    try FileManager.default.copyItem(at: source, to: target)
    try FileManager.default.setAttributes(
      [.protectionKey: FileProtectionType.complete], ofItemAtPath: target.path)
    try FileManager.default.removeItem(at: directory)
    return target
  }
  private static func failure(_ message: String) -> NSError {
    NSError(domain: "InterpretShare", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
  }
}
