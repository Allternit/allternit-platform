import Foundation
import UIKit

/// One chat message replayed to a person model (contract §9.3 D8: the whole
/// history goes every turn; there is no session on a computer).
/// `images` are already-prepared JPEGs (see `PersonPhoto`). With none, the
/// wire `content` is the plain string; with some, it is the OpenAI chat
/// content array: a text part, then one `image_url` data-URL part each.
struct PersonChatMessage: Equatable, Sendable, Encodable {
    let role: String
    let content: String
    var images: [Data] = []

    private enum CodingKeys: String, CodingKey { case role, content }
    private struct TextPart: Encodable { let type = "text"; let text: String }
    private struct ImagePart: Encodable {
        struct URLBox: Encodable { let url: String }
        let type = "image_url"
        let image_url: URLBox
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(role, forKey: .role)
        if images.isEmpty { try c.encode(content, forKey: .content); return }
        var parts = c.nestedUnkeyedContainer(forKey: .content)
        if !content.isEmpty { try parts.encode(TextPart(text: content)) }
        for image in images {
            try parts.encode(ImagePart(image_url: .init(url: "data:image/jpeg;base64," + image.base64EncodedString())))
        }
    }
}

/// Photos sent to a model with no computer connected: downscaled so each
/// stays well under ~1.5 MB on the wire (long edge 1568 px, JPEG 0.8).
enum PersonPhoto {
    static let maxCount = 4
    static let longEdge: CGFloat = 1568
    static let maxBytes = 1_500_000

    /// nil when the data is not a readable image.
    static func prepare(_ data: Data) -> Data? {
        guard let image = UIImage(data: data) else { return nil }
        let size = image.size
        let longest = max(size.width, size.height)
        guard longest > 0 else { return nil }
        let scale = min(1, longEdge / longest)
        let target = CGSize(width: (size.width * scale).rounded(), height: (size.height * scale).rounded())
        let format = UIGraphicsImageRendererFormat.default()
        format.scale = 1
        format.opaque = true
        let resized = UIGraphicsImageRenderer(size: target, format: format).image { _ in
            UIColor.white.setFill()
            UIRectFill(CGRect(origin: .zero, size: target))
            image.draw(in: CGRect(origin: .zero, size: target))
        }
        var quality: CGFloat = 0.8
        var out = resized.jpegData(compressionQuality: quality)
        while let d = out, d.count > maxBytes, quality > 0.3 {
            quality -= 0.15
            out = resized.jpegData(compressionQuality: quality)
        }
        return out
    }

    /// True when `model`'s route can carry image parts: cloud-api chat completions
    /// (plan, Copilot, Allternit Cloud) and the ChatGPT plan's Responses call.
    /// On-device and other-device models read text only.
    static func canCarry(model: String) -> Bool {
        !OnDeviceModelId.isOnDevice(model) && !OtherDeviceModelId.isOtherDevice(model)
    }

    /// Server/vendor wording that says the model cannot read images.
    static func isNoVision(code: String, message: String?) -> Bool {
        if code == "no_vision" || code == "image_not_supported" || code == "unsupported_content_type" { return true }
        let m = (message ?? "").lowercased()
        return (m.contains("image") || m.contains("vision") || m.contains("multimodal"))
            && (m.contains("not support") || m.contains("unsupported") || m.contains("does not accept") || m.contains("cannot") || m.contains("can't") || m.contains("text only") || m.contains("text-only"))
    }
}

/// A person-model turn the server or OpenAI refused. Shown inline under the
/// reply in plain words, never as raw JSON.
struct PersonChatRefusal: Error, Equatable, Sendable {
    let code: String
    let message: String?
    let vendor: String

