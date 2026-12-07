/**
 * Bot turns: a session turn that runs as one of the user's platform bots
 * (allternit-api marks it with `bot` on the /v1/session/:id/message body).
 *
 * A bot turn is the bot, not the coding agent and not the user's own Claude
 * Code / gizzi setup:
 *
 * - Identity: the bot's persona leads the system prompt and the base header
 *   (chat or Gizzi Code identity) is replaced by neutral operating guidance,
 *   the shared safety block and, on chat surfaces, the capabilities block
 *   (SystemPrompt.bot; see `system-header.ts`).
 * - Instructions: no personal instruction files. The user's ~/.claude/CLAUDE.md,
 *   ~/.gizzi/* identity and legacy prompts, and CLAUDE.md / AGENTS.md /
 *   GIZZI.md found by walking up from the session folder are not loaded. The
 *   bot's own workspace files (SOUL.md, AGENTS.md… in its agent workspace)
 *   arrive in the persona text allternit-api composes.
 * - Skills: no personal skills (~/.claude/skills, ~/.agents/skills,
 *   ~/.openclaw/skills, project .claude/skills).
 * - Claude CLI brain: settings isolation (`--setting-sources ""`,
 *   `--disable-slash-commands`, `--strict-mcp-config`), the persona appended
 *   to Claude Code's own system prompt (`--append-system-prompt`), and the
 *   bot's tool allowlist / approval gates instead of `bypassPermissions`.
 *
 * This module is dependency-light on purpose (zod plus the pure guard
 * modules: blocked-tools, action-classes, catastrophic) so the policy can be
 * unit tested without the runtime.
 */
import os from "node:os"
import path from "node:path"
import z from "zod/v4"
import { BlockedTools } from "@/runtime/tools/guard/blocked-tools"
import { ActionClasses } from "@/runtime/tools/guard/permission/action-classes"
import { Catastrophic } from "@/runtime/tools/guard/permission/catastrophic"

/**
 * A bot's permission level (allternit-api PUT /bots/:id/abilities, sent on
 * the marker as `permissionLevel`):
 *
 * - `ask`: every tool call asks a person, gizzi's bridge tools and the
 *   read/search set included. Only PERMISSION_LEVEL_ASK_EXEMPT runs on its own.
 * - `low_risk` (also absent or unknown): today's rules, unchanged.
 * - `all`: what `low_risk` sends to a person runs without asking, except a
 *   call ActionClasses rates above `free` (money, credentials, permanent
 *   deletes, signing, access, send/upload/publish/deploy) or a shell command
 *   that deletes files: those still ask, and `hand_off` is refused.
 */
export const PERMISSION_LEVELS = ["ask", "low_risk", "all"] as const
export type PermissionLevel = (typeof PERMISSION_LEVELS)[number]

export const BotTurnInfo = z.object({
  /** Platform agent id of the bot. */
  id: z.string().min(1),
  /** Display name (logs only). */
  name: z.string().optional(),
  /**
   * The bot's tool allowlist (`agents.allowed_tools`): platform tool ids
   * (web_search, file_read, …) or vendor tool names (Bash, mcp__x__y).
   * Empty/absent = no allowlist configured.
   */
  allowedTools: z.array(z.string()).optional(),
  /** The bot's skill list from its Skills page; absent or empty means every skill it can see. */
  allowedSkills: z.array(z.string()).optional(),
  /** Catalog connectors (app ids, e.g. "github") from its Capabilities page; absent or empty means all. */
  allowedConnectors: z.array(z.string()).optional(),
  /** The user's MCP connectors (ids) from its Capabilities page; absent or empty means all. */
  allowedMcp: z.array(z.string()).optional(),
  /** Tools a person approves each time (`tool_permissions` = always_ask). */
  askTools: z.array(z.string()).optional(),
  /**
   * Tools the account blocks (Settings > Connections > Tool permissions), in
   * the runtime's name forms (see BlockedTools). Block wins over the
   * allowlist, ask-each-time and approval gates. Absent = nothing blocked.
   */
  blockedTools: z.array(z.string()).optional(),
  /**
   * The bot has approval gates (template `config.approvals`): a tool outside
   * its allowlist goes to the app's approval flow instead of being refused.
   */
  gated: z.boolean().optional(),
  /**
   * The bot's permission level: ask | low_risk | all (see PERMISSION_LEVELS).
   * A plain string so an unknown value never fails the whole marker (which
   * would drop the bot's restrictions); `permissionLevel()` reads anything
   * but `ask` / `all` as `low_risk`.
   */
  permissionLevel: z.string().optional(),
  /** The bot's own account for its CLI brain (cli_accounts id); absent = the user's default. */
  cliAccountId: z.string().optional(),
  /** The bot's own account for its subscription brain (gateway account id); absent = the user's default. */
  subsAccountId: z.string().optional(),
})
export type BotTurnInfo = z.infer<typeof BotTurnInfo>

