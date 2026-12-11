import Foundation
import ImageIO
import UIKit
import UniformTypeIdentifiers

// Delivery crew on iPhone (Delivery crew program, step S16; contract
// docs/contracts/CONTRACT-delivery-2026-12-11.md §6, §7, §11, §13).
//
// Routes used (base `/api/v2/delivery`, Clerk session like the other v2 clients):
//   GET  /workspaces                  who the person is in each delivery workspace
//   GET  /messages?status=held        texts waiting for a crew tap (body included)
//   POST /messages/approve            {surface:"ios_sheet", approvals:[{message_id, body_hash}]}
//   POST /messages/deny               {message_ids:[...]}
//   GET  /today                       routes and stops (en_route stop starts location)
//   POST /pings                       {route_id, stop_id, pings:[{lat,lng,accuracy_m,at}]}
//   POST /photos, POST /intake        "Add delivery order" from a shared photo
// No customer name, address, phone or text body is ever logged here.

/// A failure with the server's code ("revision_conflict", "changed", ...), never a body.
struct DeliveryError: Error, LocalizedError, Sendable {
    let status: Int
    let code: String
    let message: String
    /// `duplicate_order` carries the existing order's id.
    var extraOrderId: String? = nil
    var errorDescription: String? { message }
}

struct DeliveryWorkspace: Decodable, Sendable, Equatable, Identifiable {
    let id: String
    let name: String
    let role: String
    var canReviewTexts: Bool { role == "owner" || role == "dispatcher" }
}

/// A text held for approval (contract §7.3 "hold").
struct DeliveryHold: Decodable, Sendable, Equatable, Identifiable {
    let id: String
    let kind: String
    let recipientLabel: String
    let recipientE164: String?
    let status: String
    let toLast4: String
    let body: String
    let bodyHash: String
    let expiresAt: String?
    let blocked: String?
    let orderNo: String?

    private enum CodingKeys: String, CodingKey {
        case id, kind, body, blocked, status
        case recipientE164 = "recipient_e164"
        case recipientLabel = "recipient_label", toLast4 = "to_last4", bodyHash = "body_hash"
        case expiresAt = "expires_at", orderNo = "order_no"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        recipientE164 = try c.decodeIfPresent(String.self, forKey: .recipientE164)
        status = try c.decodeIfPresent(String.self, forKey: .status) ?? "unknown"
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "text"
        recipientLabel = try c.decodeIfPresent(String.self, forKey: .recipientLabel) ?? "Customer"
        toLast4 = try c.decodeIfPresent(String.self, forKey: .toLast4) ?? ""
        body = try c.decodeIfPresent(String.self, forKey: .body) ?? ""
        bodyHash = try c.decodeIfPresent(String.self, forKey: .bodyHash) ?? ""
        expiresAt = try c.decodeIfPresent(String.self, forKey: .expiresAt)
        blocked = try c.decodeIfPresent(String.self, forKey: .blocked)
        orderNo = try c.decodeIfPresent(String.self, forKey: .orderNo)
    }

    /// The person can approve only a text that has a body to show and is not blocked.
    var isApprovable: Bool { status == "held" && blocked == nil && !body.isEmpty && !bodyHash.isEmpty && recipientE164?.range(of: #"^\+[1-9][0-9]{7,14}$"#, options: .regularExpression) != nil && (expiryDate.map { $0 > Date() } ?? false) }

    var expiryDate: Date? {
        guard let expiresAt else { return nil }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: expiresAt) ?? ISO8601DateFormatter().date(from: expiresAt)
    }

    /// Plain words for why a hold cannot be approved.
    var blockedReason: String? {
        switch blocked {
        case "sms_disabled": return "Texting is turned off for this workspace."
        case "opted_out": return "This customer asked not to get texts."
        case "quiet_hours": return "It is quiet hours. Send this text after they end."
        case "already_sent": return "A text like this was already sent for this order."
        case "daily_cap": return "The daily text limit is reached."
        case .some: return "This text can't be sent right now."
        case .none: return nil
        }
    }
}

struct DeliveryApproveResult: Decodable, Sendable, Equatable {
    let messageId: String
    let status: String
    let code: String?
    private enum CodingKeys: String, CodingKey { case messageId = "message_id", status, code }
}

/// One driver-visible stop from `GET /today` (only what location needs).
struct DeliveryTodayStop: Sendable, Equatable {
    let routeId: String
    let stopId: String
    let status: String
    let driverIds: [String]
}

struct DeliveryIntakeResult: Sendable, Equatable {
    let orderId: String
    let duplicate: Bool
}

final class DeliveryClient: @unchecked Sendable {
    static let shared = DeliveryClient()

