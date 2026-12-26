/**
 * message_agent (Bot Mode, phase B4 — D5, see docs/programs/gizzi/GIZZI_BOT_MODE_SPEC.md).
 *
 * Fire-and-forget DM between bots. The tool exists ONLY in canonical bot chat
 * sessions: ToolRegistry has no session context, so the registry lists it
 * unconditionally (like every builtin) and SessionPrompt.resolveTools deletes
 * it from the per-session tool record unless the session is a canonical bot
 * chat — the same gate-and-delete precedent as applyMobileToolGating.
 * `isMessageAgentSession` below is the single predicate both sides use.
 *
 * Semantics (platform parity): the message travels as a plain tool parameter
 * (never shell-interpreted), is validated against the live roster
 * (case-insensitive, ambiguity lists the exact handles, Hermes-style), is
 * appended to the TARGET bot's durable inbox (~/.gizzi/bots/<target>/
 * inbox.jsonl, 0o600, atomic append), and the sender gets an acknowledgement.
 * The reply arrives later as a background message in the sender's canonical
 * chat (see bot-inbox.ts pickup in SessionPrompt).
 *
 * App bots (created in the Allternit app; they live in allternit-api's agents
 * table, not the ~/.gizzi/bots store) get the same tool through the API:
 * allternit-api resolves the calling bot from the session, the target from
 * the same user's roster, starts (or continues) a task thread for the target
 * under the caller's thread, and returns the reply — or a "started" handle,
 * with the result posted into this chat when it lands. See
 * runtime/bots/app-bot-routing.ts and cmd/allternit-api/src/bot_routing.rs.
 */
import z from "zod/v4"
import { Tool } from "@/runtime/tools/builtins/tool"
import { BotStoreError, listBots, type Bot } from "@/runtime/bots/bot-store"
import { findBotByCanonicalSession, isCanonicalBotSession } from "@/runtime/bots/canonical-chat"
import { createHash, randomBytes } from "node:crypto"
import { appendBotInbox, checkInboxGuard, INBOX_PAIR_LIMIT } from "@/runtime/bots/bot-inbox"
import { AppRoutingError, fetchAppRoster, isAppBotSession, routeToAppBot } from "@/runtime/bots/app-bot-routing"
import { api, myself, rosterText, sendMessage, type LiveSessionRow } from "@/runtime/live/team-mcp"

/**
 * The single gating predicate (D5): message_agent is offered only when the
 * current session is some bot's own chat — a gizzi-store bot's pinned
 * canonical chat, or an app bot's chat/thread (asked of allternit-api, which
 * owns those bots). Regular chats, group rooms, subagents, and coordinator
 * workers never see the tool.
 */
/**
 * Normal sessions get the tool too (plan D9): it messages another live session
 * through the engine. Only subagents and coordinator workers (sessions with a
 * parent) stay without it, unless they are a bot chat.
 */
export async function messageAgentOffered(
  session: { id: string; parentID?: string | null },
  botSession: (id: string) => Promise<boolean> = isMessageAgentSession,
): Promise<boolean> {
  if (!session.parentID) return true
  return botSession(session.id)
}

export async function isMessageAgentSession(sessionID: string): Promise<boolean> {
  if (!sessionID) return false
  if (await isCanonicalBotSession(sessionID)) return true
  return isAppBotSession(sessionID)
}

/** One trace per session (stable trace id from the session id, fresh span per call). */
export function traceparentFor(sessionID: string): string {
  const trace = createHash("sha256").update(`trace:${sessionID}`).digest("hex").slice(0, 32)
  return `00-${trace}-${randomBytes(8).toString("hex")}-01`
}

/** Same session + same tool call = same key, so a retried call is a replay, not a second send. */
export function idempotencyKeyFor(sessionID: string, callID?: string): string | undefined {
  if (!callID) return undefined
  return createHash("sha256").update(`${sessionID}\0${callID}`).digest("hex")
}

/** Targets that ask for the roster instead of sending a message. */
const LIST_TARGETS = new Set(["list", "?", "*", "roster", "teammates"])