    /// Contract §9.3 / §9.2 codes, plus the on-device ChatGPT ones.
    var plainText: String {
        switch code {
        case "credits_required": return "Allternit Cloud models need credits."
        case "credits_exhausted": return "Your Allternit Cloud credits are used up."
        case "plan_person_only": return "Your \(vendor) plan only answers messages you send yourself in chat."
        case "plan_rate": return "You've sent a lot of messages to your \(vendor) plan in the last few minutes. Wait a little and send again."
        case "plan_turn_in_flight": return "Your \(vendor) plan is still answering another message. Wait for it to finish."
        case "plan_not_connected": return "Your \(vendor) plan isn't connected. Connect it in Settings › Connections."
        case "plan_no_tools": return "Your \(vendor) plan answers chat only, without tools."
        case "runner_busy": return "Busy. Try again"
        case "could_not_start": return "Could not start. Try again"
        case "login_expired": return "Your \(vendor) sign-in expired. Sign in again in Settings › Connections."
        case "vendor_limited": return "\(vendor) didn't accept this message: your \(vendor) plan isn't active or its limit is used up. Check your \(vendor) subscription, or pick another brain."
        case "usage_limit": return "ChatGPT limit reached. It resets on OpenAI's schedule. Try again later, or pick another model."
        case "no_vision": return "This model can't read photos. Pick another brain."
        case "files_need_computer": return "Photos work without a computer. Other files need one: connect a computer in + › Computer, then attach the file again."
        case "too_many_photos": return "Up to \(PersonPhoto.maxCount) photos per message. Remove some and send again."
        case "photo_unreadable": return "That photo couldn't be read. Try another one."
        case "text_only": return "Your \(vendor) plan takes text only. Remove the attachment and send again."
        case "signed_out_allternit": return "Sign in to Allternit on this phone to use your \(vendor) plan."
        // Claude organization refusals (billing contract, linked/claude/*).
        case "claude_link_not_billable": return "Your Claude organization can't be billed. It must pay Anthropic directly. Check it in Settings › Connections, or pick another model."
        case "claude_link_spend_limit": return "Your Claude organization's spend limit is reached. Raise it at platform.claude.com/linked-platforms, or pick another model."
        case "claude_link_billing_unavailable": return "Anthropic can't bill your Claude organization right now. Try again later, or pick another model."
        case "claude_link_disconnected": return "Your Claude organization is disconnected. Link it again in Settings › Connections."
        case "claude_link_unavailable": return "Claude organization billing isn't available yet. Pick another model."
        case "claude_link_upstream": return "Anthropic is busy. Try again in a moment."
        case "incomplete": return "\(vendor) stopped before the reply was finished\(message.map { " (\($0))" } ?? "")."
        default:
            if let message, !message.isEmpty { return message }
            return "\(vendor) didn't answer. Try again."
        }
    }

    /// The server refused an Allternit Cloud turn for credits (HTTP 402, D3):
    /// the chat opens the credits sheet.
    var isCreditsRefusal: Bool { code == "credits_required" || code == "credits_exhausted" }

    var card: ChatError {
        // A usage limit or a lapsed sign-in gets the typed card (reason, reset
        // time when known, the way out); the vendor sentence stays the reason.
        let typed = ChatErrorInfo.make(message: plainText, code: code)
        if typed.kind == .usageLimit || typed.kind == .signedOut {
            var info = typed
            info.isChatGPT = vendor.lowercased().contains("chatgpt")
            return ChatError(info: info, raw: message.map { "\(code): \($0)" } ?? code)
        }
        var error = ChatError(name: code, message: plainText, raw: message.map { "\(code): \($0)" } ?? code)
        error.title = "\(vendor) didn't answer"
        error.detail = plainText
        error.actions = ChatErrorAction.forClaudeLink(code: code)
        return error
    }
}

enum PersonChatEvent: Equatable, Sendable {
    case delta(String)
    case done
}

