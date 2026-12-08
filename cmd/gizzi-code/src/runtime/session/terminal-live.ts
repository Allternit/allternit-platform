import { createOwnedCliSession } from "./owned-creation"
import { platformSignedIn } from "@/runtime/bots/platform-api"
import { createHash } from "node:crypto"
import z from "zod/v4"
import { Bus } from "@/shared/bus"
import { BusEvent } from "@/shared/bus/bus-event"
import { Log } from "@/shared/util/log"
import { Instance } from "@/runtime/context/project/instance"
import { Database, and, eq } from "@/runtime/session/storage/db"
import { SessionTable } from "@/runtime/session/session.sql"
import { Session } from "@/runtime/session"
import { MessageV2 } from "@/runtime/session/message-v2"
import { SessionStatus } from "@/runtime/session/status"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { Question } from "@/runtime/integrations/question"

/**
 * Live terminal sessions (Remote Control on Allternit sign-in).
 *
 * A Gizzi TUI session runs its own agent loop in the terminal process. It
 * attaches to the engine as an ordinary engine session (sourceRef.harness
 * `gizzi-tui`), pushes its transcript, status and permission asks here, and
 * holds the inbox stream open. Everything a surface already does to an engine
 * session works on it unchanged:
 *
 * - its rows and events (session.*, message.*, permission.asked/replied) are
 *   the engine's own, so Desktop, web, PWA and iOS see them on the streams they
 *   already read;
 * - a prompt (any route: /session/:id/message, prompt_async, remote-control)
 *   goes to the terminal instead of starting an engine turn, as do Stop and
 *   permission replies.
 *
 * When the terminal goes away the session stays an ordinary engine session:
 * a prompt from any surface then continues it on the engine.
 */
export namespace TerminalLive {
  const log = Log.create({ service: "terminal-live" })

  export const HARNESS = "gizzi-tui"

  /** One message of the terminal transcript, already in engine terms. */
  export const Part = z.discriminatedUnion("kind", [
    z.object({ kind: z.literal("text"), key: z.string(), text: z.string() }),
    z.object({ kind: z.literal("reasoning"), key: z.string(), text: z.string() }),
    z.object({
      kind: z.literal("tool"),
      key: z.string(),
      callID: z.string(),
      tool: z.string(),
      input: z.record(z.string(), z.any()),
      status: z.enum(["running", "completed", "error"]),
      title: z.string().optional(),
      output: z.string().optional(),
      start: z.number().optional(),
      end: z.number().optional(),
    }),
  ])
  export type Part = z.infer<typeof Part>

  export const Message = z.object({
    /** The terminal's stable id for the message (its uuid). */
    key: z.string(),
    role: z.enum(["user", "assistant"]),
    time: z.number(),
    completed: z.number().optional(),
    /** The prompt an assistant turn answers (its key and time). */
    parent: z.object({ key: z.string(), time: z.number() }).optional(),
    providerID: z.string().optional(),
    modelID: z.string().optional(),
    error: z.string().optional(),
    parts: Part.array(),
  })
  export type Message = z.infer<typeof Message>

  /** What the engine sends down a terminal's inbox stream. */
  export type Inbox =
    | { type: "input"; id: string; text: string }
    /** Switch the terminal's model (`provider/model`, the terminal's own model ref); `id` is the switch id. Sent only to terminals that attach with `caps=model`. */
    | { type: "model"; id: string; model: string }
    | { type: "stop" }
    | { type: "permission"; requestID: string; allow: boolean; message?: string }
    /** Answers in question order (labels per question); absent when declined. */
    | { type: "question"; requestID: string; answers?: string[][] }

  /** An engine model ref, as surfaces and the terminal both name models. */
  export const ModelRef = z.object({ providerID: z.string(), modelID: z.string() })
  export type ModelRef = z.infer<typeof ModelRef>