/**
 * Resolve a target handle against a roster snapshot. Exact match wins; a
 * unique case-insensitive match resolves; zero matches and ambiguity are
 * structured tool errors (ambiguity lists the exact handles, Hermes-style).
 * Pure so tests can drive ambiguity with synthetic rosters — manufacturing a
 * case-collision on disk aliases directories on case-insensitive filesystems.
 */
export function matchMessageTarget(target: string, bots: Bot[]): Bot {
  const name = target.trim()
  if (!name) throw new BotStoreError("message_agent: target must be a bot name")
  const exact = bots.find((b) => b.name === name)
  if (exact) return exact
  const lower = name.toLowerCase()
  const matches = bots.filter((b) => b.name.toLowerCase() === lower)
  if (matches.length === 0) {
    const known = bots.map((b) => b.name).join(", ")
    throw new BotStoreError(
      `message_agent: unknown teammate '${name}' — known bots: ${known || "(none)"}`,
    )
  }
  if (matches.length > 1) {
    throw new BotStoreError(
      `message_agent: target '${name}' is ambiguous — it matches: ${matches.map((b) => b.name).join(", ")}`,
    )
  }
  return matches[0]!
}

/** Resolve a target handle against the live roster. */
export async function resolveMessageTarget(target: string): Promise<Bot> {
  return matchMessageTarget(target, await listBots())
}

const DESCRIPTION = `Hand work to another of your user's bots, or message a teammate bot.

- target: the bot's name, @handle or id. Lookup is case-insensitive; unknown
  targets error with the list of bots, ambiguous targets list the choices.
  Call with target "list" (no message) to see your teammates and what each
  one does, then route the work to the bot that owns it. When a teammate
  owns a kind of task (its "owns" list), hand that task to it instead of
  doing it yourself.
- message: the plain-text task or message. It travels as a tool parameter —
  never shell-interpreted, never forwarded into a running turn.

Bots made in the Allternit app: the target bot gets its own task thread
(shown on its screen and in this project, linked under this chat), works on
it, and its reply comes back as this tool's result. Long work returns a
"started" handle instead; the result is posted in this chat when it is ready.

Terminal (gizzi) bots: fire-and-forget; the message lands in the target's
inbox and the reply arrives in this chat as a background message
("Message from 🤖 <name> (@<name>): ...").

In a normal Gizzi session: target is a live session's name or address
(another gizzi session or a Factory pane running claude, codex or agy); call
with target "list" to see them. A full address (person/session) also reaches
another computer, and the message is kept if that computer is off. The first send to each target asks the user;
later sends to it in this session do not. The result says how it landed.

Do not use it for external email (send_agent_email) or user-facing output.`

/** One metadata shape for every outcome (list, held, delivered, app-bot handoff). */
type MessageAgentResult = {
  title: string
  output: string
  metadata: {
    target: string
    from: string
    delivered: boolean
    botId?: string
    threadId?: string
    status?: string
    receipt?: unknown
    /** C1 delivery fields, for live sessions and terminal-bound bots. */
    state?: string
    tier?: string
    hopId?: string
    note?: string
  }
}

/** One C1 sentence: `delivered (push): pushed into the running Claude Code turn`. */
function c1Output(name: string, r: { state?: string; tier?: string | null; note?: string | null }): string {
  const head = `${r.state ?? "failed"}${r.tier ? ` (${r.tier})` : ""}`
  return `${name}: ${head}${r.note ? ` — ${r.note}` : ""}`
}