/// Sends a person-model turn: plan and Copilot models to cloud-api
/// `POST /v1/chat/completions` with `X-Allternit-Turn: person`, and
/// `chatgpt/*` straight from the phone to OpenAI's Responses API. No tools,
/// photos only (no files), history replayed.
enum PersonChatClient {
    static func stream(model: String, messages: [PersonChatMessage]) -> AsyncThrowingStream<PersonChatEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    if OnDeviceModelId.isOnDevice(model) {
                        try await OnDeviceChat.stream(model: model, messages: messages, continuation)
                    } else if OtherDeviceModelId.isOtherDevice(model) {
                        try await OtherDevicesStore.stream(model: model, messages: messages, continuation)
                    } else if PersonModels.isOnDevice(model) {
                        try await streamChatGPT(model: model, messages: messages, continuation)
                    } else {
                        try await streamCloud(model: model, messages: messages, continuation)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    // MARK: - cloud-api (plan/*, copilot/*, allternit/* with no computer)

    /// The id cloud-api takes: Allternit Cloud aliases go bare
    /// ("allternit/glm-5.3" → "glm-5.3"); plan and Copilot ids as they are.
    static func wireModel(_ model: String) -> String {
        ModelStore.cloudAlias(model) ?? model
    }

    static func cloudBody(model: String, messages: [PersonChatMessage]) throws -> Data {
        struct Body: Encodable {
            let model: String
            let messages: [PersonChatMessage]
            let stream: Bool
        }
        return try JSONEncoder().encode(Body(model: wireModel(model), messages: messages, stream: true))
    }

    /// One `data:` payload of the OpenAI-style chunk stream: the text delta,
    /// or a coded error the server put in the stream.
    enum CloudChunk: Equatable {
        case delta(String)
        case error(code: String, message: String?)
        case none
    }

    static func parseCloudChunk(_ payload: String) -> CloudChunk {
        guard let data = payload.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return .none }
        if let error = object["error"] as? [String: Any] {
            let code = (error["code"] as? String) ?? "failed"
            let message = error["message"] as? String
            return .error(code: PersonPhoto.isNoVision(code: code, message: message) ? "no_vision" : code, message: message)
        }
        let choice = (object["choices"] as? [[String: Any]])?.first
        if let text = (choice?["delta"] as? [String: Any])?["content"] as? String, !text.isEmpty { return .delta(text) }
        return .none
    }

