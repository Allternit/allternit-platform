/**
 * "Needs you" prompts for agent browser runs, through gizzi's one permission
 * prompt (ctx.ask), never a second prompt system.
 *
 * Four things can hold or refuse a toolset call until a person answers:
 * - a credential approval (409/403 `kind: "credential"`): handled in index.ts
 *   with `credentialAsk` below; Approve / Allow for this run / Deny;
 * - a grouped approval for a turn's sibling calls (preflight, plan D8):
 *   `batchAsk` below; Approve N / For this task (only when offered) / Deny;
 * - `request_human` (`computer.human_requested`, and the masked box
 *   `computer.secret_requested`): Continue or Stop; the secret is typed into a
 *   masked field and goes straight to POST /computers/:id/secret. An ask with
 *   an `ask_id` names the app ("Safari needs you", Click when done or Stop)
 *   and its prompt is withdrawn when `computer.human_resumed` names that id.
 *   gizzi offers no "Bring here" and no picture: POST
 *   /computers/:id/human-window needs a person's proof, which gizzi's token
 *   is not, so done still goes to POST /computers/:id/human-done (with
 *   the `ask_id`, so it can only complete that ask);
 * - a held block (`computer.block_detected`): Continue / Re-run on my Mac /
 *   Stop through POST /computers/:id/block-resolve.
 *
 * The human and block holds arrive on the toolset events stream while the call
 * is waiting inside the executor, so a per-computer watcher listens for the
 * calls in flight and routes each event to the call whose run_id it names.
 *
 * Buttons map onto the permission reply: Approve / Continue = once, the second
 * button (Allow for this run / Re-run on my Mac) = task (surfaces as
 * ReplyData.alt), Deny / Stop = reject. A secret's value rides ReplyData.answer
 * and is never logged, put in metadata, or sent to the model.
 */
import { Log } from "@/shared/util/log"
import { Bus } from "@/shared/bus"
import { TuiEvent } from "@/cli/ui/ink-app/event"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import type { Tool } from "@/runtime/tools/builtins/tool"
import type { ApprovalCard, ComputerEvent, ExecutorClient } from "./executor-client"

const log = Log.create({ service: "computer-needs-you" })

export const CREDENTIAL_PERMISSION = "computer.credential"
export const HUMAN_PERMISSION = "computer.human"
export const BLOCK_PERMISSION = "computer.block"

type AskCtx = Pick<Tool.Context, "sessionID" | "messageID" | "abort" | "ask">

interface ButtonOption {
  reply: "once" | "task" | "reject"
  label: string
}

/** Why a person has to answer, for a run nobody can ask (gizzi run without a TTY). */
export function credentialWaitingMessage(approvalId: string, name?: string, domain?: string): string {
  const login = name && domain ? `${name} login on ${domain}` : "login"
  return [
    `Filling the ${login} needs a person's approval (approval id ${approvalId}) and this run has no one to ask.`,
    "Nothing was filled. Run it again while you can answer, and approve the login in the signed-in Allternit app. gizzi never approves a login on its own.",
  ].join(" ")
}

/** The same notice for a human or block hold that came up with nobody to ask. */
export function holdWaitingMessage(summary: string): string {
  return `${summary} This run has no one to ask, so it was left for a person: answer it from the Allternit app (the needs-you card for this run), then run again.`
}

export function credentialOf(body: { kind?: string; credential?: { name?: string; domain?: string } | null }) {
  if (body.kind !== "credential") return undefined
  return { name: body.credential?.name?.trim() || "saved", domain: body.credential?.domain?.trim() || "this site" }
}

export type CredentialDecision = { approved: false } | { approved: true; scope?: "run" }

/**
 * Ask "Fill your <name> login on <domain>?". Approve = once, Allow for this
 * run = scope "run" (this credential name + domain, this run only), Deny =
 * posts /deny and rethrows. A run nobody can ask throws a clear error naming
 * the approval id and leaves the approval pending.
 */