export const MessageAgentTool = Tool.define("message_agent", {
  description: DESCRIPTION,
  parameters: z.object({
    target: z.string().describe("Bot name, @handle or id (case-insensitive), or \"list\" to see your teammates"),
    message: z
      .string()
      .optional()
      .describe("Plain-text task or message for the target bot (omit only with target \"list\")"),
  }),
  async execute(params, ctx): Promise<MessageAgentResult> {
    if (params.target.includes("/") && !LIST_TARGETS.has(params.target.trim().toLowerCase())) {
      if (await isMessageAgentSession(ctx.sessionID)) return executeForAddress(params, ctx.sessionID, ctx.callID, ctx.ask)
      return executeForLiveSession(params, { sessionID: ctx.sessionID, callID: ctx.callID, ask: ctx.ask })
    }
    if (!(await isCanonicalBotSession(ctx.sessionID))) return executeForAppBot(params, ctx.sessionID, ctx.callID, ctx)

    // The sender is the bot whose canonical session is running this turn.
    // Gating guarantees this resolves; when it does not, fail closed with a
    // structured error rather than delivering under a bogus identity.
    const sender = await findBotByCanonicalSession(ctx.sessionID)
    if (!sender) {
      throw new BotStoreError(
        "message_agent: this session is not a canonical bot chat — the tool is unavailable here",
      )
    }

    if (LIST_TARGETS.has(params.target.trim().toLowerCase())) {
      const others = (await listBots()).filter((b) => b.name !== sender.name)
      return {
        title: "Teammates",
        output: others.length
          ? others.map((b) => `- ${b.name}${b.title ? `, ${b.title}` : ""}${b.description ? `: ${b.description}` : ""}`).join("\n")
          : "You have no other bots yet.",
        metadata: { target: "list", from: sender.name, delivered: false },
      }
    }
    const target = await resolveMessageTarget(params.target)
    const text = (params.message ?? "").trim()
    if (!text) throw new BotStoreError("message_agent: message must not be empty")

    const guard = await checkInboxGuard(target.name, sender.name)
    if (guard.held) {
      return {
        title: `Held: ${target.name}`,
        output: `Held: ${sender.name} has already sent ${target.name} ${INBOX_PAIR_LIMIT} messages in the last 10 minutes. It may be a loop; check in with your user before sending more.`,
        metadata: {
          target: target.name,
          from: sender.name,
          delivered: false,
          receipt: { state: "held", reason: "pair_limit" },
        },
      }
    }
    await appendBotInbox(target.name, {
      from: sender.name,
      fromSessionId: ctx.sessionID,
      message: text,
      at: new Date().toISOString(),
    })

    return {
      title: `Messaged ${target.name}`,
      // Stored in the target's inbox file only; it is not delivered until the target's next turn picks it up.
      output: `stored in ${target.name}'s inbox (not delivered yet); it is read when ${target.name} starts its next turn, and the reply arrives as a background completion`,
      metadata: { target: target.name, from: sender.name, delivered: false, state: "stored", receipt: { state: "stored" } },
    }
  },
})

/** message_agent to a live session address (`person/session`): delivered by the engine, C1 result. */
async function executeForAddress(
  params: { target: string; message?: string },
  sessionID: string,
  callID: string | undefined,
  ask: (input: any) => Promise<unknown>,
): Promise<MessageAgentResult> {
  const message = (params.message ?? "").trim()
  if (!message) throw new BotStoreError("message_agent: message must not be empty")
  const to = params.target.trim()
  let r: { state?: string; tier?: string | null; note?: string | null; hopId?: string | null; status?: string }
  // A person saying no is passed on as it is, not reworded into a tool error.
  let denied: unknown
  const deny = (e: unknown) => {
    denied = e
    throw e
  }
  try {
    r = (await isAppBotSession(sessionID))
      ? await routeToAppBot(sessionID, to, message, 5, {
          traceparent: traceparentFor(sessionID),
          idempotencyKey: idempotencyKeyFor(sessionID, callID),
        })
      : await sendMessage(to, message, {
          idempotencyKey: idempotencyKeyFor(sessionID, callID),
          self: ownSelf,
          // Leaving this computer asks the user first, once per target, like a normal session's sends.
          beforeCloud: () => approveTarget(sessionID, to, { harness: "another computer", message }, ask).catch(deny),
          askUnchecked: (reason) => askUnchecked(to, message, ask)(reason).catch(deny),
        })
  } catch (error) {
    if (denied) throw denied
    if (error instanceof AppRoutingError && error.status === 429) {
      return {
        title: "Held: loop guard",
        output: error.message,
        metadata: { target: to, from: sessionID, delivered: false, status: "held", state: "held", receipt: { state: "held", reason: "loop_guard" } },
      }
    }
    throw new BotStoreError(`message_agent: ${(error as Error).message}`)
  }
  const state = r.state === "verified" ? "delivered" : (r.state ?? r.status ?? "failed")
  return {
    title: `Messaged ${to}`,
    output: c1Output(to, { ...r, state }),
    metadata: {
      target: to,
      from: sessionID,
      delivered: state === "delivered",
      state,
      tier: r.tier ?? undefined,
      hopId: r.hopId ?? undefined,
      note: r.note ?? undefined,
    },
  }
}