  /**
   * One model switch of a live terminal session (event `session.model_switch`):
   * - pending: sent to the terminal (or changed there with its own /model); waiting for a reply;
   * - confirmed: the next reply ran on the new model;
   * - unsupported: this terminal can't switch models (it did not attach with `caps=model`);
   * - failed: the terminal refused it, answered on another model, or left first (`error` says which).
   */
  export const ModelSwitchStatus = z.enum(["pending", "confirmed", "unsupported", "failed"])
  export const ModelSwitch = z.object({
    sessionID: z.string(),
    switchID: z.string(),
    from: ModelRef.nullable(),
    to: ModelRef,
    status: ModelSwitchStatus,
    /** Who picked it: a surface (the sheet's explicit pick) or the terminal's own /model. */
    origin: z.enum(["surface", "terminal"]),
    error: z.string().optional(),
    time: z.number(),
  })
  export type ModelSwitch = z.infer<typeof ModelSwitch>

  export const Event = {
    /** A terminal attached to or left a session (drives the live dot on surfaces). */
    Attached: BusEvent.define(
      "session.terminal",
      z.object({
        sessionID: z.string(),
        attached: z.boolean(),
        host: z.string().optional(),
        cwd: z.string().optional(),
      }),
    ),
    /** The session's Remote Control state changed (see `rc`). */
    Rc: BusEvent.define(
      "session.rc",
      z.object({
        sessionID: z.string(),
        rc: z.lazy(() => Rc),
      }),
    ),
    /** A live terminal session's model switch moved (see `ModelSwitch`). */
    ModelSwitch: BusEvent.define("session.model_switch", ModelSwitch),
  }

  /**
   * Remote Control state of a session, as the engine sees the terminal's inbox:
   * - connected: a terminal holds the inbox open;
   * - reconnecting: the inbox dropped and the terminal has not re-opened it yet
   *   (the TUI retries after 2 s, useLiveSession RECONNECT_MS);
   * - offline: a terminal session whose terminal is gone;
   * - off: never a terminal session (an ordinary engine session).
   * `since` is when the state began (ms); null when the engine never saw it change.
   */
  export const RcState = z.enum(["connected", "reconnecting", "offline", "off"])
  export const Rc = z.object({ state: RcState, since: z.number().nullable() })
  export type Rc = z.infer<typeof Rc>

  /** How long a dropped inbox reads as reconnecting before it reads as offline. */
  const RECONNECT_GRACE_MS = 10_000
  const rcState = new Map<string, Rc>()
  const offlineTimers = new Map<string, ReturnType<typeof setTimeout>>()

  function setRc(sessionID: string, state: Rc["state"]) {
    const timer = offlineTimers.get(sessionID)
    if (timer) {
      clearTimeout(timer)
      offlineTimers.delete(sessionID)
    }
    if (rcState.get(sessionID)?.state === state) return
    const rc: Rc = { state, since: Date.now() }
    rcState.set(sessionID, rc)
    try {
      Bus.publish(Event.Rc, { sessionID, rc })
    } catch (error) {
      log.warn("rc publish failed", { sessionID, error: String(error) })
    }
  }

  /** A session's Remote Control state for session lists. */
  export function rc(session: Pick<Session.Info, "id" | "sourceRef" | "time">): Rc {
    const known = rcState.get(session.id)
    if (known) return known
    // Not seen since the engine started: a terminal row has no terminal yet.
    if (session.sourceRef?.harness === HARNESS) return { state: "offline", since: session.time.updated }
    return { state: "off", since: null }
  }

  type Live = {
    sessionID: string
    directory: string
    host?: string
    pid?: number
    attachedAt: number
    send: (event: Inbox) => void
    /** What this terminal can do beyond the base inbox (`?caps=` on the inbox; "model" = applies `model` events). */
    caps?: string[]
  }

  // Module-level, not Instance state: prompts and replies for the session can
  // arrive under any directory (server.ts routes /session/<id> to its stored one).
  const live = new Map<string, Live>()
  // Text already sent as deltas: session → part → text. Dropped on detach.
  const streamed = new Map<string, Map<string, string>>()

  export function attached(sessionID: string): boolean {
    return live.has(sessionID)
  }

  export function list() {
    return [...live.values()].map(({ sessionID, directory, host, pid, attachedAt }) => ({
      sessionID,
      directory,
      host,
      pid,
      attachedAt,
    }))
  }

  /** Find or create the engine session for a terminal session id. */
  export async function adopt(input: {
    terminalID: string
    /** The terminal's working folder (stored on the row; the row itself lives in the engine's default project so every surface lists it). */
    cwd: string
    title?: string
    transcriptPath?: string
    model?: { providerID: string; modelID: string }
  }): Promise<Session.Info> {
    const info = await adoptRow(input)
    if (input.model) current.set(info.id, input.model)
    return info
  }