export async function credentialAsk(
  cred: { name: string; domain: string },
  approvalId: string,
  info: { toolset: string; member: string; computer: string },
  ctx: AskCtx,
  executor: ExecutorClient,
): Promise<CredentialDecision> {
  const summary = `Fill your ${cred.name} login on ${cred.domain}?`
  const options: ButtonOption[] = [
    { reply: "once", label: "Approve" },
    { reply: "task", label: "Allow for this run" },
    { reply: "reject", label: "Deny" },
  ]
  try {
    const data = await ctx.ask({
      permission: CREDENTIAL_PERMISSION,
      patterns: [`${cred.domain}:${cred.name}`],
      always: [],
      metadata: { summary, kind: "credential", credential: cred, approval_id: approvalId, options, ...info },
    })
    return { approved: true, scope: data && (data as PermissionNext.ReplyData).alt ? "run" : undefined }
  } catch (err) {
    // Nobody to ask (scheduled turn, dontAsk, run without a TTY): leave the approval pending for the app.
    if (err instanceof PermissionNext.UnattendedError || err instanceof PermissionNext.DeniedError) {
      throw new Error(credentialWaitingMessage(approvalId, cred.name, cred.domain))
    }
    // The person's own Deny (no message): tell the executor so the step is refused and audited.
    if (err instanceof PermissionNext.RejectedError) await executor.deny?.(approvalId, ctx.abort).catch(() => false)
    throw err
  }
}

/** A little longer than the server keeps an unanswered login approval (5 minutes). */
const LOGIN_WAIT_MS = 6 * 60_000

/**
 * The server lets only the signed-in person approve a login, and this runtime
 * can't prove it is them. A yes given in the app has already approved it; a yes
 * typed in a terminal has not, so say where to approve and wait for it.
 * True once it is approved; false when it was denied, ran out, or can't be read.
 */
export async function loginApprovedInApp(
  cred: { name: string; domain: string },
  approvalId: string,
  ctx: Pick<AskCtx, "abort"> & Partial<Pick<Tool.Context, "metadata">>,
  executor: ExecutorClient,
  pollMs = 2_000,
): Promise<boolean> {
  if (!executor.approvalStatus) return false
  const until = Date.now() + LOGIN_WAIT_MS
  let told = false
  while (!ctx.abort.aborted && Date.now() < until) {
    const status = await executor.approvalStatus(approvalId, ctx.abort).catch(() => undefined)
    if (status === "approved") return true
    if (status !== undefined && status !== "pending") return false
    if (!told) ctx.metadata?.({ title: `Approve the ${cred.name} login on ${cred.domain} in the Allternit app to continue` })
    told = true
    await new Promise((r) => setTimeout(r, pollMs))
  }
  return false
}

/** The most item labels written into a grouped prompt's text; the rest are counted. */
const BATCH_LIST_MAX = 20

/** The grouped prompt's text: the server's title, then its item labels as plain text. */
export function batchSummary(card: ApprovalCard, count: number): string {
  const title = (card.title || card.message || `Approve ${count} computer actions?`).trim()
  const labels = (card.items ?? []).map((i) => String(i.label ?? "").trim()).filter(Boolean)
  const shown = labels.slice(0, BATCH_LIST_MAX).map((l, n) => `${n + 1}. ${l}`)
  if (labels.length > BATCH_LIST_MAX) shown.push(`and ${labels.length - BATCH_LIST_MAX} more`)
  return shown.length ? `${title}\n${shown.join("\n")}` : title
}

/**
 * One prompt for a turn's grouped calls (preflight `approval`). The title and
 * labels are server text (masked, read from the screen), shown as plain text,
 * never model text. Approve N = once, For this task = task (only when the card
 * offers it), Deny = posts /deny and rethrows, so every listed call is refused.
 * Nobody to ask rethrows too (the approval stays pending for the app).
 * `permission` / `patterns` are the ones a single call of these members uses,
 * so the person's permission rules apply to the group exactly as to one call.
 * That class is not an ALT_REPLY class, so the second button arrives as the
 * permission reply "task" (read from permission.replied for this ask), not as
 * ReplyData.alt.
 */
