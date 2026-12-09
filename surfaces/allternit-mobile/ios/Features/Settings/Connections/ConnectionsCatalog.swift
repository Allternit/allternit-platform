import Foundation

// The client catalog for the connect kit: the parts of each connection that
// don't change per account (contract §2). It mirrors the web registry
// (allternit-ai `src/components/connect-kit/registry.ts`) id for id and copy
// for copy. Live state, availability and fallbacks come from the server.

enum ConnGroup: String, CaseIterable, Sendable {
    case brains, computers, phones, tools, voice, apps, channels

    var title: String {
        switch self {
        case .brains: return "Brains"
        case .computers: return "Computers"
        case .phones: return "Phones"
        case .tools: return "Coding tools"
        case .voice: return "Voice"
        case .apps: return "Apps"
        case .channels: return "Channels"
        }
    }

    /// SF Symbol for the category tile in the glass picker.
    var symbol: String {
        switch self {
        case .brains: return "brain"
        case .computers: return "desktopcomputer"
        case .phones: return "iphone"
        case .tools: return "chevron.left.forwardslash.chevron.right"
        case .voice: return "waveform"
        case .apps: return "square.grid.3x3"
        case .channels: return "bubble.left.and.bubble.right"
        }
    }

    var blurb: String {
        switch self {
        case .brains: return "The AI that thinks. Use a plan you already pay for, or ours."
        case .computers: return "Only needed when Allternit should click and type in apps for you."
        case .phones: return "Talk to Allternit from your phone, and let it use your phone."
        case .tools: return "Command-line agents. They run on a computer and use your plans."
        case .voice: return "Who speaks when Allternit talks back."
        case .apps: return "Mail, files and work apps Allternit can use for you."
        case .channels: return "Where people can message your bots."
        }
    }
}

enum ConnWay: String, Sendable {
    case oauth, code, paste, scan, install, pair, included
}

enum ConnRunsOn: String, Sendable {
    case server, runner, device, computer

    var copy: String {
        switch self {
        case .server: return "Works on any device"
        case .runner: return "Runs on Allternit · no computer needed"
        case .device: return "Saved on this device"
        case .computer: return "Needs your computer"
        }
    }
}

/// How the row's logo is drawn: an asset image, or an SF Symbol on a neutral tile.
enum ConnLogo: Sendable, Equatable {
    case asset(String)
    case symbol(String)
}

struct ConnEntry: Identifiable, Sendable, Equatable {
    let id: String
    let group: ConnGroup
    let name: String
    let logo: ConnLogo
    var blurb: String? = nil
    let ways: [ConnWay]
    var runsOn: ConnRunsOn = .server
    var isNew = false
    /// For keys: the vendor page where the person makes a key.
    var keyPage: String? = nil

    var mainWay: ConnWay { ways.first ?? .included }
}

/// One API key provider, offered inside "An API key".
struct ConnKeyProvider: Identifiable, Sendable, Equatable {
    let id: String
    let name: String
    let logo: ConnLogo
    let keyPage: String
}