/* -------------------------------------------------------------------------- */
/* Per-session registry                                                       */
/* -------------------------------------------------------------------------- */

// A session is a bot's session for its whole life; the marker is sticky so
// synthetic follow-up turns (background task results, queued messages) stay
// bot turns. Lives in memory; `resolve` re-derives it from stored messages
// after a restart.
const active = new Map<string, BotTurnInfo>()

export function mark(sessionID: string, bot: BotTurnInfo | undefined): void {
  if (!sessionID || !bot) return
  active.set(sessionID, bot)
}

export function get(sessionID: string | undefined): BotTurnInfo | undefined {
  return sessionID ? active.get(sessionID) : undefined
}

/** Test hook. */
export function reset(): void {
  active.clear()
}

/**
 * The bot this session's turn runs as: the newest user message carrying a
 * `bot` marker, else the registry. Records the result in the registry.
 */
export function resolve(
  sessionID: string,
  messages: ReadonlyArray<{ info?: unknown }>,
): BotTurnInfo | undefined {
  for (let i = messages.length - 1; i >= 0; i--) {
    const info = messages[i]!.info as { role?: string; bot?: BotTurnInfo } | undefined
    if (info?.role === "user" && info.bot) {
      mark(sessionID, info.bot)
      return info.bot
    }
  }
  return get(sessionID)
}

/* -------------------------------------------------------------------------- */
/* Skills                                                                     */
/* -------------------------------------------------------------------------- */

/** Personal skill roots a bot never sees. */
function personalSkillRoots(home = os.homedir()): string[] {
  return [".claude", ".agents", ".openclaw", ".codex"].map((brand) => path.join(home, brand) + path.sep)
}

/**
 * Whether a bot turn may see this skill. Built-in skills, skills the
 * Allternit app manages (~/.allternit/skills) and gizzi config skills stay;
 * personal Claude/agents/openclaw/codex skills and project-folder skills
 * (found walking up from the session folder) do not.
 */
export function skillVisibleToBot(
  skill: { location: string; source?: string; builtin?: boolean },
  home = os.homedir(),
): boolean {
  if (skill.builtin) return true
  if (skill.source === "project") return false
  const location = path.resolve(skill.location)
  return !personalSkillRoots(home).some((root) => location.startsWith(root))
}

/** Whether this bot's own skill list (its Skills page) leaves the skill on. */
export function skillOnForBot(bot: BotTurnInfo | undefined, name: string): boolean {
  const list = bot?.allowedSkills
  if (!list || list.length === 0) return true
  return list.some((allowed) => allowed.toLowerCase() === name.toLowerCase())
}

/** Whether this bot's connector list leaves a catalog connector app on (case-insensitive). */
export function connectorOnForBot(bot: BotTurnInfo | undefined, app: string): boolean {
  const list = bot?.allowedConnectors
  if (!list || list.length === 0) return true
  return list.some((allowed) => allowed.toLowerCase() === app.toLowerCase())
}