export async function batchAsk(
  card: ApprovalCard & { approval_id: string },
  info: { permission: string; patterns: string[]; count: number; toolset: string; computer: string },
  ctx: AskCtx,
  executor: ExecutorClient,
): Promise<{ scope: "once" | "task" }> {
  const offered = card.task_grant_offered === true
  const options: ButtonOption[] = [
    { reply: "once", label: `Approve ${info.count}` },
    ...(offered ? [{ reply: "task" as const, label: "For this task" }] : []),
    { reply: "reject", label: "Deny" },
  ]
  // Which reply this ask got: permission.asked names its request (by approval
  // id), permission.replied carries "once" / "task".
  let requestID: string | undefined
  let reply: string | undefined
  const offs: Array<() => void> = []
  try {
    offs.push(
      Bus.subscribe(PermissionNext.Event.Asked, (e) => {
        if (e.properties.sessionID === ctx.sessionID && e.properties.metadata?.approval_id === card.approval_id) requestID = e.properties.id
      }),
      Bus.subscribe(PermissionNext.Event.Replied, (e) => {
        if (requestID && e.properties.requestID === requestID) reply = e.properties.reply
      }),
    )
  } catch {
    // No instance (a bare test call): only ReplyData.alt can say "task".
  }
  try {
    const data = (await ctx.ask({
      permission: info.permission,
      patterns: info.patterns,
      always: [],
      metadata: {
        summary: batchSummary(card, info.count),
        kind: "batch",
        title: card.title ?? card.message ?? "",
        items: (card.items ?? []).map((i) => String(i.label ?? "")),
        count: info.count,
        approval_id: card.approval_id,
        action_class: card.action_class ?? null,
        task_grant_offered: offered,
        options,
        toolset: info.toolset,
        computer: info.computer,
      },
    })) as PermissionNext.ReplyData | undefined
    return { scope: offered && (data?.alt || reply === "task") ? "task" : "once" }
  } catch (err) {
    // The person's own Deny: tell the executor so the listed calls are refused and audited.
    if (
      (err instanceof PermissionNext.RejectedError && !(err instanceof PermissionNext.UnattendedError)) ||
      err instanceof PermissionNext.CorrectedError
    ) {
      await executor.deny?.(card.approval_id, ctx.abort).catch(() => false)
    }
    throw err
  } finally {
    for (const off of offs) off()
  }
}

/** A call in flight that the watcher can route an event to. */
export interface Listener {
  ctx: AskCtx
  executor: ExecutorClient
  /** Who is driving, for "<bot> needs you". */
  botName: string
  /** The run the call belongs to (events name it); defaults to the session id. */
  runId?: string
  /** Ends the waiting call with this error (the person chose Stop). */
  stop(err: Error): void
  /** The person chose "Re-run on my Mac" for this run: where, and the held run's id. */
  rerun?: { computerId: string; fromRunId: string; runtimeId?: string }
}

interface Watch {
  listeners: Map<string, Listener>
  abort: AbortController
  seen: Set<string>
  inflight: number
  linger?: ReturnType<typeof setTimeout>
}

const watches = new Map<string, Watch>()
const LINGER_MS = 30_000

/**
 * Listen for this computer's needs-you events while `listener`'s call is in
 * flight. One stream per computer, kept 30 s after the last call so a run of
 * clicks does not reconnect each time. Returns the release function.
 */
export function watchNeedsYou(computerId: string, listener: Listener): () => void {
  if (!listener.executor.events) return () => {}
  let w = watches.get(computerId)
  if (!w) {
    w = { listeners: new Map(), abort: new AbortController(), seen: new Set(), inflight: 0 }
    watches.set(computerId, w)
    void pump(computerId, w, listener.executor)
  }
  if (w.linger) clearTimeout(w.linger)
  w.linger = undefined
  w.inflight++
  // Events name the run, which is the session id only for its first run
  // (index.ts starts `<session>:g<n>` after a stop, `<session>:rerun:<id>` after a block).
  const key = listener.runId ?? listener.ctx.sessionID
  w.listeners.set(key, listener)
  const watch = w
  return () => {
    if (watch.listeners.get(key) === listener) watch.listeners.delete(key)
    if (--watch.inflight > 0) return
    watch.linger = setTimeout(() => {
      watch.abort.abort()
      if (watches.get(computerId) === watch) watches.delete(computerId)
    }, LINGER_MS)
    watch.linger.unref?.()
  }
}

async function pump(computerId: string, w: Watch, executor: ExecutorClient) {
  while (!w.abort.signal.aborted) {
    try {
      for await (const ev of executor.events!(computerId, w.abort.signal)) {
        void route(computerId, w, ev)
      }
    } catch (err) {
      if (w.abort.signal.aborted) return
      log.info("events stream dropped", { computerId, error: err instanceof Error ? err.message : String(err) })
    }
    // The stream ended (server restart, proxy cut): reconnect after a beat.
    await new Promise((r) => setTimeout(r, 2_000))
  }
}

const API_KEY_NOTICE = "Gizzi is signed in with an API key, which can't answer for you. Run gizzi login, or answer in the Allternit app."
const NOT_SENT_NOTICE = "Your answer didn't go through. Answer in the Allternit app."

/** A short message in the terminal UI (and any client on the event bus). Never throws. */
function notice(message: string) {
  log.warn("needs-you answer not sent", { message })
  try {
    void Bus.publish(TuiEvent.ToastShow, { message, variant: "error", duration: 10_000 }).catch(() => {})
  } catch {
    // No instance (a bare test call): the log line is all there is.
  }
}

/** Needs-you asks with a prompt open here, by the server's `ask_id`. */
const openAsks = new Map<string, { requestID?: string; closed: boolean }>()