  const createdOwnedSessions = new Map<string, string>()

  async function adoptRow(input: Parameters<typeof adopt>[0]): Promise<Session.Info> {
    const row = Database.use((db) =>
      db
        .select({ id: SessionTable.id })
        .from(SessionTable)
        .where(and(eq(SessionTable.source_harness, HARNESS), eq(SessionTable.source_session_id, input.terminalID)))
        .get(),
    )
    if (row) {
      const info = await Session.get(row.id)
      if (input.title && info.title !== input.title) return Session.setTitle({ sessionID: info.id, title: input.title })
      return info
    }
    // New signed-in CLI chats use the existing API creation path, which records
    // canonical owner membership. Never register/claim a caller-supplied old ID.
    if (await platformSignedIn()) {
      let id = createdOwnedSessions.get(input.terminalID)
      if (!id) {
        id = await createOwnedCliSession(input.title, input.model)
        // If the API points at a different engine, a bridge retry must not
        // create a fresh orphan session every fifteen seconds.
        createdOwnedSessions.set(input.terminalID, id)
      }
      // An API connected to another engine must not redirect this terminal's
      // transcript. Require the real row in this engine before binding it.
      await Session.get(id)
      Database.use(db => db.update(SessionTable).set({
        directory: input.cwd,
        source_harness: HARNESS, source_session_id: input.terminalID,
        source_path: input.transcriptPath || input.terminalID,
        source_snapshot_hash: "live", source_snapshot_at: Date.now(),
      }).where(eq(SessionTable.id, id)).run())
      createdOwnedSessions.delete(input.terminalID)
      return Session.get(id)
    }
    return Session.createNext({
      directory: input.cwd,
      title: input.title,
      surface: "code",
      defaultModel: input.model,
      defaultModelSource: input.model ? "user" : undefined,
      sourceRef: {
        harness: HARNESS,
        sessionId: input.terminalID,
        // Never empty: a row without a source path reads back with no sourceRef.
        path: input.transcriptPath || input.terminalID,
        snapshotHash: "live",
        snapshotAt: Date.now(),
      },
    })
  }

  /** Hold the inbox open for a terminal; returns the detach function. */
  export function attach(input: Omit<Live, "attachedAt">): () => void {
    const previous = live.get(input.sessionID)
    const entry: Live = { ...input, attachedAt: Date.now() }
    live.set(input.sessionID, entry)
    if (!previous)
      Bus.publish(Event.Attached, {
        sessionID: input.sessionID,
        attached: true,
        host: input.host,
        cwd: input.directory,
      })
    setRc(input.sessionID, "connected")
    log.info("attached", { sessionID: input.sessionID, host: input.host, pid: input.pid })
    return () => {
      if (live.get(input.sessionID) !== entry) return
      live.delete(input.sessionID)
      streamed.delete(input.sessionID)
      SessionStatus.set(input.sessionID, { type: "idle" })
      setRc(input.sessionID, "reconnecting")
      // The timer runs in this request's async context, so Bus/Instance state resolve.
      offlineTimers.set(
        input.sessionID,
        setTimeout(() => {
          offlineTimers.delete(input.sessionID)
          if (live.has(input.sessionID)) return
          setRc(input.sessionID, "offline")
          const open = pending.get(input.sessionID)
          if (open) settleSwitch(open, "failed", "The terminal disconnected before it answered on the new model.")
        }, RECONNECT_GRACE_MS),
      )
      Bus.publish(Event.Attached, {
        sessionID: input.sessionID,
        attached: false,
        host: input.host,
        cwd: input.directory,
      })
      log.info("detached", { sessionID: input.sessionID })
    }
  }

  // ── ids: stable per terminal key, ascending by time like engine ids ──────

  function stableID(prefix: "msg" | "prt", time: number, key: string) {
    const ts = (BigInt(Math.max(0, Math.floor(time))) * 0x1000n).toString(16).padStart(12, "0").slice(-12)
    return `${prefix}_${ts}${createHash("sha256").update(key).digest("hex").slice(0, 14)}`
  }

