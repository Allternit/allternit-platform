import Foundation

/// Takes private words out of a line before it leaves the app for the 3D
/// office (web src/views/office/company/private-text.ts). Quotes from
/// documents, facts and mail go, with renewal amounts, passwords, numbers of
/// accounts and people, addresses and links. A paraphrase can't be seen.
///
/// The same texts must come out as on the web: `scrub.cases.json`, made by the
/// web's own scrubber, tests this one and Android's.
final class CompanyScrubber {
    private static let out = CompanyClean.out
    /// A quote this long from a document or fact is taken out. Shorter facts are matched whole.
    private static let run = 6

    private var runs: Set<String> = []
    private var paid: [(name: String, amount: NSRegularExpression)] = []
    private var seen: [String: String] = [:]

    /// `mail`: the words of every mail and draft that waits for an answer.
    init(company: CompanyJSON, mail: [String]) {
        for doc in company["docs"]?.items ?? [] {
            for part in doc["b"]?.items ?? [] { hide(part[2]?.text) }
        }
        // Every brain, not only the one the pages show.
        for (_, brain) in company["brains"]?.fields.pairs ?? [] {
            for (_, thing) in brain["n"]?.fields.pairs ?? [] {
                for fact in thing[3]?.items ?? [] { hide(fact[0]?.text) }
            }
            for (_, old) in brain["before"]?.fields.pairs ?? [] {
                for fact in old.items { hide(fact[0]?.text) }
            }
            for answered in brain["qa"]?.items ?? [] { hide(answered[2]?.text) }
        }
        for text in mail { hide(text) }
        for renewal in company["renewals"]?.items ?? [] {
            let name = (renewal["n"]?.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !name.isEmpty, let price = renewal["a"]?.double, let amount = Self.amount(price) else { continue }
            paid.append((name, amount))
        }
    }

    /// The text without its private words, at most `max` long. `or` stands in when there is none.
    func callAsFunction(_ text: String?, _ max: Int, or: String = "") -> String {
        guard let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return or }
        let t = seen[text] ?? strip(text)
        seen[text] = t
        // Nothing readable is left: say something plain in its place.
        guard t.replacingOccurrences(of: Self.out, with: "").rangeOfCharacter(from: .alphanumerics) != nil else { return or.isEmpty ? "Private" : or }
        let whole = t as NSString
        guard whole.length > max else { return t }
        // Never through the middle of an emoji.
        let cut = whole.rangeOfComposedCharacterSequence(at: max - 1).location
        return whole.substring(to: cut).trimmingCharacters(in: .whitespaces) + "…"
    }

    /// For names and rules, which never carry an amount or a street address, whatever they are about.
    func strictly(_ text: String?, _ max: Int, or: String = "") -> String {
        self(text.map { Self.swap(Self.swap($0, Self.anyAmount, Self.out), Self.street, Self.out) }, max, or: or)
    }

    // MARK: Patterns