function withdrawAsk(requestID: string) {
  void PermissionNext.withdraw(requestID).catch(() => {})
}

/** Follow one ask's prompt so it can be taken back if the ask closes somewhere else. */
function trackAsk(askId: string, sessionID: string) {
  const open: { requestID?: string; closed: boolean } = { closed: false }
  openAsks.set(askId, open)
  let off: (() => void) | undefined
  try {
    off = Bus.subscribe(PermissionNext.Event.Asked, (e) => {
      if (e.properties.sessionID !== sessionID || e.properties.metadata?.ask_id !== askId) return
      open.requestID = e.properties.id
      if (open.closed) withdrawAsk(open.requestID)
    })
  } catch {
    // No instance (a bare test call): there is no prompt to take back.
  }
  return {
    get closed() {
      return open.closed
    },
    release() {
      off?.()
      if (openAsks.get(askId) === open) openAsks.delete(askId)
    },
  }
}

/** Answered on another surface, timed out or cancelled. */
function closeAsk(askId: string) {
  const open = openAsks.get(askId)
  if (!open) return
  open.closed = true
  if (open.requestID) withdrawAsk(open.requestID)
}

async function route(computerId: string, w: Watch, ev: ComputerEvent) {
  // Before the listener lookup: the call that asked may already have returned.
  if (ev.type === "computer.human_resumed") {
    if (typeof ev.data?.ask_id === "string") closeAsk(ev.data.ask_id)
    return
  }
  const runId = typeof ev.data?.run_id === "string" ? ev.data.run_id : undefined
  if (!runId) return
  const listener = w.listeners.get(runId)
  if (!listener) return
  const key = `${ev.type}:${runId}:${ev.ts ?? ""}`
  if (w.seen.has(key)) return
  w.seen.add(key)
  if (w.seen.size > 200) w.seen.delete(w.seen.values().next().value!)
  try {
    if (ev.type === "computer.block_detected") await onBlock(computerId, listener, ev)
    else if (ev.type === "computer.secret_requested") await onSecret(computerId, listener, ev)
    else if (ev.type === "computer.human_requested") await onHuman(computerId, listener, ev)
  } catch (err) {
    // Never include event data that could carry a value: type and message only.
    log.info("needs-you prompt failed", { type: ev.type, error: err instanceof Error ? err.message : String(err) })
  }
}

/** Ask; true = the person answered, false = refused. Nobody-to-ask is not a refusal: the hold is left for the app. */
async function askButtons(
  listener: Listener,
  permission: string,
  pattern: string,
  summary: string,
  options: ButtonOption[],
  metadata: Record<string, unknown>,
): Promise<{ reply: "once" | "task" | "reject"; answer?: string } | "nobody"> {
  try {
    const data = (await listener.ctx.ask({
      permission,
      patterns: [pattern],
      always: [],
      metadata: { summary, options, ...metadata },
    })) as PermissionNext.ReplyData | undefined
    return { reply: data?.alt ? "task" : "once", answer: data?.answer }
  } catch (err) {
    if (err instanceof PermissionNext.UnattendedError || err instanceof PermissionNext.DeniedError) return "nobody"
    if (err instanceof PermissionNext.RejectedError || err instanceof PermissionNext.CorrectedError) return { reply: "reject" }
    throw err
  }
}

function stopped(what: string) {
  return new PermissionNext.CorrectedError(what)
}