/** Whether this bot's MCP list leaves one of the user's MCP connectors on. A tool with no connector id is left on. */
export function mcpOnForBot(bot: BotTurnInfo | undefined, connectorId: string | undefined): boolean {
  const list = bot?.allowedMcp
  if (!list || list.length === 0 || !connectorId) return true
  return list.includes(connectorId)
}

/* -------------------------------------------------------------------------- */
/* Claude CLI policy                                                          */
/* -------------------------------------------------------------------------- */

/** Platform tool ids (allternit-ai bot-tool-registry) → Claude Code tools. */
const CLAUDE_TOOLS: Record<string, string[]> = {
  web_search: ["WebSearch"],
  web_fetch: ["WebFetch"],
  file_read: ["Read", "Glob", "Grep"],
  file_write: ["Write", "Edit", "NotebookEdit"],
  str_replace_editor: ["Edit"],
  code_execution: ["Bash"],
  bash: ["Bash"],
  // Served by gizzi's own session tools over the CLI bridge (always allowed).
  memory: [],
  computer: [],
  // gizzi's sandboxed Python tool, also over the CLI bridge; never Claude's Bash.
  run_code: [],
}

/** Claude Code tool names for a list of platform / vendor tool ids. */
export function claudeToolNames(ids: readonly string[] | undefined): string[] {
  const out = new Set<string>()
  for (const raw of ids ?? []) {
    const id = raw.trim()
    if (!id) continue
    const mapped = CLAUDE_TOOLS[id.toLowerCase()]
    if (mapped) mapped.forEach((name) => out.add(name))
    else out.add(id)
  }
  return [...out]
}

/**
 * Tools a bot with no allowlist may run without asking: reading and searching
 * only. Shell, file writes, web fetches and anything else go to the person
 * through the app's approval flow (see `claudeToolDecision`).
 */
export const UNRESTRICTED_FREE_TOOLS: readonly string[] = ["Read", "Glob", "Grep", "LS", "NotebookRead", "TodoWrite", "WebSearch"]

/**
 * Escape hatch for the old behavior: `GIZZI_BOT_BYPASS_PERMISSIONS=1` runs
 * unrestricted bots with `bypassPermissions` again.
 */
export function legacyBypass(env: NodeJS.ProcessEnv = process.env): boolean {
  return env.GIZZI_BOT_BYPASS_PERMISSIONS === "1" || env.GIZZI_BOT_BYPASS_PERMISSIONS === "true"
}

/** The tools the account blocks for this bot's turn. */
export function blockedFor(bot: BotTurnInfo): string[] {
  return BlockedTools.normalize(bot.blockedTools)
}

/** Whether the account blocks this tool for the bot's turn (an `execute_action` call is matched on its input). */
export function blockedForBot(bot: BotTurnInfo, toolName: string, input?: unknown): boolean {
  return BlockedTools.match(blockedFor(bot), toolName, input) !== undefined
}

/** True when the bot's tools are restricted (allowlist or approval gates). */
export function restricted(bot: BotTurnInfo): boolean {
  return Boolean(bot.gated) || (bot.allowedTools?.length ?? 0) > 0 || (bot.askTools?.length ?? 0) > 0
}

/** The bot's permission level; absent or unknown = `low_risk` (today's rules). */
export function permissionLevel(bot: BotTurnInfo): PermissionLevel {
  return bot.permissionLevel === "ask" || bot.permissionLevel === "all" ? bot.permissionLevel : "low_risk"
}

/**
 * Under `ask`, the only tools that run without a person: purely internal
 * plumbing with no side effect outside the turn.
 *
 * - `TodoWrite`: Claude Code's in-memory task list for the turn. It writes no
 *   file, reaches no network and runs nothing; Claude Code never asks for it
 *   in any mode, so it is named here to say so, not to loosen anything.
 *
 * Nothing else is exempt: gizzi's bridge tools (mcp__<bridge>__*: memory,
 * run_code, computer, the question card…) and the read/search set ask too.
 */
