import Foundation

// One approval of a task's texts, calls and other changes (contract section 6).
//
// It is read with JSONSerialization, not Codable: every field the computer sent
// is kept, so the review screen can show the ones this build doesn't know.

/// Any JSON value, with numbers written exactly as large as they came.
indirect enum ReviewValue: Equatable, Sendable {
    case text(String)
    /// A number, yes or no, or nothing.
    case plain(String)
    case list([ReviewValue])
    case fields([ReviewField])

    init(_ raw: Any?) {
        switch raw {
        case let text as String: self = .text(text)
        case let number as NSNumber:
            self = .plain(CFGetTypeID(number) == CFBooleanGetTypeID() ? (number.boolValue ? "Yes" : "No") : number.stringValue)
        case let list as [Any]: self = .list(list.map(ReviewValue.init))
        case let object as [String: Any]: self = .fields(ReviewField.all(object))
        default: self = .plain("Nothing")
        }
    }
}

struct ReviewField: Equatable, Sendable {
    let key: String
    let value: ReviewValue

    static func all(_ object: [String: Any], except: Set<String> = []) -> [ReviewField] {
        object.keys.filter { !except.contains($0) }.sorted().map { ReviewField(key: $0, value: ReviewValue(object[$0])) }
    }
}

/// One line of the account's list of approvals.
struct WaitingApproval: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let title: String
    let automationName: String?
}

struct AutomationApproval: Equatable, Sendable {
    struct Recipient: Equatable, Sendable {
        let name: String?
        let address: String
    }

    struct Item: Equatable, Sendable, Identifiable {
        let id: String
        /// `action.type`: what will be done, never `display`.
        let type: String
        let from: String?
        /// The numbers or chat in the action itself.
        let to: String?
        let isChat: Bool
        let recipients: [Recipient]
        /// The text of a text, or the purpose of a call.
        let words: String?
        let maxMinutes: Int?
        let tries: Int?
        let connectorId: String?
        let tool: String?
        let accountName: String?
        let phoneName: String?
        /// What an app or iPhone action is given.
        let args: [ReviewField]
        /// Everything in the item that has no row of its own.
        let extra: [ReviewField]
        /// False when this build can't say what the item does.
        let isKnown: Bool
    }

    let id: String
    let state: String
    let isTest: Bool
    let title: String
    let taskName: String
    let items: [Item]
    let notices: [String]
    let hash: String
    let expiresAt: Date?
    let note: String?
    let canSendBack: Bool
    /// Fields of the approval itself that this build doesn't know.
    let extra: [ReviewField]
    /// The account's copy: the computer is off, and an answer waits for it.
    var fromAccount = false

    var isPending: Bool { state == "pending" }
    /// Only then may Approve be shown: it is all here, and all of it is understood.
    var canApprove: Bool { isPending && !hash.isEmpty && !items.isEmpty && items.allSatisfy(\.isKnown) }

    /// Nil when anything the person must read is missing or misshapen.
    init?(_ raw: Any?) {
        guard let object = raw as? [String: Any], let id = object["id"] as? String, let state = object["state"] as? String,
              let hash = object["hash"] as? String, let list = object["items"] as? [Any] else { return nil }
        let items = list.enumerated().compactMap { Item($1, index: $0) }
        let rawNotices = object["notices"] as? [Any] ?? []
        let notices = rawNotices.compactMap { $0 as? String }
        guard items.count == list.count, notices.count == rawNotices.count else { return nil }
        self.id = id
        self.state = state
        self.hash = hash
        self.items = items
        self.notices = notices
        isTest = object["test"] as? Bool ?? false
        title = object["title"] as? String ?? "Review"
        taskName = object["automationName"] as? String ?? ""
        expiresAt = libraryParseDate(object["expiresAt"] as? String)
        note = object["note"] as? String
        canSendBack = object["canSendBack"] as? Bool ?? false
        extra = ReviewField.all(object, except: [
            "id", "runId", "automationId", "automationName", "definitionVersion", "runtimeId", "stepId", "state", "test", "title",
            "items", "notices", "hash", "createdAt", "expiresAt", "decidedAt", "validUntil", "note", "canSendBack",
        ])
    }
}

extension AutomationApproval.Item {
    init?(_ raw: Any, index: Int) {
        guard let object = raw as? [String: Any], let action = object["action"] as? [String: Any],
              let type = action["type"] as? String else { return nil }
        let display = object["display"] as? [String: Any] ?? [:]
        id = object["effectId"] as? String ?? "item\(index)"
        self.type = type
        from = display["fromLabel"] as? String
        let rows = display["recipients"] as? [[String: Any]] ?? []
        recipients = rows.map { .init(name: $0["name"] as? String, address: $0["address"] as? String ?? "") }

        // `shown` lists the keys that get a row. A key whose value has another
        // shape than expected is left out, so it lands in `extra` as it came.
        var shown: Set<String> = ["type"]
        func text(_ key: String) -> String? {
            guard let value = action[key] as? String else { return nil }
            shown.insert(key)
            return value
        }
        func whole(_ key: String) -> Int? {
            guard let value = action[key] as? Int else { return nil }
            shown.insert(key)
            return value
        }
        var known = false
        var to: String?, isChat = false, words: String?, minutes: Int?, tries: Int?
        var connector: String?, tool: String?, account: String?, phone: String?
        var args: [ReviewField] = [], more: [ReviewField] = []
        switch type {
        case "text":
            to = text("to")
            if to == nil, let chat = text("chatId") { to = chat; isChat = true }
            words = text("body")
            // `from` and the ids are what the label names; without a label they are shown.
            if from?.isEmpty == false { shown.formUnion(["from", "numberId", "phoneId"]) }
            known = to != nil && words != nil
        case "call":
            to = text("to")
            words = text("purpose")
            minutes = whole("maxMinutes")
            tries = whole("tries")
            if from?.isEmpty == false { shown.formUnion(["botId", "numberId"]) }
            known = to != nil && words != nil && minutes != nil && tries != nil
        case "app":
            connector = text("connectorId")
            tool = text("tool")
            if let given = action["args"] as? [String: Any] {
                shown.insert("args")
                // An iPhone action keeps its own values one level down.
                if connector == "iphone", let params = given["params"] as? [String: Any] {
                    args = ReviewField.all(given, except: ["params"]) + ReviewField.all(params)
                } else {
                    args = ReviewField.all(given)
                }
            }
            for (key, put) in [("account", { account = $0 }), ("phone", { phone = $0 })] as [(String, (String) -> Void)] {
                guard let named = action[key] as? [String: Any], let name = named["name"] as? String else { continue }
                shown.insert(key)
                put(name)
                more += ReviewField.all(named, except: ["id", "name"]).map { ReviewField(key: "\(key) \($0.key)", value: $0.value) }
            }
            known = connector != nil && tool != nil && (action["args"] == nil || shown.contains("args"))
        default: break
        }
        more = ReviewField.all(action, except: shown) + more
            + ReviewField.all(object, except: ["effectId", "stepId", "kind", "display", "action", "actionHash"])
            + ReviewField.all(display, except: ["fromLabel", "recipients"])
        for row in rows { more += ReviewField.all(row, except: ["name", "address"]) }
        self.to = to
        self.isChat = isChat
        self.words = words
        maxMinutes = minutes
        self.tries = tries
        connectorId = connector
        self.tool = tool
        accountName = account
        phoneName = phone
        self.args = args
        extra = more
        isKnown = known
    }
}
