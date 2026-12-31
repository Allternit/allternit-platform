import { afterEach, describe, expect, test } from "bun:test"
import path from "node:path"
import * as BotTurn from "@/runtime/bots/bot-turn"
import { composeTurnSystem, headerParts } from "@/runtime/session/system-header"
import { SystemPrompt } from "@/runtime/session/system"
import { cliAdapterArgv } from "@/runtime/drivers/local-cli-driver"

const PERSONA = "# Bot identity\n\nYou are A://, Eoj's main bot."
const claudeModel = { api: { id: "claude-sonnet-4-5" }, providerID: "anthropic" } as any

async function turnPrompt(opts: { bot?: BotTurn.BotTurnInfo; userSystem?: string }) {
  const loaded: string[] = []
  const system = await composeTurnSystem({
    userSystem: opts.userSystem,
    bot: opts.bot,
    environment: () => ["<env>Working directory: /w</env>"],
    instructions: () => {
      loaded.push("instructions")
      return ["Instructions from: /Users/x/.claude/CLAUDE.md\n- my name is Eoj"]
    },
    workspace: () => {
      loaded.push("workspace")
      return ["# Identity\nfrom ~/.gizzi"]
    },
    mcpInstructions: () => {
      loaded.push("mcpInstructions")
      return ["# MCP Server Instructions\n\n## github\nUse search_code first."]
    },
    scratchpad: "scratchpad note",
  })
  const header = headerParts({
    bot: opts.bot,
    provider: () => SystemPrompt.provider(claudeModel),
    botGuidance: () => SystemPrompt.bot(),
    system,
  }).join("\n")
  return { header, loaded }
}

const bot: BotTurn.BotTurnInfo = { id: "agent-1", name: "A://" }

afterEach(() => BotTurn.reset())

describe("bot turn system prompt", () => {
  test("starts with the bot persona and has no Allternit Shell identity", async () => {
    const { header, loaded } = await turnPrompt({ bot, userSystem: `+${PERSONA}` })
    expect(header.startsWith(PERSONA)).toBe(true)
    expect(header).not.toContain("Allternit Shell")
    expect(header).not.toContain("allternit-shell")
    expect(header).toContain("# Operating guidance")
    // no personal instruction files or ~/.gizzi identity are even read
    expect(loaded).toEqual([])
    expect(header).not.toContain(".claude/CLAUDE.md")
    expect(header).not.toContain("from ~/.gizzi")
  })

  test("the bot header never carries a coding-agent identity, in any mode", () => {
    for (const mode of [undefined, "plan", "build"] as const) {
      const text = SystemPrompt.bot(mode).join("\n")
      expect(text).not.toMatch(/Allternit Shell|allternit-shell|coding agent/i)
    }
  })

  test("non-bot sessions: provider header first, instructions loaded, + text last", async () => {
    const { header, loaded } = await turnPrompt({ userSystem: "+standing instructions" })
    // No surface (gizzi CLI) gets the Gizzi Code stack.
    expect(header.startsWith("You are Gizzi Code, Allternit's coding agent.")).toBe(true)
    expect(loaded).toEqual(["instructions", "workspace", "mcpInstructions"])
    expect(header).toContain("my name is Eoj")
    expect(header.trimEnd().endsWith("standing instructions")).toBe(true)
    expect(header).not.toContain("# Operating guidance")
  })

  test("a full (non +) system override still replaces everything for both", async () => {
    const plain = await turnPrompt({ userSystem: "ONLY THIS" })
    expect(plain.header.endsWith("ONLY THIS")).toBe(true)
    const botOverride = await turnPrompt({ bot, userSystem: "ONLY THIS" })
    expect(botOverride.header.startsWith("ONLY THIS")).toBe(true)
    expect(botOverride.header).not.toContain("Allternit Shell")
  })
})

describe("bot marker resolution", () => {
  test("newest user message marker wins and sticks for the session", () => {
    const msgs = [
      { info: { role: "user", bot } },
      { info: { role: "assistant" } },
      { info: { role: "user" } }, // synthetic follow-up without a marker
    ]
    expect(BotTurn.resolve("ses_1", msgs)?.id).toBe("agent-1")
    expect(BotTurn.resolve("ses_1", [{ info: { role: "user" } }])?.id).toBe("agent-1")
    expect(BotTurn.resolve("ses_2", [{ info: { role: "user" } }])).toBeUndefined()
  })
})