    private let baseURL: URL
    private let session: URLSession

    init(baseURL: URL = AppConfig.cloudAPIBaseURL, session: URLSession = .shared) {
        self.baseURL = baseURL
        self.session = session
    }

    private static let prefix = "api/v2/delivery"

    // MARK: Workspaces

    func workspaces() async throws -> [DeliveryWorkspace] {
        struct Envelope: Decodable { let workspaces: [DeliveryWorkspace]? }
        let env: Envelope = try await send(path: "workspaces", workspace: nil)
        return env.workspaces ?? []
    }

    /// The workspace to act in: the saved one if still a match, else the first match.
    /// Nil when the person has none with an allowed role.
    func workspace(roles: Set<String>) async throws -> DeliveryWorkspace? {
        let all = try await workspaces().filter { roles.contains($0.role) }
        if let saved = OutboxStore.deliveryWorkspaceId, let match = all.first(where: { $0.id == saved }) { return match }
        if all.count > 1 { throw DeliveryError(status: 400, code: "workspace_required", message: "Choose a delivery workspace in Apps.") }
        return all.first
    }

    // MARK: Texts

    func heldTexts(workspace: DeliveryWorkspace) async throws -> [DeliveryHold] {
        struct Envelope: Decodable { let messages: [DeliveryHold]? }
        let env: Envelope = try await send(path: "messages", query: [URLQueryItem(name: "status", value: "held")], workspace: workspace.id)
        return env.messages ?? []
    }

    /// Approves the exact text the person saw: the hash binds the body and the number (§11.3).
    func approve(_ hold: DeliveryHold, workspace: DeliveryWorkspace) async throws -> DeliveryApproveResult {
        struct Approval: Encodable { let message_id: String; let body_hash: String }
        struct Body: Encodable { let surface: String; let approvals: [Approval] }
        struct Envelope: Decodable { let results: [DeliveryApproveResult]? }
        let body = Body(surface: "ios_sheet", approvals: [Approval(message_id: hold.id, body_hash: hold.bodyHash)])
        let env: Envelope = try await send(path: "messages/approve", method: "POST", body: try JSONEncoder().encode(body), workspace: workspace.id)
        guard let result = env.results?.first else {
            throw DeliveryError(status: 500, code: "internal", message: "Something went wrong. Try again.")
        }
        return result
    }

    func deny(_ hold: DeliveryHold, workspace: DeliveryWorkspace) async throws {
        struct Body: Encodable { let message_ids: [String] }
        let _: EmptyReply = try await send(path: "messages/deny", method: "POST", body: try JSONEncoder().encode(Body(message_ids: [hold.id])), workspace: workspace.id)
    }

    // MARK: Today + pings

    /// Stops the person may report location for: only routes that list them as a driver.
    func todayStops(workspace: DeliveryWorkspace, userId: String) async throws -> [DeliveryTodayStop] {
        let data: JSONValue = try await send(path: "today", workspace: workspace.id)
        var out: [DeliveryTodayStop] = []
        for entry in data.at("routes")?.jArray ?? [] {
            let route = entry.at("route")
            guard let routeId = route?.at("id")?.jString else { continue }
            var drivers: [String] = []
            let listed = (entry.at("drivers")?.jArray ?? []) + (route?.at("driver_ids")?.jArray ?? [])
            for d in listed {
                if let s = d.jString { drivers.append(s) }
                else if let s = d.at("user_id")?.jString ?? d.at("id")?.jString { drivers.append(s) }
            }
            guard drivers.contains(userId) else { continue }
            for stop in entry.at("stops")?.jArray ?? [] {
                guard let stopId = stop.at("id")?.jString ?? stop.at("stop")?.at("id")?.jString,
                      let status = stop.at("status")?.jString ?? stop.at("stop")?.at("status")?.jString else { continue }
                out.append(DeliveryTodayStop(routeId: routeId, stopId: stopId, status: status, driverIds: drivers))
            }
        }
        return out
    }

    struct Ping: Encodable, Sendable {
        let lat: Double
        let lng: Double
        let accuracy_m: Double
        let at: String
    }

    func postPings(routeId: String, stopId: String, pings: [Ping], workspace: DeliveryWorkspace) async throws {
        struct Body: Encodable { let route_id: String; let stop_id: String; let pings: [Ping] }
        let body = Body(route_id: routeId, stop_id: stopId, pings: pings)
        let _: EmptyReply = try await send(path: "pings", method: "POST", body: try JSONEncoder().encode(body), workspace: workspace.id)
    }