export const PERMISSION_LEVEL_ASK_EXEMPT: readonly string[] = ["TodoWrite"]

/**
 * Tools the CLI may run without asking: the allowlist minus ask-each-time
 * tools and the tools the account blocks (or, with no allowlist, the
 * read-only set), plus gizzi's bridge. Under `ask`, only the exempt
 * plumbing (PERMISSION_LEVEL_ASK_EXEMPT); `all` pre-approves the same set
 * as `low_risk` (the rest goes through `claudeToolDecision`, which sees
 * the call's input).
 */
export function claudePreapproved(bot: BotTurnInfo, bridgeName?: string): string[] {
  const blocked = blockedFor(bot)
  if (permissionLevel(bot) === "ask") {
    return PERMISSION_LEVEL_ASK_EXEMPT.filter((name) => BlockedTools.match(blocked, name) === undefined)
  }
  const ask = new Set(claudeToolNames(bot.askTools))
  const base = restricted(bot) ? claudeToolNames(bot.allowedTools) : [...UNRESTRICTED_FREE_TOOLS]
  const allowed = base.filter((name) => !ask.has(name) && BlockedTools.match(blocked, name) === undefined)
  if (bridgeName) allowed.push(`mcp__${bridgeName}`)
  return [...new Set(allowed)]
}

/**
 * Claude Code `permissions.ask` rules for a bot at the `ask` level. Claude
 * Code runs some tools without a permission request (Read/Glob/Grep inside
 * the working folder); a whole-tool ask rule is checked before that, so
 * those calls reach gizzi over stdio like any other. Covers the read/search
 * set, the bot's allowlist and gizzi's bridge (`mcp__<bridge>` matches every
 * tool on it). Blocked tools are left out: --disallowedTools refuses them.
 */
export function claudeAskRules(bot: BotTurnInfo, bridgeName?: string): string[] {
  if (permissionLevel(bot) !== "ask") return []
  const blocked = blockedFor(bot)
  const names = [...UNRESTRICTED_FREE_TOOLS, ...claudeToolNames(bot.allowedTools), ...claudeToolNames(bot.askTools)]
  if (bridgeName) names.push(`mcp__${bridgeName}`)
  return [...new Set(names)].filter(
    (name) => !PERMISSION_LEVEL_ASK_EXEMPT.includes(name) && !/[\s,()]/.test(name) && BlockedTools.match(blocked, name) === undefined,
  )
}

/**
 * Claude Code flags for a bot turn.
 *
 * Isolation: `--setting-sources ""` loads no user/project/local settings —
 * that is also what makes Claude Code skip ~/.claude/CLAUDE.md and every
 * project CLAUDE.md (verified with Claude Code 2.1.x). Auth is unaffected:
 * OAuth login lives in the keychain / ~/.claude.json, which setting sources
 * do not gate, so no separate CLAUDE_CONFIG_DIR is used (on macOS a different
 * CLAUDE_CONFIG_DIR changes the keychain entry name and would log the bot
 * out). `--disable-slash-commands` drops personal skills; `--strict-mcp-config`
 * keeps the user's own MCP servers out (only gizzi's bridge loads).
 *
 * Permissions: every bot runs in `default` mode with its pre-approved tools
 * and every other permission request sent to gizzi over stdio
 * (`--permission-prompt-tool stdio`), where `claudeToolDecision` allows,
 * refuses, or routes it to the app's approval flow. A restricted bot's
 * pre-approved tools are its allowlist; a bot with no allowlist gets the
 * read-only set and asks the person for everything else (shell, writes, web
 * fetches). `GIZZI_BOT_BYPASS_PERMISSIONS=1` restores the old
 * `bypassPermissions` for unrestricted bots, never for a bot at the `ask`
 * level. At `ask` nothing but the exempt plumbing is pre-approved and
 * `--settings` carries ask rules (claudeAskRules) so Claude Code asks even
 * for the reads it would otherwise run on its own. `--settings` is flag
 * settings: `--setting-sources ""` still keeps user/project/local out.
 */