describe("bot skills", () => {
  const home = "/Users/x"
  test("personal and project skills are hidden; builtin and app-managed stay", () => {
    expect(BotTurn.skillVisibleToBot({ location: path.join(home, ".claude/skills/weekly-review/SKILL.md"), source: "user" }, home)).toBe(false)
    expect(BotTurn.skillVisibleToBot({ location: path.join(home, ".agents/skills/x/SKILL.md"), source: "user" }, home)).toBe(false)
    expect(BotTurn.skillVisibleToBot({ location: "/repo/.claude/skills/x/SKILL.md", source: "project" }, home)).toBe(false)
    expect(BotTurn.skillVisibleToBot({ location: "builtin://pdf", builtin: true }, home)).toBe(true)
    expect(BotTurn.skillVisibleToBot({ location: path.join(home, ".allternit/skills/x/SKILL.md"), source: "user" }, home)).toBe(true)
  })
})

describe("claude-cli bot spawn args", () => {
  const mcp = { name: "allternit", url: "http://127.0.0.1:1/mcp", headers: {} }
  const argv = (ctx: Record<string, unknown>) =>
    cliAdapterArgv("claude-cli", ["claude"], "hi", { taskId: "t1", systemPrompt: `${PERSONA}\n\nmore`, mcp, ...ctx })
  const after = (args: string[], flag: string) => args[args.indexOf(flag) + 1]

  test("normal sessions keep today's flags", () => {
    const args = argv({})
    expect(after(args, "--permission-mode")).toBe("bypassPermissions")
    expect(args).toContain("--append-system-prompt")
    expect(args).not.toContain("--setting-sources")
    expect(args).not.toContain("--system-prompt")
  })

  test("a code bot's run_code goes over the bridge, never as Claude's Bash or a raw name", () => {
    const codeBot: BotTurn.BotTurnInfo = { id: "agent-code", allowedTools: ["file_read", "run_code"] }
    const allowed = after(argv({ bot: codeBot }), "--allowedTools") ?? ""
    expect(allowed.split(",")).not.toContain("run_code")
    expect(allowed.split(",")).not.toContain("Bash")
    expect(allowed).toContain("Read")
  })

  test("a gated bot is isolated, gets its allowlist and no bypassPermissions", () => {
    const gatedBot: BotTurn.BotTurnInfo = {
      id: "agent-1",
      allowedTools: ["web_search", "file_read", "code_execution"],
      askTools: ["code_execution"],
      gated: true,
    }
    const args = argv({ bot: gatedBot })
    expect(args).not.toContain("bypassPermissions")
    expect(after(args, "--setting-sources")).toBe("")
    expect(args).toContain("--disable-slash-commands")
    expect(args).toContain("--strict-mcp-config")
    expect(after(args, "--permission-mode")).toBe("default")
    expect(after(args, "--permission-prompt-tool")).toBe("stdio")
    const allowed = after(args, "--allowedTools").split(",")
    expect(allowed).toEqual(expect.arrayContaining(["WebSearch", "Read", "Glob", "Grep", "mcp__allternit"]))
    // ask-each-time tools are not pre-approved
    expect(allowed).not.toContain("Bash")
    // the persona is appended: Claude Code's own prompt stays (D10)
    expect(after(args, "--append-system-prompt").startsWith(PERSONA)).toBe(true)
    expect(args).not.toContain("--system-prompt")
  })

  test("a bot with no allowlist asks for anything beyond reading, still isolated", () => {
    const args = argv({ bot: { id: "agent-2" } })
    expect(args).not.toContain("bypassPermissions")
    expect(after(args, "--permission-mode")).toBe("default")
    expect(after(args, "--permission-prompt-tool")).toBe("stdio")
    expect(after(args, "--setting-sources")).toBe("")
    expect(args).toContain("--disable-slash-commands")
    const allowed = after(args, "--allowedTools").split(",")
    expect(allowed).toEqual(expect.arrayContaining(["Read", "Glob", "Grep", "WebSearch", "mcp__allternit"]))
    for (const risky of ["Bash", "Write", "Edit", "WebFetch"]) expect(allowed).not.toContain(risky)
  })

  test("GIZZI_BOT_BYPASS_PERMISSIONS=1 restores the old behavior for unrestricted bots only", () => {
    process.env.GIZZI_BOT_BYPASS_PERMISSIONS = "1"
    try {
      expect(after(argv({ bot: { id: "agent-2" } }), "--permission-mode")).toBe("bypassPermissions")
      expect(after(argv({ bot: { id: "agent-1", allowedTools: ["file_read"] } }), "--permission-mode")).toBe("default")
    } finally {
      delete process.env.GIZZI_BOT_BYPASS_PERMISSIONS
    }
  })
})

