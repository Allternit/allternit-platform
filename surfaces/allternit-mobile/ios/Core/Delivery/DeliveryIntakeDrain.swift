import Foundation

/// The app's half of "Add delivery order" from the share sheet (contract §7.2, §13).
/// The extension holds only a read-only token, so it saves the photo to `OutboxStore`
/// and the app uploads it: `POST /photos`, then `POST /intake`. The order stays a draft;
/// nothing is booked and no text is made. Same rules as the web share target:
/// shown only to an owner or dispatcher of a delivery workspace, hidden on 404/empty.
@MainActor
enum DeliveryIntakeDrain {
    /// Items that fail this many times are dropped so a photo does not sit in shared storage.
    static let maxAttempts = 5

    /// Updates the flag the share sheet reads. A 404, an empty list or an error hides the choice.
    static func refreshAccess() async {
        guard AuthManager.shared.isSignedIn else {
            OutboxStore.deliveryAccess = false
            return
        }
        do {
            let all = try await DeliveryClient.shared.workspaces().filter { $0.canReviewTexts }
            OutboxStore.deliveryAccess = !all.isEmpty
            if let saved = OutboxStore.deliveryWorkspaceId, !all.contains(where: { $0.id == saved }) {
                OutboxStore.deliveryWorkspaceId = nil
            }
            if OutboxStore.deliveryWorkspaceId == nil { OutboxStore.deliveryWorkspaceId = all.count == 1 ? all.first?.id : nil }
        } catch let error as DeliveryError where error.status == 404 || error.status == 403 {
            OutboxStore.deliveryAccess = false
        } catch {
            // Offline: keep what was known.
        }
    }

    /// Uploads every delivery item left by the share sheet. True when one was handled.
    static func drain(_ items: [OutboxStore.Item]) async {
        for var item in items where item.delivery == true {
            let done = await send(&item)
            if done || item.attempts >= maxAttempts {
                OutboxStore.remove(item)
            } else {
                item.attempts += 1
                OutboxStore.save(item)
            }
        }
    }

    /// True when finished (success, or a refusal that retrying cannot fix).
    private static func send(_ item: inout OutboxStore.Item) async -> Bool {
        do {
            guard let workspace = try await DeliveryClient.shared.workspace(roles: ["owner", "dispatcher"]) else {
                OutboxStore.deliveryAccess = false
                return true
            }
            var last: DeliveryIntakeResult?
            for file in item.files {
                guard let url = OutboxStore.fileURL(file) else { continue }
                last = try await DeliveryClient.shared.addOrder(fromImageAt: url, workspace: workspace)
            }
            if let last {
                DeepLinkRouter.shared.enqueue(.delivery(intake: last.orderId, workspace: workspace.id))
                OutboxStore.deliveryDraftNotice = "\(last.orderId)|" + (last.duplicate
                    ? "That order was already added. Open it to check."
                    : "Draft order made from your photo. Check it, then book it.")
            }
            return true
        } catch let error as DeliveryError {
            switch error.status {
            case 400 where error.code == "workspace_required":
                OutboxStore.deliveryDraftNotice = "|Choose a workspace in Delivery to import your shared photo."
                DeepLinkRouter.shared.enqueue(.delivery(intake: nil, workspace: nil))
                item.attempts = -1 // waiting for an explicit workspace choice, not a retry failure
                return false
            case 401, 0, 429, 500...599: return false
            case 403, 404: OutboxStore.deliveryAccess = false; return true
            default:
                OutboxStore.deliveryDraftNotice = "|Couldn't add the order from your photo. \(error.message)"
                return true
            }
        } catch {
            return false
        }
    }
}