    private static let word = regex(#"[\p{L}\p{N}]+(?:['’.,][\p{L}\p{N}]+)*"#, anyCase: false)
    private static let picture = regex(#"data:[\w/+.-]+[;,]\S+"#)
    private static let link = regex(#"\bhttps?://\S+"#)
    private static let address = regex(#"[\w.+-]+@[\w-]+(?:\.[\w-]+)+"#)
    private static let money = regex(#"(?:[$€£]|\b(?:usd|eur|gbp)\s?)\s?\d[\d,.]*\d?|\b\d[\d,.]*\s?(?:usd|eur|gbp|dollars|euros|pounds)\b"#)
    /// Any amount of money, with its thousands or millions.
    private static let anyAmount = regex(#"(?:[$€£¥₹]|\b(?:usd|eur|gbp)\s?)\s?\d(?:[\d,.]*\d)?(?:\s?(?:k|m|bn|thousand|million|billion)\b)?|\b\d(?:[\d,.]*\d)?\s?(?:(?:k|m|bn|thousand|million|billion)\s)?(?:usd|eur|gbp|dollars?|euros?|pounds?)\b"#)
    /// A street address, by its number and its capitals.
    private static let street = regex(#"\b\d{1,5}[A-Za-z]?\s+(?:(?:\p{Lu}[\p{L}.'’-]*|\d+(?:st|nd|rd|th))\s+){1,4}(?:Street|St|Avenue|Ave|Road|Rd|Lane|Ln|Drive|Dr|Boulevard|Blvd|Highway|Hwy)\b\.?"#, anyCase: false)
    private static let spaces = regex(#"[\s\x{0B}\x{FEFF}]+"#)

    private static func regex(_ pattern: String, anyCase: Bool = true) -> NSRegularExpression {
        // These are constants, so a bad one fails the first test that runs, never quietly on a phone.
        try! NSRegularExpression(pattern: CompanyClean.webBounds(pattern), options: anyCase ? [.caseInsensitive] : [])
    }

    /// What a renewal costs, also as `14.50` and `1,200`.
    private static func amount(_ price: Double) -> NSRegularExpression? {
        guard price.isFinite, abs(price) < 1e15 else { return nil }
        let parts = (price == price.rounded() ? String(Int(price)) : String(price)).split(separator: ".").map(String.init)
        var whole = ""
        for (index, digit) in parts[0].enumerated() {
            if index > 0, (parts[0].count - index) % 3 == 0 { whole += ",?" }
            whole.append(digit)
        }
        let cents = parts.count > 1 ? "\\.\(parts[1])0*" : "(?:\\.0+)?"
        return try? NSRegularExpression(pattern: "(?<![\\d.,])\(whole)\(cents)(?![\\d,]|\\.\\d)")
    }

    private static func swap(_ text: String, _ regex: NSRegularExpression, _ with: String) -> String {
        regex.stringByReplacingMatches(in: text, range: NSRange(location: 0, length: (text as NSString).length), withTemplate: with)
    }

    // MARK: Quotes

    private static func words(_ text: String) -> [(word: String, range: NSRange)] {
        let whole = text as NSString
        return word.matches(in: text, range: NSRange(location: 0, length: whole.length)).map {
            (whole.substring(with: $0.range).lowercased().replacingOccurrences(of: "’", with: "'"), $0.range)
        }
    }

    private func hide(_ text: String?) {
        let w = Self.words(text ?? "").map(\.word)
        // One plain word is a name or a yes, not a fact anyone could read back.
        if w.count == 1, w[0].rangeOfCharacter(from: .decimalDigits) == nil { return }
        if !w.isEmpty, w.count < Self.run { runs.insert(w.joined(separator: " ")) }
        guard w.count >= Self.run else { return }
        for start in 0...(w.count - Self.run) { runs.insert(w[start..<(start + Self.run)].joined(separator: " ")) }
    }

    private func strip(_ raw: String) -> String {
        var t = Self.swap(raw, Self.picture, Self.out)
        t = Self.swap(t, Self.link, "a link")
        t = Self.swap(t, Self.address, Self.out)
        t = CompanyClean.clean(t, leaveOut: ["bank", "id", "pay", "health"])
        let low = t.lowercased()
        for renewal in paid where low.contains(renewal.name) {
            t = Self.swap(Self.swap(t, Self.money, Self.out), renewal.amount, Self.out)
        }
        let w = Self.words(t), whole = t as NSString
        var out = "", from = 0, i = 0
        while i < w.count {
            // The end of the longest private stretch that starts here, following quotes that run on.
            var to = -1, j = i
            while j < w.count, to < 0 ? j == i : j <= to {
                for n in stride(from: Self.run, to: 0, by: -1) where j + n <= w.count && j + n - 1 > to {
                    if runs.contains(w[j..<(j + n)].map(\.word).joined(separator: " ")) { to = j + n - 1 }
                }
                j += 1
            }
            guard to >= 0 else { i += 1; continue }
            out += whole.substring(with: NSRange(location: from, length: w[i].range.location - from)) + Self.out
            from = NSMaxRange(w[to].range)
            i = to + 1
        }
        return Self.swap(out + whole.substring(from: from), Self.spaces, " ").trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