  export function messageID(m: Pick<Message, "key" | "time">) {
    return stableID("msg", m.time, m.key)
  }

  function toPart(p: Part, m: Message, id: string, sessionID: string): MessageV2.Part {
    const base = { id: stableID("prt", m.time, `${m.key}:${p.key}`), sessionID, messageID: id }
    const start = p.kind === "tool" ? (p.start ?? m.time) : m.time
    return p.kind === "text"
      ? { ...base, type: "text", text: p.text, time: { start: m.time, end: m.completed } }
      : p.kind === "reasoning"
        ? { ...base, type: "reasoning", text: p.text, time: { start: m.time, end: m.completed } }
        : {
            ...base,
            type: "tool",
            callID: p.callID,
            tool: p.tool,
            state:
              p.status === "running"
                ? { status: "running", input: p.input, title: p.title, time: { start } }
                : p.status === "completed"
                  ? {
                      status: "completed",
                      input: p.input,
                      output: p.output ?? "",
                      title: p.title ?? p.tool,
                      metadata: {},
                      time: { start, end: p.end ?? Date.now() },
                    }
                  : {
                      status: "error",
                      input: p.input,
                      error: p.output ?? "Failed",
                      time: { start, end: p.end ?? Date.now() },
                    },
          }
  }

  /** Upsert terminal messages as engine messages and parts, publishing the usual events. */
  export async function sync(sessionID: string, messages: Message[]) {
    const directory = live.get(sessionID)?.directory ?? Instance.directory
    let lastUser: string | undefined
    const session = await Session.get(sessionID)
    const fallback = session.defaultModel
    // Name an untitled session after its first prompt, like engine sessions are.
    const first = messages.find((m) => m.role === "user")?.parts.find((p) => p.kind === "text")
    if (first && first.kind === "text" && Session.isDefaultTitle(session.title))
      await Session.setTitle({ sessionID, title: first.text.replace(/\s+/g, " ").trim().slice(0, 80) })
    for (const m of messages) {
      const id = messageID(m)
      const model = {
        providerID: m.providerID ?? fallback?.providerID ?? HARNESS,
        modelID: m.modelID ?? fallback?.modelID ?? "terminal",
      }
      const info: MessageV2.Info =
        m.role === "user"
          ? { id, sessionID, role: "user", time: { created: m.time }, agent: "build", model, metadata: { terminal: true } }
          : ({
              id,
              sessionID,
              role: "assistant",
              parentID: m.parent ? messageID(m.parent) : (lastUser ?? id),
              time: { created: m.time, completed: m.completed },
              ...model,
              mode: "build",
              agent: "build",
              path: { cwd: directory, root: directory },
              cost: 0,
              tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
              ...(m.error ? { error: { name: "TerminalError", message: m.error } } : {}),
              ...(m.completed ? { finish: "stop" } : {}),
            } as MessageV2.Assistant)
      if (m.role === "user") lastUser = id
      if (m.role === "assistant" && m.modelID) noteReply(sessionID, m, model)
      const stored = Session.writeMessage(info, false)
      const parts = m.parts.map((p) => toPart(p, m, id, sessionID))
      for (const part of parts) await Session.updatePart(part)
      // Published once its parts are stored: the agent-sessions feed reads a
      // message's text from its parts when it maps message.updated.
      Bus.publish(MessageV2.Event.Updated, { info: stored })
      for (const part of parts) {
        Bus.publish(MessageV2.Event.PartUpdated, { part })
        // Text as deltas too, so a chat stream waiting on this turn (/api/agent-chat) shows the reply.
        if (m.role !== "assistant" || (part.type !== "text" && part.type !== "reasoning")) continue
        const sent = streamed.get(sessionID) ?? new Map<string, string>()
        streamed.set(sessionID, sent)
        const before = sent.get(part.id) ?? ""
        if (part.text.length > before.length && part.text.startsWith(before))
          Bus.publish(MessageV2.Event.PartDelta, {
            sessionID,
            messageID: part.messageID,
            partID: part.id,
            field: "text",
            delta: part.text.slice(before.length),
          })
        sent.set(part.id, part.text)
      }
    }
  }

  export function status(sessionID: string, busy: boolean) {
    SessionStatus.set(sessionID, busy ? { type: "busy" } : { type: "idle" })
  }

