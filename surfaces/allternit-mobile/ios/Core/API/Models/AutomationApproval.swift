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
        /// The email that goes out, part by part. Nil for anything else.
        let reply: Reply?
        /// There is an email, but a part of it is missing or unreadable. It is in `args` as it came.
        let replyUnreadable: Bool
        /// Everything in the item that has no row of its own.
        let extra: [ReviewField]
        /// False when this build can't say what the item does.
        let isKnown: Bool

        /// A text to a chat nobody has named: the person can't see who gets it.
        let isUnnamedChat: Bool
        /// What a recorded task types from the person's business profile.
        let profile: [ProfileValue]
    }

    struct ProfileValue: Equatable, Sendable {
        enum State: Equatable, Sendable {
            case now(String)
            /// It isn't the value that was asked about any more.
            case changed
            /// Only the computer can say it, and it hasn't.
            case unseen
        }
        let name: String
        let state: State
    }

    /// `args.approvedReply`: a reply or saved draft as the computer read it before asking.
    struct Reply: Equatable, Sendable {
        /// A saved draft that is sent, not a new reply.
        let isDraft: Bool
        let rows: [ReviewField]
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
    var canApprove: Bool { isPending && !hasUnreadable && !hasUnnamedChat && !hasChangedProfile }
    /// A text here goes to a chat that has no name yet. Only the other answers work.
    var hasUnnamedChat: Bool { items.contains(where: \.isUnnamedChat) }
    /// It would type something else than what was asked about.
    var hasChangedProfile: Bool { items.contains { $0.profile.contains { $0.state == .changed } } }
    /// This build can't show or understand some part of it.
    var hasUnreadable: Bool { hash.isEmpty || items.isEmpty || items.contains { !$0.isKnown || $0.replyUnreadable } }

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
        var reply: AutomationApproval.Reply?, badReply = false
        var profile: [AutomationApproval.ProfileValue] = [], badProfile = false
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
                } else if connector == "replay" {
                    // Hashes are for the computer. The profile gets its own rows.
                    let hash = (given["content"] as? String)?.contains("sha256:") ?? false
                    var quiet: Set<String> = hash ? ["profile", "content"] : ["profile"]
                    // "From" already says which of the two it is.
                    if from?.isEmpty == false, ["teach", "phone_skill"].contains(given["source"] as? String) { quiet.insert("source") }
                    args = ReviewField.all(given, except: quiet)
                    let sealed = given["profile"] as? [String: Any]
                    let lines = display["profile"] as? [[String: Any]]
                    badProfile = (given["profile"] != nil && sealed == nil) || (display["profile"] != nil && lines == nil)
                        || (lines ?? []).contains { !($0["name"] is String) }
                    var values: [String: String] = [:]
                    for line in lines ?? [] { if let name = line["name"] as? String { values[name] = line["value"] as? String } }
                    let names = Set((sealed ?? [:]).keys).union((lines ?? []).compactMap { $0["name"] as? String })
                    profile = names.sorted().map { name in
                        .init(name: name, state: lines == nil ? .unseen : values[name].map { .now($0) } ?? .changed)
                    }
                } else if let mail = given["approvedReply"] {
                    reply = .init(mail)
                    badReply = reply == nil
                    // The email's own rows already say these.
                    let body = reply == nil ? nil : (mail as? [String: Any])?["body"] as? String
                    let said = Set(given.keys.filter { key in body.map { $0 == given[key] as? String } ?? false })
                    args = ReviewField.all(given, except: reply == nil ? [] : said.union(["approvedReply", "threadId", "draftId", "messageId"]))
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
            known = connector != nil && tool != nil && (action["args"] == nil || shown.contains("args")) && !badProfile
        default: break
        }
        more = ReviewField.all(action, except: shown) + more
            + ReviewField.all(object, except: ["effectId", "stepId", "kind", "display", "action", "actionHash"])
            + ReviewField.all(display, except: connector == "replay" ? ["fromLabel", "recipients", "profile"] : ["fromLabel", "recipients"])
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
        self.reply = reply
        replyUnreadable = badReply
        self.profile = profile
        extra = more
        isKnown = known
        func filled(_ text: String?) -> Bool { !(text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        isUnnamedChat = type == "text" && filled(action["chatId"] as? String) && !recipients.contains { filled($0.name) }
    }
}

extension AutomationApproval.Reply {
    /// Nil when any part is missing or misshapen, or when it goes to nobody.
    init?(_ raw: Any) {
        func filled(_ value: Any?) -> String? {
            guard let text = value as? String, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            return text
        }
        guard let mail = raw as? [String: Any], let subject = mail["subject"] as? String, let body = mail["body"] as? String,
              filled(mail["threadId"]) != nil || filled(mail["draftId"]) != nil,
              let files = mail["files"] as? [[String: Any]] else { return nil }
        var rows: [ReviewField] = []
        for (key, label) in [("to", "To"), ("cc", "Cc"), ("bcc", "Bcc")] {
            guard let people = mail[key] as? [[String: Any]] else { return nil }
            for person in people {
                let name = person["name"]
                guard let address = filled(person["address"]), name == nil || name is NSNull || name is String else { return nil }
                rows.append(.init(key: label, value: .text([filled(name), address].compactMap { $0 }.joined(separator: ", "))))
            }
        }
        guard !rows.isEmpty else { return nil }
        let names = files.compactMap { filled($0["sha256"]) == nil ? nil : filled($0["name"]) }
        guard names.count == files.count else { return nil }
        rows.append(.init(key: "Subject", value: .text(subject.isEmpty ? "No subject" : subject)))
        rows.append(.init(key: "Text", value: .text(body)))
        if !names.isEmpty { rows.append(.init(key: "Files", value: .text(names.joined(separator: "\n")))) }
        rows += ReviewField.all(mail, except: [
            "to", "cc", "bcc", "subject", "body", "files", "threadId", "draftId", "messageId", "contentSha256",
        ])
        self.rows = rows
        isDraft = filled(mail["draftId"]) != nil
    }
}