describe("claude-cli bot tool decisions", () => {
  test("allowlisted → allow, ask-each-time → ask, unlisted → deny (or ask when gated)", () => {
    const b: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["web_search"], askTools: ["code_execution"] }
    expect(BotTurn.claudeToolDecision(b, "WebSearch", "allternit")).toBe("allow")
    expect(BotTurn.claudeToolDecision(b, "mcp__allternit__pane_doc", "allternit")).toBe("allow")
    expect(BotTurn.claudeToolDecision(b, "Bash", "allternit")).toBe("ask")
    expect(BotTurn.claudeToolDecision(b, "Write", "allternit")).toBe("deny")
    expect(BotTurn.claudeToolDecision({ ...b, gated: true }, "Write", "allternit")).toBe("ask")
    expect(BotTurn.deniedMessage({ id: "a", name: "A://" }, "Write")).toContain("A://'s allowed tools")
  })
})

describe("the account's blocked tools (Tool permissions)", () => {
  const mcp = { name: "allternit", url: "http://127.0.0.1:1/mcp", headers: {} }
  const argv = (ctx: Record<string, unknown>) => cliAdapterArgv("claude-cli", ["claude"], "hi", { taskId: "t1", mcp, ...ctx })
  const after = (args: string[], flag: string) => args[args.indexOf(flag) + 1]
  const send = "mcp__proxy__gmail__send_email"

  test("a blocked tool on a bot's allowlist is refused, before ask-each-time and gates", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", allowedTools: [send, "web_search"], askTools: [send], gated: true, blockedTools: [send] }
    expect(BotTurn.claudeToolDecision(bot, send, "allternit")).toBe("deny")
    expect(BotTurn.deniedMessage(bot, send)).toContain("Blocked in your tool permissions")
    // The rest of the allowlist is untouched.
    expect(BotTurn.claudeToolDecision(bot, "WebSearch", "allternit")).toBe("allow")
  })

  test("the mcp__ prefix allow does not cover a blocked bridge tool", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["file_read"], blockedTools: ["mcp__allternit__run_code"] }
    expect(BotTurn.claudeToolDecision(bot, "mcp__allternit__run_code", "allternit")).toBe("deny")
    expect(BotTurn.claudeToolDecision(bot, "mcp__allternit__glance", "allternit")).toBe("allow")
  })

  test("a blocked tool never reaches --allowedTools and goes to --disallowedTools", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", allowedTools: [send, "file_read"], blockedTools: [send, "execute_action:gmail:send_email"] }
    expect(BotTurn.claudePreapproved(bot, "allternit")).not.toContain(send)
    const args = argv({ bot })
    expect(after(args, "--allowedTools").split(",")).not.toContain(send)
    expect(after(args, "--allowedTools").split(",")).toContain("Read")
    const disallowed = after(args, "--disallowedTools").split(",")
    expect(disallowed).toEqual(expect.arrayContaining(["AskUserQuestion", send]))
    // Not a Claude tool name: gizzi's own gate matches it on the call's input.
    expect(disallowed).not.toContain("execute_action:gmail:send_email")
    expect(args.filter((a) => a === "--disallowedTools")).toHaveLength(1)
  })

  test("a blocked read-only tool leaves an unrestricted bot's free set", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", blockedTools: ["WebSearch"] }
    expect(BotTurn.claudePreapproved(bot, "allternit")).not.toContain("WebSearch")
    expect(BotTurn.claudeToolDecision(bot, "WebSearch", "allternit")).toBe("deny")
  })

  test("the execute_action form is matched on the call's input", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["mcp__connectors"], blockedTools: ["execute_action:gmail:send_email"] }
    const tool = "mcp__connectors__execute_action"
    expect(BotTurn.claudeToolDecision(bot, tool, "allternit", { actionId: "gmail.send_email", input: {} })).toBe("deny")
    expect(BotTurn.claudeToolDecision(bot, tool, "allternit", { actionId: "gmail.search", input: {} })).toBe("allow")
  })

  test("a bot the account blocks tools for never runs with the legacy bypass", () => {
    process.env.GIZZI_BOT_BYPASS_PERMISSIONS = "1"
    try {
      expect(after(argv({ bot: { id: "b", blockedTools: [send] } }), "--permission-mode")).toBe("default")
    } finally {
      delete process.env.GIZZI_BOT_BYPASS_PERMISSIONS
    }
  })

  test("a normal session's pushed list goes to --disallowedTools", () => {
    const args = argv({ blockedTools: [send] })
    expect(after(args, "--permission-mode")).toBe("bypassPermissions")
    expect(after(args, "--disallowedTools").split(",")).toEqual(["AskUserQuestion", send])
  })

  test("no blockedTools gives no change", () => {
    const bot: BotTurn.BotTurnInfo = { id: "a", allowedTools: [send, "web_search"], askTools: ["web_search"] }
    expect(BotTurn.claudePreapproved(bot, "allternit")).toEqual([send, "mcp__allternit"])
    expect(BotTurn.claudeToolDecision(bot, send, "allternit")).toBe("allow")
    expect(BotTurn.claudeToolDecision(bot, "WebSearch", "allternit")).toBe("ask")
    // A bot never sees or messages the user's other Claude sessions; message_agent is its way to other bots.
    expect(after(argv({ bot }), "--disallowedTools")).toBe("AskUserQuestion,ListAgents,SendMessage")
    expect(after(argv({}), "--disallowedTools")).toBe("AskUserQuestion")
  })
})