  // ── surface → terminal ───────────────────────────────────────────────────

  /** A prompt from any surface: hand it to the terminal. False when no terminal holds the session. */
  export function deliver(sessionID: string, text: string): boolean {
    // Chat bridges (allternit-api, /api/agent-chat) wrap the person's text with
    // the app's own instructions; the terminal gets only what the person typed.
    const request = /<user-request>\n?([\s\S]*?)\n?<\/user-request>/.exec(text)
    if (request) text = request[1]
    const entry = live.get(sessionID)
    if (!entry || !text.trim()) return false
    entry.send({ type: "input", id: crypto.randomUUID(), text })
    return true
  }

  // ── model switch: a surface's pick (or the terminal's own /model) ────────

  /** The terminal's model as it last reported it or last answered with. */
  const current = new Map<string, ModelRef>()
  /** The switch waiting for a reply, per session. */
  const pending = new Map<string, ModelSwitch>()

  function modelKey(modelID: string) {
    return (modelID.split("/").pop() ?? modelID).replace(/\[1m\]$/i, "").trim().toLowerCase()
  }

  /** Same model, by model id (a reply carries only the API's model id; it may add a dated suffix). */
  export function sameModel(a: Pick<ModelRef, "modelID"> | undefined, b: Pick<ModelRef, "modelID"> | undefined): boolean {
    if (!a || !b) return false
    const x = modelKey(a.modelID)
    const y = modelKey(b.modelID)
    return x === y || x.startsWith(`${y}-`) || y.startsWith(`${x}-`)
  }

  /**
   * Whether an explicit pick (the sheet's POST /session/:id/terminal/model) switches a terminal's model.
   * A prompt's model never does: clients send the account-wide pick with every prompt.
   * - none: no request, no terminal, or the terminal already runs it;
   * - switch: send the terminal its model command;
   * - unsupported: this terminal can't switch models.
   */
  export function switchDecision(input: {
    attached: boolean
    canSwitch: boolean
    requested?: ModelRef
    current?: ModelRef
  }): "none" | "switch" | "unsupported" {
    const { requested } = input
    if (!input.attached || !requested || requested.providerID === HARNESS || !requested.modelID) return "none"
    if (sameModel(requested, input.current)) return "none"
    return input.canSwitch ? "switch" : "unsupported"
  }

  /** The terminal's own model ref for an engine model (the TUI and the engine share provider ids). */
  export function terminalModel(ref: ModelRef): string {
    return `${ref.providerID}/${ref.modelID}`
  }

  function publishSwitch(entry: ModelSwitch) {
    try {
      Bus.publish(Event.ModelSwitch, entry)
    } catch (error) {
      log.warn("model switch publish failed", { sessionID: entry.sessionID, error: String(error) })
    }
  }

  function settleSwitch(entry: ModelSwitch, status: "confirmed" | "failed", error?: string) {
    if (pending.get(entry.sessionID) === entry) pending.delete(entry.sessionID)
    publishSwitch({ ...entry, status, ...(error ? { error } : {}), time: Date.now() })
  }

  /**
   * A surface picked a model in the sheet for a live terminal session: send the
   * terminal its model command now. Returns the switch (pending or
   * unsupported), or null when nothing changes.
   */
  export function switchModel(sessionID: string, to: ModelRef): ModelSwitch | null {
    const entry = live.get(sessionID)
    const decision = switchDecision({
      attached: !!entry,
      canSwitch: !!entry?.caps?.includes("model"),
      requested: to,
      current: current.get(sessionID),
    })
    if (decision === "none" || !entry) return null
    const sw: ModelSwitch = {
      sessionID,
      switchID: crypto.randomUUID(),
      from: current.get(sessionID) ?? null,
      to,
      status: decision === "switch" ? "pending" : "unsupported",
      origin: "surface",
      ...(decision === "unsupported" ? { error: "This terminal can't switch models. Update Gizzi, or change it with /model in the terminal." } : {}),
      time: Date.now(),
    }
    if (decision === "switch") {
      const previous = pending.get(sessionID)
      if (previous) settleSwitch(previous, "failed", "Replaced by a newer pick.")
      pending.set(sessionID, sw)
      entry.send({ type: "model", id: sw.switchID, model: terminalModel(to) })
    }
    publishSwitch(sw)
    log.info("model switch", { sessionID, to: terminalModel(to), status: sw.status })
    return sw
  }