    /// A non-2xx body: `{"error":{"code","message"}}` (contract §9.3).
    static func refusal(status: Int, body: Data, vendor: String) -> PersonChatRefusal {
        let object = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any]
        let error = object?["error"] as? [String: Any]
        var code = (error?["code"] as? String) ?? (object?["error"] as? String) ?? Self.code(forStatus: status)
        if PersonPhoto.isNoVision(code: code, message: error?["message"] as? String) { code = "no_vision" }
        // Any 402 is a credits refusal, even from a server that sends a flat body.
        if status == 402, code != "credits_exhausted" { code = "credits_required" }
        return PersonChatRefusal(code: code, message: error?["message"] as? String, vendor: vendor)
    }

    static func code(forStatus status: Int) -> String {
        switch status {
        case 401: return "signed_out_allternit"
        // A 402 is always a credits refusal (D3); its body names which one.
        case 402: return "credits_required"
        case 403: return "plan_person_only"
        case 429: return "plan_rate"
        case 503: return "runner_busy"
        default: return "failed"
        }
    }

    /// The `tool_calls` fragments in one chunk: `(index, id, name, arguments)`.
    static func parseToolCallDeltas(_ payload: String) -> [(index: Int, id: String?, name: String?, arguments: String?)] {
        guard let data = payload.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let delta = ((object["choices"] as? [[String: Any]])?.first)?["delta"] as? [String: Any],
              let calls = delta["tool_calls"] as? [[String: Any]] else { return [] }
        return calls.enumerated().map { offset, call in
            let function = call["function"] as? [String: Any]
            return (call["index"] as? Int ?? offset, call["id"] as? String,
                    function?["name"] as? String, function?["arguments"] as? String)
        }
    }

    /// One Allternit Cloud turn that may call tools (contract 7): the browser
    /// computer's tool loop. Cloud models only; the server refuses tools for
    /// plan turns. Returns the tool calls the model made, in order.
    /// Main actor: `loop.onDelta` updates the chat view model.
    @MainActor
    static func streamCloudTools(model: String, request loop: BrowserToolRequest) async throws -> BrowserToolResponse {
        let vendor = PersonModels.vendorName(for: model)
        guard let token = try await AuthManager.shared.getToken(), !token.isEmpty else {
            throw PersonChatRefusal(code: "signed_out_allternit", message: nil, vendor: vendor)
        }
        var body: [String: Any] = ["model": wireModel(model), "stream": true, "messages": loop.messages.map(\.json)]
        if let tools = loop.tools {
            body["tools"] = tools
            if loop.toolChoiceNone { body["tool_choice"] = "none" }
        }
        var request = URLRequest(url: AppConfig.cloudAPIBaseURL.appendingPathComponent("v1/chat/completions"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("person", forHTTPHeaderField: "X-Allternit-Turn")
        request.timeoutInterval = 600
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (bytes, response) = try await URLSession.shared.bytes(for: request)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200...299).contains(http.statusCode) else {
            throw refusal(status: http.statusCode, body: try await collect(bytes), vendor: vendor)
        }
        var acc: [Int: (id: String, name: String, arguments: String)] = [:]
        for try await line in bytes.lines {
            try Task.checkCancellation()
            guard line.hasPrefix("data:") else { continue }
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            switch parseCloudChunk(payload) {
            case .delta(let text): loop.onDelta(text)
            case .error(let code, let message): throw PersonChatRefusal(code: code, message: message, vendor: vendor)
            case .none: break
            }
            for f in parseToolCallDeltas(payload) {
                var cur = acc[f.index] ?? (id: "", name: "", arguments: "")
                if let id = f.id, !id.isEmpty { cur.id = id }
                if let name = f.name { cur.name += name }
                if let args = f.arguments { cur.arguments += args }
                acc[f.index] = cur
            }
        }
        let calls = acc.keys.sorted().compactMap { i -> BrowserToolCall? in
            guard let c = acc[i], !c.name.isEmpty else { return nil }
            return BrowserToolCall(id: c.id.isEmpty ? "call_\(i)" : c.id, name: c.name, arguments: c.arguments)
        }
        return BrowserToolResponse(toolCalls: calls)
    }

    private static func streamCloud(model: String, messages: [PersonChatMessage],
                                    _ continuation: AsyncThrowingStream<PersonChatEvent, Error>.Continuation) async throws {
        let vendor = PersonModels.vendorName(for: model)
        guard let token = try await AuthManager.shared.getToken(), !token.isEmpty else {
            throw PersonChatRefusal(code: "signed_out_allternit", message: nil, vendor: vendor)
        }
        var request = URLRequest(url: AppConfig.cloudAPIBaseURL.appendingPathComponent("v1/chat/completions"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        // Set only here, on a message the person sent from the composer (D7).
        request.setValue("person", forHTTPHeaderField: "X-Allternit-Turn")
        request.timeoutInterval = 600
        request.httpBody = try cloudBody(model: model, messages: messages)

        let (bytes, response) = try await URLSession.shared.bytes(for: request)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200...299).contains(http.statusCode) else {
            throw refusal(status: http.statusCode, body: try await collect(bytes), vendor: vendor)
        }
        for try await line in bytes.lines {
            try Task.checkCancellation()
            guard line.hasPrefix("data:") else { continue }
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            switch parseCloudChunk(payload) {
            case .delta(let text): continuation.yield(.delta(text))
            case .error(let code, let message): throw PersonChatRefusal(code: code, message: message, vendor: vendor)
            case .none: continue
            }
        }
        continuation.yield(.done)
    }

    // MARK: - OpenAI Responses (chatgpt/*), from the phone

    static func responsesBody(model: String, messages: [PersonChatMessage]) throws -> Data {
        /// Responses API shape: `input_text` + `input_image` parts when a message has photos.
        struct Item: Encodable {
            let role: String
            let content: String
            let images: [Data]
            private enum CodingKeys: String, CodingKey { case role, content }
            private struct TextPart: Encodable { let type = "input_text"; let text: String }
            private struct ImagePart: Encodable { let type = "input_image"; let image_url: String }
            func encode(to encoder: Encoder) throws {
                var c = encoder.container(keyedBy: CodingKeys.self)
                try c.encode(role, forKey: .role)
                if images.isEmpty { try c.encode(content, forKey: .content); return }
                var parts = c.nestedUnkeyedContainer(forKey: .content)
                if !content.isEmpty { try parts.encode(TextPart(text: content)) }
                for image in images { try parts.encode(ImagePart(image_url: "data:image/jpeg;base64," + image.base64EncodedString())) }
            }
        }
        struct Body: Encodable {
            let model: String
            let input: [Item]
            let store: Bool
            let stream: Bool
        }
        let slug = model.hasPrefix("chatgpt/") ? String(model.dropFirst("chatgpt/".count)) : model
        return try JSONEncoder().encode(Body(model: slug, input: messages.map { Item(role: $0.role, content: $0.content, images: $0.images) }, store: false, stream: true))
    }

    private static func streamChatGPT(model: String, messages: [PersonChatMessage],
                                      _ continuation: AsyncThrowingStream<PersonChatEvent, Error>.Continuation) async throws {
        let body = try responsesBody(model: model, messages: messages)
        let bytes: URLSession.AsyncBytes
        let http: HTTPURLResponse
        do {
            (bytes, http) = try await ChatGPTAuthService.shared.authorizedBytes { token in
                var request = URLRequest(url: URL(string: "https://api.openai.com/v1/responses")!)
                request.httpMethod = "POST"
                request.setValue("application/json", forHTTPHeaderField: "Content-Type")
                request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                request.timeoutInterval = 600
                request.httpBody = body
                return request
            }
        } catch ChatGPTAuthError.signedOut {
            await MainActor.run { ChatGPTDeviceStore.shared.markExpired() }
            throw PersonChatRefusal(code: "login_expired", message: nil, vendor: "ChatGPT")
        }
        guard (200...299).contains(http.statusCode) else {
            let data = try await collect(bytes)
            let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            let error = object?["error"] as? [String: Any]
            let code = error?["code"] as? String
            if let code, ResponsesStreamEvent.usageLimitCodes.contains(code) {
                await MainActor.run { ChatGPTDeviceStore.shared.markLimitReached() }
                throw PersonChatRefusal(code: "usage_limit", message: nil, vendor: "ChatGPT")
            }
            if http.statusCode == 401 {
                await MainActor.run { ChatGPTDeviceStore.shared.markExpired() }
                throw PersonChatRefusal(code: "login_expired", message: nil, vendor: "ChatGPT")
            }
            let message = error?["message"] as? String
            throw PersonChatRefusal(code: PersonPhoto.isNoVision(code: code ?? "", message: message) ? "no_vision" : (code ?? "failed"), message: message, vendor: "ChatGPT")
        }
        var completed = false
        for try await line in bytes.lines {
            try Task.checkCancellation()
            guard line.hasPrefix("data:") else { continue }
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            switch ResponsesStreamEvent.parse(payload) {
            case .delta(let text)?:
                continuation.yield(.delta(text))
            case .completed?:
                completed = true
            case .failed(let code, let message)?, .error(let code, let message)?:
                if let code, ResponsesStreamEvent.usageLimitCodes.contains(code) {
                    await MainActor.run { ChatGPTDeviceStore.shared.markLimitReached() }
                    throw PersonChatRefusal(code: "usage_limit", message: nil, vendor: "ChatGPT")
                }
                throw PersonChatRefusal(code: PersonPhoto.isNoVision(code: code ?? "", message: message) ? "no_vision" : (code ?? "failed"), message: message, vendor: "ChatGPT")
            case .incomplete(let reason)?:
                throw PersonChatRefusal(code: "incomplete", message: reason, vendor: "ChatGPT")
            case .other?, nil:
                continue
            }
            if completed { break }
        }
        // A stream that ends without response.completed failed (Models and inference).
        guard completed else { throw PersonChatRefusal(code: "incomplete", message: nil, vendor: "ChatGPT") }
        await MainActor.run { ChatGPTDeviceStore.shared.markWorking() }
        continuation.yield(.done)
    }

    private static func collect(_ bytes: URLSession.AsyncBytes) async throws -> Data {
        var data = Data()
        for try await byte in bytes {
            data.append(byte)
            if data.count > 64 * 1024 { break }
        }
        return data
    }
}
