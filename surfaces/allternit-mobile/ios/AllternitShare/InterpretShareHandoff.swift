import SwiftUI
import UniformTypeIdentifiers

/// Retains a single source inside the app group, bound to the signed-in person.
/// The user opens Allternit to review it; the extension performs no paid work.
@MainActor
final class InterpretShareHandoff: ObservableObject {
  @Published private(set) var busy = false
  @Published private(set) var message: String?
  @Published private(set) var saved = false
  private let providers: [NSItemProvider]
  private var task: Task<Void, Never>?
  private var progress: Progress?
  init(providers: [NSItemProvider]) { self.providers = providers }
  var available: Bool {
    providers.count == 1
      && providers[0].registeredTypeIdentifiers.contains { id in
        guard let type = UTType(id) else { return false }
        return type.conforms(to: .image) || type.conforms(to: .movie) || type.conforms(to: .pdf) || type.conforms(to: .plainText)
      }
  }
  func save() {
    guard !busy, available, AppGroupStore.signedIn, let owner = InterpretShareInbox.boundOwner
    else {
      message = "Open Allternit and sign in, then share one photo, screenshot, document or video."
      return
    }
    busy = true
    message = nil
    task = Task {
      do {
        let provider = providers[0]
        guard
          let id = provider.registeredTypeIdentifiers.first(where: {
            guard let type = UTType($0) else { return false }
            return type.conforms(to: .image) || type.conforms(to: .movie) || type.conforms(to: .pdf) || type.conforms(to: .plainText)
          })
        else { return }
        let type = UTType(id)
        let text = type?.conforms(to: .plainText) == true
        let cap = text ? 8000 : type?.conforms(to: .pdf) == true ? 20_971_520 : 104_857_600
        let copied: URL
        if text {
          copied = try await withCheckedThrowingContinuation { continuation in
            progress = provider.loadDataRepresentation(forTypeIdentifier: id) { data, error in
              do {
                if let error { throw error }
                guard let data, !data.isEmpty, data.count <= cap, String(data: data, encoding: .utf8) != nil else { throw URLError(.dataLengthExceedsMaximum) }
                let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".txt")
                try data.write(to: copy, options: [.atomic, .completeFileProtection])
                continuation.resume(returning: copy)
              } catch { continuation.resume(throwing: error) }
            }
          }
        } else {
          // The provider's temporary URL expires when this callback returns.
          copied = try await withCheckedThrowingContinuation { continuation in
            progress = provider.loadFileRepresentation(forTypeIdentifier: id) { url, error in
              do {
                if let error { throw error }
                guard let url else { throw URLError(.fileDoesNotExist) }
                let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
                guard size > 0, size <= cap else { throw URLError(.dataLengthExceedsMaximum) }
                let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).appendingPathExtension(url.pathExtension.isEmpty && type?.conforms(to: .pdf) == true ? "pdf" : url.pathExtension)
                try FileManager.default.copyItem(at: url, to: copy)
                try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
                continuation.resume(returning: copy)
              } catch { continuation.resume(throwing: error) }
            }
          }
        }
        defer { try? FileManager.default.removeItem(at: copied) }
        try Task.checkCancellation()
        guard InterpretShareInbox.boundOwner == owner else {
          throw URLError(.userAuthenticationRequired)
        }
        try InterpretShareInbox.save(copied, owner: owner)
        saved = true
        message =
          "Saved privately for translation. Open Allternit to review and attach it. Nothing has been uploaded."
      } catch is CancellationError {} catch { message = error.localizedDescription }
      busy = false
    }
  }
  func cancel() {
    progress?.cancel()
    task?.cancel()
    busy = false
  }
}