export function claudeBotFlags(bot: BotTurnInfo, bridgeName?: string): string[] {
  const flags = ["--setting-sources", "", "--disable-slash-commands"]
  if (bridgeName) flags.push("--strict-mcp-config")
  // Legacy bypass never runs a bot the account blocks tools for: every ask
  // must reach claudeToolDecision. (The blocked names also go to the CLI's
  // own `--disallowedTools`: cli-session-flags.ts claudeDisallowedTools.)
  if (!restricted(bot) && permissionLevel(bot) !== "ask" && legacyBypass() && blockedFor(bot).length === 0) {
    flags.push("--permission-mode", "bypassPermissions")
    return flags
  }
  flags.push("--permission-mode", "default", "--permission-prompt-tool", "stdio")
  const preapproved = claudePreapproved(bot, bridgeName)
  if (preapproved.length > 0) flags.push("--allowedTools", preapproved.join(","))
  const askRules = claudeAskRules(bot, bridgeName)
  if (askRules.length > 0) flags.push("--settings", JSON.stringify({ permissions: { ask: askRules } }))
  return flags
}

/**
 * Blocked names in a form the Claude CLI's `--disallowedTools` takes, which
 * beats `--allowedTools` (a pre-approved `mcp__<bridge>` prefix included).
 * `execute_action:` entries are not Claude tool names; gizzi's own tool gate
 * matches those on the call's input.
 */
export function claudeDisallowed(blocked: readonly string[] | undefined): string[] {
  return BlockedTools.normalize(blocked).filter((name) => !name.toLowerCase().startsWith("execute_action:") && !/[\s,()]/.test(name))
}

export type ToolDecision = "allow" | "ask" | "deny"

/** Claude Code tools that write a file, with the input keys for the path and the new text. */
const CLAUDE_WRITE_TOOLS: Record<string, { path: string[]; text: string[] }> = {
  Write: { path: ["file_path"], text: ["content"] },
  Edit: { path: ["file_path"], text: ["new_string"] },
  MultiEdit: { path: ["file_path"], text: ["edits"] },
  NotebookEdit: { path: ["notebook_path"], text: ["new_source"] },
}

function field(input: unknown, keys: string[]): string | undefined {
  if (!input || typeof input !== "object") return undefined
  for (const key of keys) {
    const value = (input as Record<string, unknown>)[key]
    if (typeof value === "string") return value
    if (value !== undefined) return JSON.stringify(value)
  }
  return undefined
}

/**
 * The platform's risk class for a Claude CLI tool call (ActionClasses, the
 * table allternit-api's reviewer shares): Bash by its command, file writes by
 * path and text, anything else (WebFetch, mcp__x__y, CLI tools) by its name.
 * Mirrors ActionReview.toInput for gizzi's own permission names.
 */
export function claudeActionClass(toolName: string, input?: unknown): ActionClasses.Result {
  if (toolName === "Bash") return ActionClasses.classify({ tool: "bash", action: "run", args: { command: field(input, ["command"]) ?? "" } })
  const write = CLAUDE_WRITE_TOOLS[toolName]
  if (write) {
    return ActionClasses.classify({ tool: "write", action: "write", args: { path: field(input, write.path), text: field(input, write.text) } })
  }
  return ActionClasses.classify({ tool: "mcp", action: "call", args: { name: toolName } })
}

/**
 * Whether `all` still asks a person for this call: anything ActionClasses
 * rates above `free` (money, credentials, permanent delete, signing, access;
 * send, upload, publish, deploy), and, as auto mode does in an app session
 * (PermissionNext.evaluatePolicy), a shell command that deletes files.
 */
