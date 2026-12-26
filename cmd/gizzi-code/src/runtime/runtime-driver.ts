import type { ResponseSource } from "@/runtime/session/response-parts"
import type { BotTurnInfo } from "@/runtime/bots/bot-turn"
import type { LanguageModelV2StreamPart } from "@ai-sdk/provider"

export interface Attachment {
  filename: string
  mimeType: string
  content: string | Uint8Array
}

export interface AgentTask {
  taskId: string
  prompt: string
  model?: string
  cwd?: string
  env?: Record<string, string>
  systemPrompt?: string
  attachments?: Attachment[]
  /**
   * Gizzi session this task belongs to, when the task originates from a
   * session turn (set from the stream context by the subprocess language
   * model). Lets session-agnostic driver events (ACP permission requests)
   * resolve the session they belong to.
   */
  sessionID?: string
  /**
   * The vendor CLI's own session id from an earlier turn of this gizzi session.
   * Drivers resume it (claude `--resume`, ACP `session/load`) so the vendor's
   * memory survives across turns; unset on the first turn.
   */
  vendorSessionId?: string
  /**
   * An MCP server (HTTP) the CLI should load for this task: gizzi's CLI tool
   * bridge, which gives the CLI the session's own tools (see CliBridge).
   */
  mcp?: { name: string; url: string; headers: Record<string, string> }
  /**
   * Set when the session turn runs as one of the user's platform bots: CLI
   * adapters isolate the vendor CLI from the user's personal settings and
   * apply the bot's tool allowlist / approval gates (runtime/bots/bot-turn.ts).
   */
  bot?: BotTurnInfo
  /**
   * Tools the account blocks for this session (BlockedTools, pushed with the
   * permission mode), in the runtime's name forms. A bot turn carries them
   * in `bot.blockedTools` instead. Absent = nothing blocked.
   */
  blockedTools?: string[]
  /**
   * The turn is a step of an Automation Task: the program gets these tools and
   * no others, whatever else is set (drivers/step-limits.ts).
   */
  stepLimits?: import("@/runtime/drivers/step-limits").StepLimits
  /**
   * Set when the session turn runs the plan agent: the session's plan file.
   * CLI adapters run the vendor's own read-only mode where there is one and
   * hand the plan over through the bridge's plan_exit (see CliBridge).
   */
  plan?: { file: string }
  /**
   * The turn has gizzi's tools switched off (allternit-api's internal
   * completions: memory extraction, decisions, lessons). The CLI gets no
   * bridge and, where it can, none of its own tools either.
   */
  toolsOff?: boolean
  /**
   * Subagents for the CLI's own delegation tool. Off: the agent may not
   * delegate (permission task: deny), so the CLI's own subagent tool is
   * switched off too. Extra: the user's config subagents, added to the
   * catalog the CLI gets (agents/brain-export.ts).
   */
  subagents?: { off?: boolean; extra?: import("@/runtime/agents/brain-export").ExportedAgent[] }
  /**
   * Which of the user's signed-in accounts for this CLI runs the turn (an
   * added account's id from allternit-api's /providers/:id/accounts, or
   * "default" for the stock home). Unset: the bot's own account, then the
   * user's default (drivers/cli-accounts.ts).
   */
  /** Thinking level from the picker, checked against model-thinking.json. */
  effort?: string
  /** "priority" when the picker's Fast is on (Codex service tier). */
  serviceTier?: string
  cliAccountId?: string
  /**
   * An in-process caller that asks its own user before the CLI runs a tool
   * (the Gizzi TUI's permission prompts). The CLI starts in `permissionMode`
   * and each tool it wants approval for goes to `approveTool`; unset keeps the
   * session policy (bots, plan, or autonomous).
   */
  permissionMode?: "default" | "acceptEdits" | "plan" | "bypassPermissions"
  approveTool?: (request: CliToolApproval) => Promise<CliToolVerdict>
}

/** A tool the CLI wants to run, waiting on the caller's approval. */
export interface CliToolApproval {
  /** The tool call's id, when the CLI sends one (Claude's tool_use_id). */
  id?: string
  name: string
  input: Record<string, unknown>
}

export type CliToolVerdict = { allow: true; input?: Record<string, unknown> } | { allow: false; message: string }

export interface TaskHandle {
  taskId: string
  runtimeId: string
  cliName: string
}

export type AgentEvent =
  | { type: "status"; status: "queued" | "running" | "completed" | "failed" | "cancelled" }
  | { type: "text_delta"; delta: string }
  /**
   * The CLI's own reasoning/thinking stream (ACP agent_thought_chunk, Claude
   * stream-json thinking blocks, Codex reasoning items). Kept separate from
   * text so every provider surfaces thinking the same way — never as reply text.
   */
  | { type: "reasoning_delta"; delta: string }
  /** The agent's own context report (ACP usage_update): tokens in context / window size. */
  | { type: "context"; used: number; size: number }
  | { type: "tool_call"; id: string; name: string; arguments: unknown }
  /** `sources`: structured results the CLI returned (Claude Code WebSearch), see session/response-parts.ts. */
  | { type: "tool_result"; id: string; content: string; isError?: boolean; sources?: ResponseSource[] }
  /** The CLI's own whole plan (Codex turn/plan/updated, ACP plan update): `[{content, status}]`. */
  | { type: "plan"; entries: Array<{ content: string; status: string }>; explanation?: string }
  /** The vendor CLI's session id for this turn; persisted so the next turn can resume it. */
  | { type: "vendor_session"; id: string }
  | { type: "error"; error: unknown }
  | {
      type: "finish"
      finishReason: string
      usage?: { inputTokens: number; outputTokens: number; totalTokens: number }
    }

export interface ExecutionLog {
  taskId: string
  runtimeId: string
  cliName: string
  status: AgentEvent & { type: "status" } extends { status: infer S } ? S : never
  startedAt?: number
  finishedAt?: number
  events: AgentEvent[]
  usage?: { inputTokens: number; outputTokens: number; totalTokens: number }
  exitCode?: number
  errorMessage?: string
}

export interface RuntimeDriver {
  assign(task: AgentTask): Promise<TaskHandle>
  stream(handle: TaskHandle): AsyncIterable<AgentEvent>
  abort(handle: TaskHandle): Promise<void>
  inspect(handle: TaskHandle): Promise<ExecutionLog>
}
