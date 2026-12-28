import SwiftUI

/// What one member's receipt means, in words. The dot only repeats the word.
enum RoomReceiptState: String {
    case answered, working, read, delivered, unconfirmed, waiting, sending, notWoken, needsUpdate, kept
    case held, refused, failed, expired, cancelled

    var word: String {
        switch self {
        case .answered: return "Answered"
        case .working: return "Working"
        case .read: return "Read"
        case .delivered: return "Delivered"
        case .unconfirmed: return "Sent, not confirmed"
        case .waiting: return "Waiting for the session"
        case .sending: return "Sending"
        case .notWoken: return "Not woken"
        case .needsUpdate: return "Needs an update"
        case .kept: return "Kept until their computer is back"
        case .held: return "Held for approval"
        case .refused: return "Refused"
        case .failed: return "Failed"
        case .expired: return "Expired"
        case .cancelled: return "Cancelled"
        }
    }

    /// The word used in the one-line summary.
    var short: String {
        switch self {
        case .kept: return "kept"
        case .waiting: return "waiting"
        case .unconfirmed: return "unconfirmed"
        case .held: return "held"
        default: return word.lowercased()
        }
    }

    var color: Color {
        switch self {
        case .answered, .read, .delivered: return Theme.statusSuccess
        case .kept, .held, .needsUpdate: return Theme.statusWarning
        case .refused, .failed: return Theme.statusError
        case .working: return Color("TextPrimary")
        default: return Color("TextTertiary")
        }
    }

    var hollow: Bool {
        switch self {
        case .unconfirmed, .waiting, .sending, .notWoken, .expired, .cancelled: return true
        default: return false
        }
    }

    static func of(_ receipt: RoomReceipt, post: RoomPost, member: RoomMember?,
                   answered: Bool, working: Bool) -> RoomReceiptState {
        if answered { return .answered }
        switch receipt.state {
        case "read", "delivered":
            if working { return .working }
            return receipt.state == "read" ? .read : .delivered
        case "pushed": return .unconfirmed
        case "held": return .held
        case "refused": return .refused
        case "failed": return .failed
        case "expired": return .expired
        case "cancelled": return .cancelled
        default:
            guard receipt.stage == "cloud" else { return .waiting }
            // Off or on, that computer can't take it before the update.
            if member?.needsUpdate == true { return .needsUpdate }
            if member?.online == false { return .kept }
            let named = post.mentions.contains("everyone") || post.mentions.contains(receipt.memberId)
            return post.author.kind == "agent" && !named ? .notWoken : .sending
        }
    }
}

/// A member's face: the bot's own avatar, or an agent's square identicon.
struct RoomFace: View {
    let member: RoomMember?
    let seed: String
    var size: CGFloat = 28
    var state: RoomReceiptState? = nil
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        Group {
            if let botId = member?.botId, let bot = store.bot(botId) {
                BotAvatarView(bot: bot, size: size, working: state == .working)
            } else {
                AgentIdenticonView(seed: seed, size: size)
                    .clipShape(RoundedRectangle(cornerRadius: size * 0.3, style: .continuous))
            }
        }
        .opacity(member?.online == false ? 0.55 : 1)
        .overlay(alignment: .bottomTrailing) {
            if let state {
                Circle()
                    .fill(state.hollow ? Color("BgPrimary") : state.color)
                    .overlay(Circle().stroke(state.hollow ? state.color : Color("BgPrimary"), lineWidth: 1.5))
                    .frame(width: 9, height: 9)
                    .offset(x: 2, y: 2)
            }
        }
        .accessibilityHidden(true)
    }
}