function riskyForAll(toolName: string, input: unknown): ActionClasses.Result | undefined {
  const verdict = claudeActionClass(toolName, input)
  if (verdict.class !== "free") return verdict
  if (toolName === "Bash" && Catastrophic.deletes(field(input, ["command"]) ?? "")) {
    return { class: "confirm_now", topic: "delete", reason: "Permanent delete: the command deletes files" }
  }
  return undefined
}

/**
 * What gizzi answers when a bot's Claude CLI asks to use a tool that was not
 * pre-approved: blocked by the account → deny, before anything else;
 * allowlisted (or read-only, for a bot with no allowlist) → allow;
 * ask-each-time, any other tool on a bot with approval gates, or any other
 * tool on a bot with no allowlist → ask a person (the app's approval flow);
 * anything else → deny with a clear reason. `input` is the call's input, for
 * matching an `execute_action` block and rating the call's risk.
 *
 * Permission level (`permissionLevel`):
 * - `low_risk` / absent: exactly the rules above.
 * - `ask`: blocked → deny; the exempt plumbing → allow; a tool outside a
 *   restricted, ungated bot's allowlist → deny (as today); everything else,
 *   allowlisted, read-only and gizzi's bridge tools included → ask.
 * - `all`: blocked → deny; ask-each-time → ask (the person's own per-tool
 *   choice); a `hand_off` call (ActionClasses: never runs) → deny; a risky
 *   call (riskyForAll) → ask; then what `low_risk` would allow or send to a
 *   person → allow; a tool `low_risk` refuses stays refused.
 */
export function claudeToolDecision(bot: BotTurnInfo, toolName: string, bridgeName?: string, input?: unknown): ToolDecision {
  if (blockedForBot(bot, toolName, input)) return "deny"
  const level = permissionLevel(bot)
  if (level === "ask") {
    if (PERMISSION_LEVEL_ASK_EXEMPT.includes(toolName)) return "allow"
    return lowRiskDecision(bot, toolName, bridgeName) === "deny" ? "deny" : "ask"
  }
  if (level === "all") {
    if (claudeToolNames(bot.askTools).includes(toolName)) return "ask"
    const risky = riskyForAll(toolName, input)
    if (risky?.class === "hand_off") return "deny"
    if (risky) return "ask"
    return lowRiskDecision(bot, toolName, bridgeName) === "deny" ? "deny" : "allow"
  }
  return lowRiskDecision(bot, toolName, bridgeName)
}

/** Today's rules (`low_risk`), after the blocked check. */
function lowRiskDecision(bot: BotTurnInfo, toolName: string, bridgeName?: string): ToolDecision {
  if (claudeToolNames(bot.askTools).includes(toolName)) return "ask"
  const allowed = claudePreapproved({ ...bot, permissionLevel: "low_risk" }, bridgeName)
  if (allowed.includes(toolName)) return "allow"
  // A pre-approved MCP prefix (gizzi's bridge) covers its tools; a blocked
  // tool under it was already refused above.
  if (allowed.some((name) => name.startsWith("mcp__") && toolName.startsWith(name + "__"))) return "allow"
  if (!restricted(bot)) return "ask"
  return bot.gated ? "ask" : "deny"
}

export function deniedMessage(bot: BotTurnInfo, toolName: string, input?: unknown): string {
  if (blockedForBot(bot, toolName, input)) return BlockedTools.message(toolName)
  if (permissionLevel(bot) === "all") {
    const risky = riskyForAll(toolName, input)
    if (risky?.class === "hand_off") return `${toolName} was not run: ${risky.reason}. No permission level allows it.`
  }
  return `${toolName} is not in ${bot.name ? `${bot.name}'s` : "this bot's"} allowed tools. Tell the user it needs to be added in the bot's tool settings.`
}