  /**
   * The terminal reports its model: after applying a switch, after its own
   * /model, or that it refused a switch (`error`).
   */
  export function reportModel(sessionID: string, input: { model: ModelRef; switchID?: string; error?: string }) {
    const open = pending.get(sessionID)
    if (input.error) {
      if (open && (!input.switchID || open.switchID === input.switchID)) settleSwitch(open, "failed", input.error)
      return
    }
    const before = current.get(sessionID)
    current.set(sessionID, input.model)
    // The switch we sent, now applied: the next reply confirms it.
    if (open && sameModel(open.to, input.model)) return
    if (!before || sameModel(before, input.model)) return
    // The terminal's own /model: the same pending → confirmed path a surface pick takes.
    if (open) settleSwitch(open, "failed", "Changed again in the terminal.")
    const sw: ModelSwitch = {
      sessionID,
      switchID: crypto.randomUUID(),
      from: before,
      to: input.model,
      status: "pending",
      origin: "terminal",
      time: Date.now(),
    }
    pending.set(sessionID, sw)
    publishSwitch(sw)
  }

  /** A synced reply: track the terminal's model and confirm (or fail) a pending switch. */
  function noteReply(sessionID: string, m: Message, model: ModelRef) {
    const open = pending.get(sessionID)
    // Only replies that began after the switch count (a turn already running keeps its model).
    if (open && m.time >= open.time) {
      if (sameModel(open.to, model)) settleSwitch(open, "confirmed")
      else if (m.completed) settleSwitch(open, "failed", `The terminal answered on ${model.modelID}.`)
    }
    current.set(sessionID, model)
  }

  /** The terminal's model state for a session (for surfaces that open mid-switch). */
  export function modelState(sessionID: string) {
    const entry = live.get(sessionID)
    return {
      attached: !!entry,
      canSwitch: !!entry?.caps?.includes("model"),
      current: current.get(sessionID) ?? null,
      pending: pending.get(sessionID) ?? null,
    }
  }

  export function stop(sessionID: string): boolean {
    const entry = live.get(sessionID)
    if (!entry) return false
    entry.send({ type: "stop" })
    return true
  }

  /** Publish a terminal permission ask; the first answer from any surface goes back to the terminal. */
  export function ask(input: {
    sessionID: string
    requestID: string
    tool: string
    description: string
    input: Record<string, unknown>
    callID?: string
  }) {
    const request: PermissionNext.Request = {
      id: input.requestID,
      sessionID: input.sessionID,
      permission: input.tool,
      // What the card names: the file, command or URL the tool acts on.
      patterns: [
        String(input.input.file_path ?? input.input.command ?? input.input.url ?? input.input.pattern ?? (input.description || input.tool)),
      ],
      metadata: { terminal: true, description: input.description, input: input.input },
      always: [],
      ...(input.callID ? { tool: { messageID: "", callID: input.callID } } : {}),
    }
    void PermissionNext.relay(request).then((result) => {
      live.get(input.sessionID)?.send({ type: "permission", requestID: input.requestID, ...result })
    })
  }

  /** The terminal answered (or dropped) its own ask: close the card everywhere. */
  export function settle(requestID: string, allow: boolean) {
    return PermissionNext.settle(requestID, allow ? "once" : "reject")
  }

  /** Publish a terminal question (AskUserQuestion); the first answer from any surface goes back to the terminal. */
  export function askQuestion(input: {
    sessionID: string
    requestID: string
    questions: Question.Info[]
    callID?: string
  }) {
    const request: Question.Request = {
      id: input.requestID,
      sessionID: input.sessionID,
      questions: input.questions,
      ...(input.callID ? { tool: { messageID: "", callID: input.callID } } : {}),
    }
    void Question.relay(request).then((answers) => {
      live.get(input.sessionID)?.send({ type: "question", requestID: input.requestID, answers })
    })
  }

  /** The terminal answered (or dropped) its own question: close it everywhere. */
  export function settleQuestion(requestID: string, answers: string[][] | undefined) {
    return Question.settle(requestID, answers)
  }
}