async function onHuman(computerId: string, l: Listener, ev: ComputerEvent) {
  const reason = String(ev.data.reason ?? "").trim().slice(0, 300) || "it needs a hand"
  // Set by a server that names the ask and the app; without it the prompt is the older one.
  const askId = typeof ev.data.ask_id === "string" && ev.data.ask_id ? ev.data.ask_id : undefined
  const app = askId && typeof ev.data.app?.name === "string" ? ev.data.app.name.trim().slice(0, 80) : ""
  const done = askId ? "Click when done" : "Continue"
  // Safari setup on the Mac: show the driver's steps; the person answers after doing them.
  const steps: string[] = ev.data.kind === "safari_profile" && Array.isArray(ev.data.steps)
    ? ev.data.steps.map((x: unknown) => (typeof x === "string" ? x : String((x as any)?.text ?? (x as any)?.title ?? ""))).filter(Boolean)
    : []
  const summary =
    `${app || l.botName} needs you: ${reason}` +
    (steps.length ? `\n${steps.map((t, i) => `${i + 1}. ${t}`).join("\n")}\nDo these on your Mac, then choose ${done}.` : "") +
    // A terminal cannot show the picture; say where it is.
    (askId && ev.data.picture === true ? `\nTo see ${app || "it"} and type into it, open this run in the Allternit app (desktop, web or phone).` : "")
  const open = askId ? trackAsk(askId, l.ctx.sessionID) : undefined
  let answer: Awaited<ReturnType<typeof askButtons>>
  try {
    answer = await askButtons(
      l,
      HUMAN_PERMISSION,
      `human:${ev.data.run_id}`,
      summary,
      [
        { reply: "once", label: done },
        { reply: "reject", label: "Stop" },
      ],
      {
        kind: "human",
        reason,
        computer: computerId,
        live_view: true,
        ...(askId ? { ask_id: askId, ...(app ? { app } : {}) } : {}),
        ...(steps.length ? { human_kind: "safari_profile", steps } : {}),
      },
    )
  } finally {
    open?.release()
  }
  // Closed elsewhere: there is nothing left to answer.
  if (answer === "nobody" || open?.closed) return
  // Done and Stop both release the waiting call; Stop then ends it.
  // With `ask_id`, a 409 (already answered) changes nothing on the server and needs no notice.
  const sent = await l.executor.humanDone?.(computerId, l.ctx.abort, askId).catch(() => "failed" as const)
  // The prompt is gone but the agent may still be waiting: say so.
  if (sent === "machine_caller") notice(API_KEY_NOTICE)
  else if (sent === "failed" && !l.ctx.abort.aborted) notice(NOT_SENT_NOTICE)
  if (answer.reply === "reject") l.stop(stopped("The person stopped the run at a human hand-off."))
}

async function onSecret(computerId: string, l: Listener, ev: ComputerEvent) {
  const label = String(ev.data.label ?? ev.data.reason ?? "a value").trim().slice(0, 200)
  const domain = String(ev.data.domain ?? "").trim()
  const field = String(ev.data.field ?? "").trim()
  const summary = `${l.botName} needs you: ${label}${domain ? ` (${domain})` : ""}`
  const answer = await askButtons(
    l,
    HUMAN_PERMISSION,
    `secret:${ev.data.run_id}`,
    summary,
    [
      { reply: "once", label: "Send" },
      { reply: "reject", label: "Cancel" },
    ],
    // `secret: true` asks the client for a masked input; the typed value comes back as the reply's answer.
    { kind: "secret", secret: true, mask: true, label, field, domain, computer: computerId },
  )
  if (answer === "nobody") return
  if (answer.reply === "reject") {
    await l.executor.supplySecret?.(computerId, { cancel: true }, l.ctx.abort).catch(() => false)
    return
  }
  if (!answer.answer) {
    // This client has no masked input: the box stays open in the live view until it times out.
    log.info("secret requested; no masked input in this client, left for the live view")
    return
  }
  // The value goes straight to the executor's masked-box route; it is not kept anywhere here.
  await l.executor.supplySecret?.(computerId, { text: answer.answer }, l.ctx.abort).catch(() => false)
}

async function onBlock(computerId: string, l: Listener, ev: ComputerEvent) {
  const domain = String(ev.data.domain ?? "this site")
  const targets: Array<{ computer_id: string; name?: string; runtime_id?: string }> = Array.isArray(ev.data.rerun_targets) ? ev.data.rerun_targets : []
  const target = targets[0]
  const options: ButtonOption[] = [
    { reply: "once", label: "Continue" },
    ...(target ? [{ reply: "task" as const, label: "Re-run on my Mac" }] : []),
    { reply: "reject", label: "Stop" },
  ]
  const answer = await askButtons(l, BLOCK_PERMISSION, `block:${domain}`, `${domain} blocked ${l.botName}`, options, {
    kind: "block",
    domain,
    block_kind: ev.data.kind,
    rerun_targets: targets,
    computer: computerId,
  })
  if (answer === "nobody") return
  if (answer.reply === "task" && target) {
    const res = await l.executor.blockResolve?.(computerId, { action: "rerun", rerun_target: target.computer_id }, l.ctx.abort)
    // Gizzi reaches only the runtime behind its own API base (no per-runtime relay), so the
    // run starts there addressed by the target's computer id; `runtime_id` is kept for when
    // gizzi can relay to a Mac's own runtime. A 404 computer_unavailable surfaces as the
    // toolset call's error below.
    if (res?.ok) {
      l.rerun = { computerId: target.computer_id, fromRunId: res.run_id ?? String(ev.data.run_id), runtimeId: target.runtime_id }
    }
    return
  }
  const action = answer.reply === "reject" ? "stop" : "continue"
  await l.executor.blockResolve?.(computerId, { action }, l.ctx.abort)
  if (action === "stop") l.stop(stopped(`The person stopped the run: ${domain} blocked it.`))
}