describe("MCP server instructions in the turn system", () => {
  test("a normal turn carries them after the workspace identity, before the scratchpad", async () => {
    const { header, loaded } = await turnPrompt({})
    expect(loaded).toContain("mcpInstructions")
    const at = header.indexOf("# MCP Server Instructions")
    expect(at).toBeGreaterThan(header.indexOf("# Identity"))
    expect(at).toBeLessThan(header.indexOf("scratchpad note"))
  })

  test("a bot turn does not load them", async () => {
    const { header, loaded } = await turnPrompt({ bot, userSystem: `+${PERSONA}` })
    expect(loaded).not.toContain("mcpInstructions")
    expect(header).not.toContain("# MCP Server Instructions")
  })
})

describe("tool decisions for a bot with no allowlist", () => {
  const bot: BotTurn.BotTurnInfo = { id: "agent-2" }
  test("reads run, everything else asks a person, nothing is silently refused", () => {
    for (const t of ["Read", "Grep", "WebSearch"]) expect(BotTurn.claudeToolDecision(bot, t, "allternit")).toBe("allow")
    expect(BotTurn.claudeToolDecision(bot, "mcp__allternit__memory", "allternit")).toBe("allow")
    for (const t of ["Bash", "Write", "Edit", "WebFetch", "mcp__other__x"]) expect(BotTurn.claudeToolDecision(bot, t, "allternit")).toBe("ask")
  })
  test("a restricted bot still refuses tools outside its allowlist", () => {
    expect(BotTurn.claudeToolDecision({ id: "a", allowedTools: ["file_read"] }, "Bash")).toBe("deny")
  })
})