enum ConnectionsCatalog {
    static let entries: [ConnEntry] = [
        // Brains
        ConnEntry(id: "allternit", group: .brains, name: "Allternit Cloud", logo: .asset("rtlogo-allternit-logo"), ways: [.included]),
        // iOS signs in to ChatGPT on the phone itself (contract §9.9): the
        // sign-in and the chat stay on this iPhone.
        ConnEntry(id: "chatgpt", group: .brains, name: "ChatGPT", logo: .asset("rtlogo-openai-logo"), blurb: "Plus or Pro plan", ways: [.oauth], runsOn: .device),
        ConnEntry(id: "claude", group: .brains, name: "Claude", logo: .asset("rtlogo-claude-logo"), blurb: "Pro or Max plan", ways: [.code], runsOn: .runner),
        // Bills the person's own Claude organization (CONTRACT-oauth-linked-billing Part B;
        // connections contract §10). Hidden until cloud-api sends an available row.
        ConnEntry(id: "claude-org", group: .brains, name: "Claude organization", logo: .asset("rtlogo-claude-logo"), blurb: "Bill your own Claude organization", ways: [.oauth], isNew: true),
        ConnEntry(id: "gemini", group: .brains, name: "Gemini", logo: .asset("rtlogo-gemini-logo"), blurb: "Free Google AI Studio key", ways: [.paste], isNew: true,
                  keyPage: "https://aistudio.google.com/apikey"),
        ConnEntry(id: "copilot", group: .brains, name: "GitHub Copilot", logo: .asset("rtlogo-copilot"), blurb: "Copilot Pro or Business", ways: [.oauth], isNew: true),
        ConnEntry(id: "grok", group: .brains, name: "Grok", logo: .asset("rtlogo-grok-logo"), blurb: "SuperGrok plan", ways: [.code], runsOn: .runner, isNew: true),
        ConnEntry(id: "kimi", group: .brains, name: "Kimi", logo: .asset("rtlogo-kimi-logo"), blurb: "Kimi plan", ways: [.code], runsOn: .runner),
        ConnEntry(id: "api-key", group: .brains, name: "An API key", logo: .symbol("key"), blurb: "OpenAI, Anthropic, Google, xAI, OpenRouter and more", ways: [.paste]),
        ConnEntry(id: "local", group: .brains, name: "Local brain", logo: .asset("rtlogo-ollama-logo"), blurb: "Runs offline on your own computer", ways: [.install], runsOn: .computer),

        // Computers
        ConnEntry(id: "cloud-computer", group: .computers, name: "Allternit Cloud computer", logo: .symbol("cloud"), ways: [.included]),
        ConnEntry(id: "this-mac", group: .computers, name: "Your Mac or PC", logo: .symbol("laptopcomputer"), blurb: "Lets Allternit use the apps on it", ways: [.install, .pair], runsOn: .computer),
        ConnEntry(id: "server", group: .computers, name: "Your own server", logo: .symbol("server.rack"), blurb: "A Linux machine you own", ways: [.pair], runsOn: .computer),

        // Phones
        ConnEntry(id: "phone", group: .phones, name: "Your phone", logo: .symbol("iphone"), blurb: "iPhone or Android", ways: [.scan], runsOn: .device),
        ConnEntry(id: "android-screen", group: .phones, name: "Android phone (screen share)", logo: .symbol("iphone"), blurb: "See and tap your Android from any device", ways: [.pair], isNew: true),
        ConnEntry(id: "phone-control", group: .phones, name: "Let your bots use this iPhone", logo: .symbol("hand.tap"), blurb: "Taps and types in your phone apps for you", ways: [.install], runsOn: .device),

        // Coding tools
        ConnEntry(id: "gizzi", group: .tools, name: "Gizzi Code", logo: .asset("rtlogo-gizzi"), ways: [.install], runsOn: .computer),
        ConnEntry(id: "claude-code", group: .tools, name: "Claude Code", logo: .asset("rtlogo-claude-logo"), ways: [.install, .code], runsOn: .computer),
        ConnEntry(id: "codex", group: .tools, name: "Codex", logo: .asset("rtlogo-openai-logo"), ways: [.install, .code], runsOn: .computer),
        ConnEntry(id: "gemini-cli", group: .tools, name: "Gemini CLI", logo: .asset("rtlogo-gemini-logo"), ways: [.install, .code], runsOn: .computer),
        ConnEntry(id: "cursor", group: .tools, name: "Cursor Agent", logo: .asset("rtlogo-cursor-agent"), ways: [.install, .code], runsOn: .computer),
        ConnEntry(id: "grok-cli", group: .tools, name: "Grok CLI", logo: .asset("rtlogo-grok-logo"), ways: [.install, .code], runsOn: .computer),
        ConnEntry(id: "kimi-cli", group: .tools, name: "Kimi CLI", logo: .asset("rtlogo-kimi-cli"), ways: [.install, .code], runsOn: .computer),

        // Voice
        ConnEntry(id: "openai-voice", group: .voice, name: "OpenAI", logo: .asset("applogo-openai"), blurb: "Realtime voice", ways: [.paste], runsOn: .device),
        ConnEntry(id: "elevenlabs", group: .voice, name: "ElevenLabs", logo: .asset("applogo-elevenlabs"), blurb: "Studio voices", ways: [.paste], runsOn: .device),

        // Apps
        ConnEntry(id: "gmail", group: .apps, name: "Gmail", logo: .asset("applogo-gmail"), ways: [.oauth]),
        ConnEntry(id: "drive", group: .apps, name: "Google Drive", logo: .asset("applogo-googledrive"), ways: [.oauth]),
        ConnEntry(id: "slack", group: .apps, name: "Slack", logo: .asset("applogo-slack"), ways: [.oauth]),
        ConnEntry(id: "github", group: .apps, name: "GitHub", logo: .asset("LogoGitHub"), ways: [.oauth]),
        ConnEntry(id: "notion", group: .apps, name: "Notion", logo: .asset("applogo-notion"), ways: [.oauth]),

        // Channels
        ConnEntry(id: "telegram", group: .channels, name: "Telegram", logo: .asset("applogo-telegram"), ways: [.oauth]),
        ConnEntry(id: "whatsapp", group: .channels, name: "WhatsApp", logo: .asset("applogo-whatsapp"), ways: [.oauth]),
        ConnEntry(id: "discord", group: .channels, name: "Discord", logo: .asset("applogo-discord"), ways: [.oauth]),
    ]