/** message_agent for a bot made in the Allternit app (allternit-api roster + threads). */
async function executeForAppBot(
  params: { target: string; message?: string },
  sessionID: string,
  callID?: string,
  ctx?: { ask: (input: any) => Promise<unknown> },
): Promise<MessageAgentResult> {
  const roster = await fetchAppRoster(sessionID)
  if (!roster) {
    // A normal Gizzi session: message another live session through the engine.
    if (!ctx) throw new BotStoreError("message_agent: this chat isn't one of your bots' chats — the tool is unavailable here")
    return executeForLiveSession(params, { sessionID, callID, ask: ctx.ask })
  }
  const from = roster.caller.name
  const message = (params.message ?? "").trim()
  if (LIST_TARGETS.has(params.target.trim().toLowerCase())) {
    return {
      title: "Teammates",
      output: `Your teammates (route work to the bot that owns it):\n${roster.text}`,
      metadata: { target: "list", from, delivered: false },
    }
  }
  if (!message) throw new BotStoreError("message_agent: message must not be empty")
  const result = await routeToAppBot(sessionID, params.target, message, 90, {
    traceparent: traceparentFor(sessionID),
    idempotencyKey: idempotencyKeyFor(sessionID, callID),
  }).catch((error: Error) => {
    // The API's loop guard answers 429 with its one-sentence refusal.
    if (error instanceof AppRoutingError && error.status === 429) return error
    throw new BotStoreError(`message_agent: ${error.message}`)
  })
  if (result instanceof AppRoutingError) {
    return {
      title: "Held: loop guard",
      output: result.message,
      metadata: { target: params.target, from, delivered: false, status: "held", receipt: { state: "held", reason: "loop_guard" } },
    }
  }
  if (!result.bot && result.tier !== undefined) {
    const c1 = result as unknown as { state?: string; tier?: string; note?: string; hopId?: string; target?: string }
    const state = c1.state ?? result.status
    return {
      title: `Messaged ${c1.target ?? params.target}`,
      output: c1Output(c1.target ?? params.target, { ...c1, state }),
      metadata: { target: c1.target ?? params.target, from, delivered: state === "delivered", state, tier: c1.tier, hopId: c1.hopId, note: c1.note },
    }
  }
  const name = result.bot.name
  const base = {
    target: name,
    botId: result.bot.id,
    threadId: result.threadId,
    from,
    status: result.status,
    receipt: result.receipt,
  }
  if (result.status === "done") {
    return {
      title: `Handed to ${name}`,
      output: `${name} replied (thread ${result.threadId}):\n\n${result.reply ?? ""}`,
      metadata: { ...base, delivered: true },
    }
  }
  if (result.status === "started") {
    return {
      title: `Handed to ${name}`,
      output: `${name} started on it (thread ${result.threadId}). ${result.note ?? "The result will be posted in this chat when it's ready."}`,
      metadata: { ...base, delivered: true },
    }
  }
  return {
    title: `Handed to ${name}`,
    output: `${name} couldn't finish it (thread ${result.threadId}): ${result.error ?? "unknown error"}`,
    metadata: { ...base, delivered: false },
  }
}

/** Live sessions on the team, from the engine (`GET /api/factory/sessions`). */
async function fetchLiveRows(): Promise<LiveSessionRow[]> {
  const body = await api("/api/factory/sessions").catch((e: Error) => {
    throw new BotStoreError(`message_agent: couldn't read live sessions: ${e.message}`)
  })
  return Array.isArray(body) ? body : (body.sessions ?? [])
}

/**
 * Resolve a session name or address against live rows: exact address, then a
 * unique case-insensitive address or name (the part after "/"). Unknown and
 * ambiguous targets are errors that list the live sessions.
 */