describe("bot connector lists (Capabilities page)", () => {
  test("a catalog connector off for the bot is refused; no list allows all", () => {
    const bot = { id: "b1", allowedConnectors: ["github"] }
    expect(BotTurn.connectorOnForBot(bot, "GitHub")).toBe(true)
    expect(BotTurn.connectorOnForBot(bot, "slack")).toBe(false)
    expect(BotTurn.connectorOnForBot({ id: "b2" }, "slack")).toBe(true)
  })
  test("an MCP connector off for the bot is not offered; tools with no connector stay", () => {
    const bot = { id: "b1", allowedMcp: ["conn-1"] }
    expect(BotTurn.mcpOnForBot(bot, "conn-1")).toBe(true)
    expect(BotTurn.mcpOnForBot(bot, "conn-2")).toBe(false)
    expect(BotTurn.mcpOnForBot(bot, undefined)).toBe(true)
    expect(BotTurn.mcpOnForBot(undefined, "conn-2")).toBe(true)
  })
})

describe("bot permission level (permissionLevel on the marker)", () => {
  const mcp = { name: "allternit", url: "http://127.0.0.1:1/mcp", headers: {} }
  const argv = (b: BotTurn.BotTurnInfo) => cliAdapterArgv("claude-cli", ["claude"], "hi", { taskId: "t1", systemPrompt: PERSONA, mcp, bot: b })
  const after = (args: string[], flag: string) => args[args.indexOf(flag) + 1]
  const decide = (b: BotTurn.BotTurnInfo, tool: string, input?: unknown) => BotTurn.claudeToolDecision(b, tool, "allternit", input)

  test("the marker keeps permissionLevel; absent or unknown reads as low_risk", () => {
    expect(BotTurn.BotTurnInfo.parse({ id: "a", permissionLevel: "all" }).permissionLevel).toBe("all")
    // An unknown value never fails the marker (that would drop the bot's restrictions).
    expect(BotTurn.BotTurnInfo.safeParse({ id: "a", permissionLevel: "sometimes" }).success).toBe(true)
    expect(BotTurn.permissionLevel({ id: "a" })).toBe("low_risk")
    expect(BotTurn.permissionLevel({ id: "a", permissionLevel: "sometimes" })).toBe("low_risk")
    expect(BotTurn.permissionLevel({ id: "a", permissionLevel: "ask" })).toBe("ask")
  })

  test("low_risk stored gives exactly today's flags and decisions", () => {
    for (const base of [{ id: "a" }, { id: "a", allowedTools: ["web_search"], askTools: ["code_execution"] }, { id: "a", allowedTools: ["file_read"], gated: true }] as BotTurn.BotTurnInfo[]) {
      const low = { ...base, permissionLevel: "low_risk" }
      expect(argv(low)).toEqual(argv(base))
      expect(argv(low)).not.toContain("--settings")
      for (const tool of ["Read", "WebSearch", "Bash", "Write", "WebFetch", "mcp__allternit__memory", "mcp__other__x", "TodoWrite"]) {
        expect(decide(low, tool, { command: "rm -rf build" })).toBe(decide(base, tool, { command: "rm -rf build" }))
      }
    }
  })

  test("ask: nothing but TodoWrite is pre-approved, and ask rules cover reads, the allowlist and the bridge", () => {
    const b: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["web_search", "file_read"], askTools: ["web_search", "file_read"], gated: true, permissionLevel: "ask" }
    const args = argv(b)
    expect(after(args, "--permission-mode")).toBe("default")
    expect(after(args, "--permission-prompt-tool")).toBe("stdio")
    expect(after(args, "--allowedTools")).toBe("TodoWrite")
    const ask: string[] = JSON.parse(after(args, "--settings")).permissions.ask
    expect(ask).toEqual(expect.arrayContaining(["Read", "Glob", "Grep", "LS", "WebSearch", "mcp__allternit"]))
    expect(ask).not.toContain("TodoWrite")
    // flag settings only: user/project/local settings stay out
    expect(after(args, "--setting-sources")).toBe("")
  })

  test("ask: every tool asks, gizzi's bridge tools and the read set included", () => {
    const unrestricted: BotTurn.BotTurnInfo = { id: "a", permissionLevel: "ask" }
    for (const tool of ["Read", "Glob", "Grep", "LS", "NotebookRead", "WebSearch", "Bash", "Write", "WebFetch", "mcp__allternit__memory", "mcp__allternit__run_code", "mcp__other__x"]) {
      expect(decide(unrestricted, tool)).toBe("ask")
    }
    expect(decide(unrestricted, "TodoWrite")).toBe("allow")
    // As the server sends it: allowlist in askTools, gated.
    const marked: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["web_search"], askTools: ["web_search"], gated: true, permissionLevel: "ask" }
    expect(decide(marked, "WebSearch")).toBe("ask")
    expect(decide(marked, "mcp__allternit__pane_doc")).toBe("ask")
    expect(decide(marked, "Write")).toBe("ask")
  })

  test("ask: blocked stays refused, an ungated restricted bot still refuses off-list tools, no legacy bypass", () => {
    const b: BotTurn.BotTurnInfo = { id: "a", allowedTools: ["file_read"], blockedTools: ["mcp__allternit__memory"], permissionLevel: "ask" }
    expect(decide(b, "mcp__allternit__memory")).toBe("deny")
    expect(decide(b, "Read")).toBe("ask")
    expect(decide(b, "Bash")).toBe("deny")
    expect(JSON.parse(after(argv(b), "--settings")).permissions.ask).not.toContain("mcp__allternit__memory")
    process.env.GIZZI_BOT_BYPASS_PERMISSIONS = "1"
    try {
      expect(after(argv({ id: "a", permissionLevel: "ask" }), "--permission-mode")).toBe("default")
    } finally {
      delete process.env.GIZZI_BOT_BYPASS_PERMISSIONS
    }
  })

  test("all: what low_risk sends to a person runs, the same pre-approved set, no ask rules", () => {
    const b: BotTurn.BotTurnInfo = { id: "a", permissionLevel: "all" }
    expect(after(argv(b), "--allowedTools")).toBe(after(argv({ id: "a" }), "--allowedTools"))
    expect(argv(b)).not.toContain("--settings")
    expect(decide(b, "Read")).toBe("allow")
    expect(decide(b, "mcp__allternit__memory")).toBe("allow")
    expect(decide(b, "Bash", { command: "ls -la" })).toBe("allow")
    expect(decide(b, "Write", { file_path: "/w/notes.md", content: "hello" })).toBe("allow")
    expect(decide(b, "WebFetch", { url: "https://example.com" })).toBe("allow")
    expect(decide({ ...b, gated: true, allowedTools: ["file_read"] }, "Write", { file_path: "/w/a.md", content: "x" })).toBe("allow")
  })

  test("all: risky calls still ask, hand_off is refused, the person's own choices hold", () => {
    const b: BotTurn.BotTurnInfo = { id: "a", permissionLevel: "all" }
    // deletes (shell)
    expect(decide(b, "Bash", { command: "rm notes.md" })).toBe("ask")
    // publish / deploy by shell
    expect(decide(b, "Bash", { command: "git push origin main" })).toBe("ask")
    // money / credentials / sign / send by tool name
    expect(decide(b, "mcp__stripe__create_payment")).toBe("ask")
    expect(decide(b, "mcp__vault__get_secret")).toBe("ask")
    expect(decide(b, "mcp__docusign__sign_envelope")).toBe("ask")
    expect(decide(b, "mcp__gmail__send_email")).toBe("ask")
    // a credential file
    expect(decide(b, "Write", { file_path: "/w/.env", content: "X=1" })).toBe("ask")
    // the floor never runs
    expect(decide(b, "Bash", { command: "rm -rf /" })).toBe("deny")
    expect(BotTurn.deniedMessage(b, "Bash", { command: "rm -rf /" })).toContain("No permission level allows it")
    // ask-each-time and blocked tools keep their answer
    expect(decide({ ...b, askTools: ["code_execution"] }, "Bash", { command: "ls" })).toBe("ask")
    expect(decide({ ...b, blockedTools: ["WebFetch"] }, "WebFetch")).toBe("deny")
    // a tool low_risk refuses (restricted, ungated, off the list) stays refused
    expect(decide({ ...b, allowedTools: ["file_read"] }, "Bash", { command: "ls" })).toBe("deny")
  })
})