    /// Key providers behind "An API key" (cloud-api `user_inference_keys`).
    static let keyProviders: [ConnKeyProvider] = [
        ConnKeyProvider(id: "openai-key", name: "OpenAI", logo: .asset("rtlogo-openai-logo"), keyPage: "https://platform.openai.com/api-keys"),
        ConnKeyProvider(id: "anthropic-key", name: "Anthropic", logo: .asset("rtlogo-anthropic-logo"), keyPage: "https://console.anthropic.com/settings/keys"),
        ConnKeyProvider(id: "google-key", name: "Google AI Studio", logo: .asset("rtlogo-gemini-logo"), keyPage: "https://aistudio.google.com/apikey"),
        ConnKeyProvider(id: "xai-key", name: "xAI", logo: .asset("rtlogo-xai-logo"), keyPage: "https://console.x.ai"),
        ConnKeyProvider(id: "openrouter-key", name: "OpenRouter", logo: .asset("rtlogo-openrouter"), keyPage: "https://openrouter.ai/settings/keys"),
        ConnKeyProvider(id: "groq-key", name: "Groq", logo: .asset("rtlogo-groq-logo"), keyPage: "https://console.groq.com/keys"),
        ConnKeyProvider(id: "deepseek-key", name: "DeepSeek", logo: .asset("rtlogo-deepseek-logo"), keyPage: "https://platform.deepseek.com/api_keys"),
        ConnKeyProvider(id: "kimi-key", name: "Kimi (Moonshot)", logo: .asset("rtlogo-kimi-logo"), keyPage: "https://platform.moonshot.ai/console/api-keys"),
        ConnKeyProvider(id: "together-key", name: "Together", logo: .asset("rtlogo-togetherai-logo"), keyPage: "https://api.together.ai/settings/api-keys"),
        ConnKeyProvider(id: "fireworks-key", name: "Fireworks", logo: .symbol("key"), keyPage: "https://fireworks.ai/account/api-keys"),
        ConnKeyProvider(id: "deepinfra-key", name: "DeepInfra", logo: .symbol("key"), keyPage: "https://deepinfra.com/dash/api_keys"),
    ]

    static func entry(_ id: String) -> ConnEntry? { entries.first { $0.id == id } }
    static func keyProvider(_ id: String) -> ConnKeyProvider? { keyProviders.first { $0.id == id } }

    /// Every id the app knows (rows plus key providers); the server's other ids are ignored.
    static let knownIds: Set<String> = Set(entries.map(\.id)).union(keyProviders.map(\.id))

    /// Plan rows that sign in on an Allternit runner box (contract §9.1). On
    /// iOS `chatgpt` signs in on the phone instead (§9.9).
    static let runnerIds: Set<String> = ["claude", "grok", "kimi"]