export function matchLiveTarget(target: string, rows: LiveSessionRow[]): LiveSessionRow {
  const name = target.trim()
  if (!name) throw new BotStoreError("message_agent: target must be a session name or address")
  const live = rows.filter((r) => r.status !== "offline")
  const lower = name.toLowerCase()
  const exact = live.find((r) => r.address === name)
  if (exact) return exact
  const matches = live.filter(
    (r) => r.address.toLowerCase() === lower || r.address.split("/").pop()!.toLowerCase() === lower,
  )
  if (matches.length === 1) return matches[0]!
  if (matches.length > 1) {
    throw new BotStoreError(
      `message_agent: '${name}' is ambiguous — it matches: ${matches.map((r) => r.address).join(", ")}. Use the full address.`,
    )
  }
  throw new BotStoreError(`message_agent: no live session '${name}'. Live sessions:\n${rosterText(live)}`)
}

/** Targets already allowed in this session: later sends to them do not ask again. */
const approvedTargets = new Map<string, Set<string>>()

async function approveTarget(
  sessionID: string,
  address: string,
  info: { harness: string; message: string },
  ask: (input: any) => Promise<unknown>,
): Promise<void> {
  const approved = approvedTargets.get(sessionID) ?? new Set<string>()
  if (approved.has(address)) return
  await ask({ permission: "message_agent", patterns: [address], always: [address], metadata: { target: address, ...info } })
  approved.add(address)
  approvedTargets.set(sessionID, approved)
}

/** This gizzi process, only on proof (env address or its own pid). */
const ownSelf = () => myself(process.env, [process.pid])

/**
 * The local checks couldn't run, so a person decides this one message. `message_unchecked` always
 * asks, in every mode, and is never remembered.
 */
function askUnchecked(to: string, message: string, ask: (input: any) => Promise<unknown>) {
  return async (reason: string) => {
    await ask({ permission: "message_unchecked", patterns: [to], always: [], metadata: { target: to, message, reason } })
  }
}

export type LiveMessageDeps = {
  fetchRows?: () => Promise<LiveSessionRow[]>
  send?: typeof sendMessage
}

/** message_agent from a normal session to another live session (gizzi, claude, codex, agy panes). */
export async function executeForLiveSession(
  params: { target: string; message?: string },
  ctx: { sessionID: string; callID?: string; ask: (input: any) => Promise<unknown> },
  deps: LiveMessageDeps = {},
): Promise<MessageAgentResult> {
  // With the runtime down there are no rows; a full address can still be sent once a person agrees.
  const rows = await (deps.fetchRows ?? fetchLiveRows)().catch((e) => {
    if (params.target.includes("/")) return [] as LiveSessionRow[]
    throw e
  })
  if (LIST_TARGETS.has(params.target.trim().toLowerCase())) {
    return {
      title: "Live sessions",
      output: rosterText(rows),
      metadata: { target: "list", from: ctx.sessionID, delivered: false },
    }
  }
  const message = (params.message ?? "").trim()
  if (!message) throw new BotStoreError("message_agent: message must not be empty")
  // A full address that isn't running here is a session on another computer: sendMessage finds it.
  const want = params.target.trim()
  const elsewhere = want.includes("/") && !rows.some((r) => r.status !== "offline" && r.address.toLowerCase() === want.toLowerCase())
  const row = elsewhere ? { address: want, harness: "another computer" } : matchLiveTarget(want, rows)
  await approveTarget(ctx.sessionID, row.address, { harness: row.harness, message }, ctx.ask)
  let r: Awaited<ReturnType<typeof sendMessage>>
  let denied: unknown
  try {
    r = await (deps.send ?? sendMessage)(row.address, message, {
      idempotencyKey: idempotencyKeyFor(ctx.sessionID, ctx.callID),
      self: ownSelf,
      askUnchecked: (reason) =>
        askUnchecked(row.address, message, ctx.ask)(reason).catch((e) => {
          denied = e
          throw e
        }),
    })
  } catch (error) {
    if (denied) throw denied
    throw new BotStoreError(`message_agent: ${(error as Error).message}`)
  }
  const state = r.state === "verified" ? "delivered" : (r.state ?? "failed")
  return {
    title: `Messaged ${row.address}`,
    output: c1Output(row.address, { ...r, state }),
    metadata: { target: row.address, from: ctx.sessionID, delivered: state === "delivered", state, tier: r.tier ?? undefined, hopId: r.hopId ?? undefined, note: r.note ?? undefined },
  }
}