    // MARK: Intake

    /// Resizes to a 2000 px long edge JPEG under 8 MB (§4.1), uploads it, then makes a draft order.
    /// The order stays a draft: it is never booked or texted from here (§13).
    func addOrder(fromImageAt url: URL, workspace: DeliveryWorkspace) async throws -> DeliveryIntakeResult {
        guard let jpeg = Self.jpeg(from: url) else {
            throw DeliveryError(status: 422, code: "bad_request", message: "This photo couldn't be read.")
        }
        struct PhotoBody: Encodable { let kind: String; let mime: String; let data_base64: String }
        struct PhotoReply: Decodable { let photo_id: String }
        let photo: PhotoReply = try await send(
            path: "photos", method: "POST",
            body: try JSONEncoder().encode(PhotoBody(kind: "intake", mime: "image/jpeg", data_base64: jpeg.base64EncodedString())),
            workspace: workspace.id)
        struct IntakeBody: Encodable { let photo_id: String }
        struct OrderRef: Decodable { let id: String? }
        struct IntakeReply: Decodable { let order: OrderRef? }
        do {
            let reply: IntakeReply = try await send(path: "intake", method: "POST", body: try JSONEncoder().encode(IntakeBody(photo_id: photo.photo_id)), workspace: workspace.id)
            return DeliveryIntakeResult(orderId: reply.order?.id ?? "", duplicate: false)
        } catch let error as DeliveryError where error.code == "duplicate_order" {
            return DeliveryIntakeResult(orderId: error.extraOrderId ?? "", duplicate: true)
        }
    }

    nonisolated static func jpeg(from url: URL) -> Data? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 2000,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        var quality: CGFloat = 0.85
        let limit = 8 * 1024 * 1024 * 3 / 4 // base64 grows by a third; stay under 8 MB on the wire
        while quality >= 0.4 {
            if let data = UIImage(cgImage: image).jpegData(compressionQuality: quality), data.count <= limit { return data }
            quality -= 0.15
        }
        return nil
    }

    // MARK: Transport

    private struct EmptyReply: Decodable { init(from decoder: Decoder) throws {} }

    private func send<T: Decodable>(path: String, query: [URLQueryItem] = [], method: String = "GET",
                                    body: Data? = nil, workspace: String?) async throws -> T {
        try await NativeDeleteContext.checkBinding()
        guard var components = URLComponents(url: baseURL.appendingPathComponent("\(Self.prefix)/\(path)"), resolvingAgainstBaseURL: false) else {
            throw DeliveryError(status: 0, code: "bad_request", message: "Something went wrong. Try again.")
        }
        if !query.isEmpty { components.queryItems = query }
        guard let url = components.url else { throw DeliveryError(status: 0, code: "bad_request", message: "Something went wrong. Try again.") }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        if let workspace { request.setValue(workspace, forHTTPHeaderField: "X-Delivery-Workspace") }
        guard let token = await ArtifactsV2Client.bearerToken() else {
            throw DeliveryError(status: 401, code: "unauthorized", message: "Sign in to use Delivery.")
        }
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw DeliveryError(status: 0, code: "transport", message: "No connection. Try again.")
        }
        guard let http = response as? HTTPURLResponse else {
            throw DeliveryError(status: 0, code: "internal", message: "Something went wrong. Try again.")
        }
        guard (200...299).contains(http.statusCode) else {
            let parsed = try? JSONDecoder().decode(DeliveryErrorBody.self, from: data)
            var error = DeliveryError(status: http.statusCode, code: parsed?.error ?? "internal",
                                      message: parsed?.message ?? Self.fallback(http.statusCode))
            error.extraOrderId = parsed?.order_id
            throw error
        }
        if T.self == EmptyReply.self || data.isEmpty, let empty = try? JSONDecoder().decode(T.self, from: Data("{}".utf8)) { return empty }
        do { return try JSONDecoder().decode(T.self, from: data) } catch {
            throw DeliveryError(status: http.statusCode, code: "internal", message: "Something went wrong. Try again.")
        }
    }

    private static func fallback(_ status: Int) -> String {
        switch status {
        case 401: return "Sign in to use Delivery."
        case 403: return "You don't have access to do that."
        case 404: return "This isn't available."
        case 413: return "That photo is too large."
        case 429: return "Too many tries. Wait a moment."
        default: return "Something went wrong. Try again."
        }
    }
}

/// Error body of a failed Delivery request (file scope: Swift forbids types nested in generic functions).
private struct DeliveryErrorBody: Decodable { let error: String?; let message: String?; let order_id: String? }