    /// The key sheet "Use a key instead" opens for a plan row.
    static func keyFallback(_ id: String) -> String {
        switch id {
        case "claude": return "anthropic-key"
        case "chatgpt": return "openai-key"
        case "grok": return "xai-key"
        case "kimi": return "kimi-key"
        default: return "api-key"
        }
    }

    /// The coding tools whose sign-in runs on a computer (contract §4, runtime CLI logins).
    static let cliLoginIds: Set<String> = ["claude-code", "codex", "gemini-cli", "cursor", "grok-cli", "kimi-cli"]

    /// What a row shows when the server hasn't answered for it (contract §3:
    /// missing ids fall back to the catalog with `state: off`). Rows that can
    /// never work without the server's say-so start unavailable, so a stale
    /// or offline app never shows a Connect button that fails.
    static func fallbackRow(_ id: String, computerOnline: Bool) -> ConnectionWire {
        switch id {
        case "claude":
            return ConnectionWire(id: id, reasonCode: "not_available_yet", available: false,
                                  unavailableReason: "Not available yet. Use a key for now.", fallbacks: ["anthropic-key"])
        case "grok":
            return ConnectionWire(id: id, reasonCode: "not_available_yet", available: false,
                                  unavailableReason: "Not available yet. Use a key for now.", fallbacks: ["xai-key"])
        case "kimi":
            return ConnectionWire(id: id, reasonCode: "not_available_yet", available: false,
                                  unavailableReason: "Not available yet. Use a key for now.", fallbacks: ["kimi-key"])
        case "claude-org":
            return ConnectionWire(id: id, reasonCode: "not_available_yet", available: false, unavailableReason: "Not available yet.")
        case "copilot":
            return ConnectionWire(id: id, available: false, unavailableReason: "Coming soon.", fallbacks: ["github"])
        case "chatgpt":
            // Signs in on this iPhone, so it never waits for a computer or the server.
            return ConnectionWire(id: id)
        case "local", "gizzi", "claude-code", "codex", "gemini-cli", "cursor", "grok-cli", "kimi-cli":
            return computerOnline
                ? ConnectionWire(id: id)
                : ConnectionWire(id: id, reasonCode: "no_computer", available: false, unavailableReason: "Runs on a computer.", fallbacks: ["this-mac"])
        default:
            return ConnectionWire(id: id)
        }
    }

    /// Contract §5: the plain text for each reason code.
    static func reasonText(_ code: String?, name: String) -> String? {
        switch code {
        case "login_expired": return "Sign-in expired"
        case "key_rejected": return "The key was rejected"
        case "vendor_limited": return "\(name) plan not active or limit used up"
        case "no_computer": return "Needs your own computer for now"
        case "not_available_yet": return "Not available yet"
        case "org_not_eligible": return "Your Claude organization can't be billed. It must pay Anthropic directly."
        case "spend_limit_reached": return "Your Claude organization's spend limit is reached"
        case "disconnected": return "Your Claude organization is disconnected"
        case "relink_needed": return "Link your Claude organization again"
        case "computer_offline": return "Your computer is offline"
        case "could_not_start": return "Could not start. Try again"
        case "update_app": return "Update the app to connect this plan."
        case "runner_busy": return "Busy. Try again"
        case "usage_limit": return "\(name) limit reached"
        default: return nil
        }
    }

    /// Where a person raises their organization's spend limit at Anthropic.
    static let claudeLinkedPlatformsURL = URL(string: "https://platform.claude.com/linked-platforms")!

    /// The one-line note under the unlinked Claude organization row.
    static let claudeOrgNote = "Needs the Admin or Billing role. Your org must pay Anthropic directly."

    /// The button text for a fallback id.
    static func fallbackLabel(_ id: String) -> String {
        if id == "this-mac" { return "Add a computer" }
        if id == "cloud-computer" { return "See plans" }
        if id == "api-key" || id.hasSuffix("-key") { return "Use a key" }
        if let e = entry(id) { return "Use \(e.name)" }
        return "Other way"
    }
}
