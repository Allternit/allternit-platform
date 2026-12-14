import Foundation

/// Dedicated hosted transport: never touches APIClient.shared, runtime routing,
/// EnvironmentStore, local speech packs or legacy BYOK defaults.
final class InterpretClient: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  let owner: String
  private let guest: InterpretGuestJoined?
  init(guest: InterpretGuestJoined) {
    self.guest = guest
    owner = ""
    mediaDirectory = nil
    super.init()
  }
  private let mediaDirectory: URL?
  private lazy var transport: URLSession = {
    let config = URLSessionConfiguration.ephemeral
    config.timeoutIntervalForRequest = 90
    config.timeoutIntervalForResource = 180
    config.urlCache = nil
    return URLSession(configuration: config, delegate: self, delegateQueue: nil)
  }()
  init(owner: String) {
    guest = nil
    self.owner = owner
    mediaDirectory = try? InterpretMedia.scratch()
    super.init()
  }
  func cancel() { transport.invalidateAndCancel() }
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) { completionHandler(nil) }

  private var base: URL {
    get throws {
      let configured = AppConfig.cloudAPIBaseURL
      guard configured.scheme == "https", configured.host == "api.allternit.com",
        ["", "/", "/api/v1", "/api/v1/"].contains(configured.path),
        configured.user == nil, configured.password == nil, configured.query == nil
      else {
        throw InterpretFailure.local(
          "provider-unconfigured", "Translation requires the hosted Allternit API.")
      }
      return configured.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")) == "api/v1"
        ? configured : configured.appendingPathComponent("api/v1")
    }
  }
  func checkOwner() async throws {
    try Task.checkCancellation()
    if let guest {
      guard InterpretWire.uuid(guest.sessionId), guest.track == "b", guest.guestToken.hasPrefix("igt_") else {
        throw URLError(.userAuthenticationRequired)
      }
      return
    }
    let matches = await MainActor.run {
      let auth = AuthManager.shared
      return auth.isClerkConfigured && auth.isSignedIn && auth.currentUserId == self.owner
    }
    guard matches else {
      throw InterpretFailure.local("unauthorized", "Sign in to your Allternit account.")
    }
  }
  private func request(_ path: String, method: String, body: Data?, key: String?, revision: Int?)
    async throws -> URLRequest
  {
    try await checkOwner()
    let token: String?
    if let guest {
      let root = "interpret/sessions/\(guest.sessionId)"
      guard (method == "GET" && path == root)
          || (method == "POST" && [root + "/connections", root + "/turns"].contains(path))
          || (method == "DELETE" && path.hasPrefix(root + "/participants/") && InterpretWire.uuid(String(path.dropFirst((root + "/participants/").count))))
      else { throw URLError(.noPermissionsToReadFile) }
      token = guest.guestToken
    } else {
      token = try await AuthManager.shared.getToken()
    }
    try await checkOwner()
    guard let token, !token.isEmpty else {
      throw InterpretFailure.local("unauthorized", "Sign in to Allternit.")
    }
    let split = path.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
    var parts = URLComponents(
      url: try base.appendingPathComponent(String(split[0])), resolvingAgainstBaseURL: false)
    if split.count == 2 { parts?.percentEncodedQuery = String(split[1]) }
    guard let url = parts?.url else { throw URLError(.badURL) }
    var req = URLRequest(url: url)
    req.httpMethod = method
    if let body, body.count > 65536 {
      throw InterpretFailure.local("invalid-request", "The request is too large.")
    }
    req.httpBody = body
    req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
    req.setValue("application/json", forHTTPHeaderField: "Content-Type")
    req.setValue("application/json", forHTTPHeaderField: "Accept")
    req.setValue("no-store", forHTTPHeaderField: "Cache-Control")
    if method == "POST" || method == "PUT" {
      req.setValue(key ?? UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
    }
    if let revision { req.setValue(String(revision), forHTTPHeaderField: "If-Match") }
    return req
  }
  private func bounded(_ request: URLRequest, limit: Int) async throws -> (Data, URLResponse) {
    let receipt = InterpretReceiptLimit(limit: Int64(limit))
    let (bytes, response) = try await transport.bytes(for: request, delegate: receipt)
    defer { bytes.task.cancel() }
    guard response.expectedContentLength <= Int64(limit) else {
      bytes.task.cancel()
      throw URLError(.dataLengthExceedsMaximum)
    }
    var data = Data()
    data.reserveCapacity(min(limit, 65536))
    for try await byte in bytes {
      guard data.count < limit else {
        bytes.task.cancel()
        throw URLError(.dataLengthExceedsMaximum)
      }
      data.append(byte)
    }
    return (data, response)
  }
  private func validate(_ response: URLResponse, data: Data) throws {
    guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
    guard (200...299).contains(http.statusCode) else {
      if let failure = try? JSONDecoder().decode(InterpretFailure.self, from: data) {
        throw failure
      }
      throw InterpretFailure.local(
        "http-\(http.statusCode)", "Translation is unavailable. Refresh to check service status.")
    }
  }
  func call<T: Decodable>(
    _ path: String, method: String = "GET", body: Data? = nil,
    key: String? = nil, revision: Int? = nil
  ) async throws -> T {
    let req = try await request(path, method: method, body: body, key: key, revision: revision)
    let (data, response) = try await bounded(req, limit: 4 * 1_048_576)
    try await checkOwner()
    try validate(response, data: data)
    guard data.count <= 4 * 1_048_576 else { throw URLError(.dataLengthExceedsMaximum) }
    let value = try JSONDecoder().decode(T.self, from: data)
    try InterpretWire.validate(value)
    return value
  }
  func post<T: Decodable, B: Encodable>(
    _ path: String, _ body: B, key: String, revision: Int? = nil
  ) async throws -> T {
    try await call(
      path, method: "POST", body: JSONEncoder().encode(body), key: key, revision: revision)
  }
  enum UploadPurpose: Sendable {
    case original
    case capture(sessionID: String)
    case derivative(sessionID: String)
  }
  /// Temporary purpose applies ONLY to authenticated admission. Originals keep
  /// independent Files ownership; neither PUT nor completion inherits headers.
  func upload(_ file: URL, mime: String, maxBytes: Int, purpose: UploadPurpose = .original)
    async throws -> String
  {
    try await checkOwner()
    let size = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    guard size > 0, size <= maxBytes else {
      throw InterpretFailure.local("media-too-large", "Choose a smaller source.")
    }
    struct Meta: Encodable {
      let name: String
      let contentType: String
      let bytes: Int
    }
    struct Started: Decodable {
      let fileId: String
      let putUrl: String
    }
    let meta = Meta(name: file.lastPathComponent, contentType: mime, bytes: size)
    var admission = try await request(
      "files/uploads", method: "POST", body: JSONEncoder().encode(meta), key: UUID().uuidString,
      revision: nil)
    let binding: (sessionID: String, role: String)?
    switch purpose {
    case .original: binding = nil
    case .capture(let sessionID): binding = (sessionID, "capture")
    case .derivative(let sessionID): binding = (sessionID, "derivative")
    }
    if let binding {
      guard InterpretWire.uuid(binding.sessionID) else {
        throw InterpretFailure.local(
          "invalid-request", "Temporary media requires a valid translation conversation.")
      }
      admission.setValue(binding.sessionID, forHTTPHeaderField: "X-Allternit-Interpret-Session")
      admission.setValue(binding.role, forHTTPHeaderField: "X-Allternit-Interpret-Role")
    }
    let (admitted, admissionResponse) = try await bounded(admission, limit: 65536)
    try await checkOwner()
    try validate(admissionResponse, data: admitted)
    let started = try JSONDecoder().decode(Started.self, from: admitted)
    guard UUID(uuidString: started.fileId) != nil,
      let url = URL(string: started.putUrl), url.scheme == "https", url.user == nil,
      url.password == nil
    else {
      throw InterpretFailure.local("provider-protocol-error", "The upload address is invalid.")
    }
    var put = URLRequest(url: url)
    put.httpMethod = "PUT"
    put.setValue(mime, forHTTPHeaderField: "Content-Type")
    put.httpBodyStream = InputStream(url: file)
    put.setValue(String(size), forHTTPHeaderField: "Content-Length")
    let (data, response) = try await bounded(put, limit: 65536)
    try await checkOwner()
    try validate(response, data: data)
    let req = try await request(
      "files/\(started.fileId)/complete", method: "POST",
      body: JSONEncoder().encode(meta), key: UUID().uuidString, revision: nil)
    let (completed, completeResponse) = try await bounded(req, limit: 65536)
    try await checkOwner()
    try validate(completeResponse, data: completed)
    return started.fileId
  }
  func content(session: String, context: InterpretContext) async throws -> URL {
    guard UUID(uuidString: session) != nil, UUID(uuidString: context.id) != nil else {
      throw URLError(.badURL)
    }
    var req = try await request(
      "interpret/sessions/\(session)/contexts/\(context.id)/content", method: "GET", body: nil,
      key: nil, revision: nil)
    guard let sourceURL = req.url,
      var parts = URLComponents(url: sourceURL, resolvingAgainstBaseURL: false)
    else { throw URLError(.badURL) }
    parts.queryItems = [URLQueryItem(name: "part", value: "source")]
    req.url = parts.url
    let (temp, response) = try await transport.download(
      for: req, delegate: InterpretDownloadLimit(limit: 104_857_600))
    defer { try? FileManager.default.removeItem(at: temp) }
    try await checkOwner()
    try validate(response, data: Data())
    let mime = response.mimeType ?? ""
    let types = [
      "image/jpeg": "jpg", "image/png": "png", "image/webp": "webp", "video/mp4": "mp4",
      "video/webm": "webm", "application/pdf": "pdf", "text/plain": "txt",
    ]
    guard let ext = types[mime],
      (try temp.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? Int.max) <= 104_857_600
    else {
      throw InterpretFailure.local(
        "media-invalid", "The saved source has an unsupported type or size.")
    }
    guard let mediaDirectory else { throw URLError(.cannotCreateFile) }
    let copy = mediaDirectory.appendingPathComponent(UUID().uuidString + "." + ext)
    try FileManager.default.copyItem(at: temp, to: copy)
    try FileManager.default.setAttributes(
      [.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
    return copy
  }
  func delete(_ path: String) async throws {
    let req = try await request(path, method: "DELETE", body: nil, key: nil, revision: nil)
    let (data, response) = try await bounded(req, limit: 65536)
    try await checkOwner()
    try validate(response, data: data)
  }
  func audio(session: String, turn: String) async throws -> (URL, String) {
    let req = try await request(
      "interpret/sessions/\(session)/turns/\(turn)/audio", method: "GET", body: nil, key: nil,
      revision: nil)
    let (temp, response) = try await transport.download(
      for: req, delegate: InterpretDownloadLimit(limit: 16 * 1_048_576))
    defer { try? FileManager.default.removeItem(at: temp) }
    try await checkOwner()
    try validate(response, data: Data())
    let mime = response.mimeType ?? ""
    guard ["audio/mpeg", "audio/wav", "audio/x-wav"].contains(mime),
      (try temp.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? Int.max) <= 16 * 1_048_576
    else {
      throw InterpretFailure.local(
        "provider-protocol-error", "Speech audio has an unsupported format or size.")
    }
    guard let mediaDirectory else { throw URLError(.cannotCreateFile) }
    let copy = mediaDirectory.appendingPathComponent(
      UUID().uuidString + (mime == "audio/mpeg" ? ".mp3" : ".wav"))
    try FileManager.default.copyItem(at: temp, to: copy)
    try FileManager.default.setAttributes(
      [.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
    return (copy, mime)
  }
}

extension InterpretClient {
  func createGuestInvite(session: String, key: String = UUID().uuidString) async throws
    -> InterpretGuestInvite
  {
    guard InterpretWire.uuid(session) else { throw URLError(.badURL) }
    return try await call(
      "interpret/sessions/\(session)/guest-invites", method: "POST", body: Data("{}".utf8),
      key: key)
  }
  /// Public, no Authorization header and no signed-in owner: a guest has no account.
  /// Static so it cannot reach owner-bound state; uses its own ephemeral session.
  static func joinAsGuest(_ join: InterpretGuestJoin) async throws -> InterpretGuestJoined {
    let client = InterpretClient(owner: "")
    defer { client.cancel() }
    let url = try client.base.appendingPathComponent("interpret/guest/join")
    var req = URLRequest(url: url)
    req.httpMethod = "POST"
    req.httpBody = try JSONEncoder().encode(join)
    req.setValue("application/json", forHTTPHeaderField: "Content-Type")
    req.setValue("application/json", forHTTPHeaderField: "Accept")
    req.setValue("no-store", forHTTPHeaderField: "Cache-Control")
    let (data, response) = try await client.bounded(req, limit: 65536)
    try client.validate(response, data: data)
    return try JSONDecoder().decode(InterpretGuestJoined.self, from: data)
  }
  func revokeGuest(session: String, guest: String) async throws {
    guard InterpretWire.uuid(session), InterpretWire.uuid(guest) else { throw URLError(.badURL) }
    try await delete("interpret/sessions/\(session)/guests/\(guest)")
  }
  func getProfile() async throws -> InterpretProfile { try await call("interpret/profile") }
  func putProfile(_ profile: InterpretProfile, key: String = UUID().uuidString) async throws
    -> InterpretProfile
  {
    try await call(
      "interpret/profile", method: "PUT", body: JSONEncoder().encode(profile), key: key)
  }
  func getSetupStatus(org: String) async throws -> InterpretSetupStatus {
    try await call("orgs/\(Self.pathSegment(org))/interpret/setup-status")
  }
  func inviteStaff(org: String, _ invite: InterpretStaffInviteRequest, key: String = UUID().uuidString)
    async throws
  {
    let req = try await request(
      "orgs/\(Self.pathSegment(org))/interpret/staff-invites", method: "POST",
      body: JSONEncoder().encode(invite), key: key, revision: nil)
    let (data, response) = try await bounded(req, limit: 65536)
    try await checkOwner()
    try validate(response, data: data)  // body, if any, is ignored
  }
  private static func pathSegment(_ value: String) -> String {
    value.addingPercentEncoding(
      withAllowedCharacters: CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_"))
      ?? ""
  }
}

extension InterpretClient {
  func socket(_ connection: InterpretConnection, session: String) throws -> URLSessionWebSocketTask
  {
    guard let url = URL(string: connection.wsUrl), url.scheme == "wss",
      url.host == "api.allternit.com",
      url.user == nil, url.password == nil, url.query == nil,
      url.path == "/api/v1/interpret/sessions/\(session)/stream"
    else {
      throw InterpretFailure.local(
        "provider-protocol-error", "The live connection address is invalid.")
    }
    let socket = transport.webSocketTask(with: url)
    socket.maximumMessageSize = 131072
    return socket
  }
}

/// Cancels receipt at the task boundary as well as the bounded byte consumer.
private final class InterpretReceiptLimit: NSObject, URLSessionDataDelegate, @unchecked Sendable {
  let limit: Int64
  private let lock = NSLock()
  private var active: URLSessionTask?
  init(limit: Int64) { self.limit = limit }
  func cancel() { lock.withLock { active }?.cancel() }
  func urlSession(
    _ session: URLSession, task: URLSessionTask, didFinishCollecting metrics: URLSessionTaskMetrics
  ) {}
  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse
  ) async -> URLSession.ResponseDisposition {
    lock.withLock { active = dataTask }
    return response.expectedContentLength > limit ? .cancel : .allow
  }
  func urlSession(
    _ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64,
    totalBytesSent: Int64, totalBytesExpectedToSend: Int64
  ) {
    if task.countOfBytesReceived > limit { task.cancel() }
  }
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) { completionHandler(nil) }
}
private final class InterpretDownloadLimit: NSObject, URLSessionDownloadDelegate,
  @unchecked Sendable
{
  let limit: Int64
  init(limit: Int64) { self.limit = limit }
  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
    totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64
  ) {
    if totalBytesWritten > limit || totalBytesExpectedToWrite > limit { downloadTask.cancel() }
  }
  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask,
    didFinishDownloadingTo location: URL
  ) {}
  func urlSession(
    _ session: URLSession, task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) { completionHandler(nil) }
}
