// Muse web AAI provider (lane ui_bridge, guarantee best_effort, mode linked). OFFLINE ONLY: not checked live.
// Observes the Muse web page through a MuseDriver (live browser or offline replay) and emits normalized envelopes.
// Event guarantees are best_effort / inferred, NEVER exact. Drift and challenges latch the provider (stop); a usage
// limit sets a cooldown. Approvals are only ever answered by a human actor; takeover ("hand off") items never are.
// Pacing reuses the SDK Pacer. Pattern: adapters/chatgpt-dots/provider.ts (Muse is one agent with one thread, not a dot list).
import { createPacer, PacingCapExceeded } from "@allternit/subscription-adapter-sdk";
import {
  BaseAaiProvider, fail, ok,
  type AaiResult, type AgentCapabilityManifest, type AgentDetail, type AgentIdentity, type AgentSummary, type AAIError, type Approval,
  type ApprovalsInput, type ApprovalsResult, type CancelResult, type CursoredEvent, type EventsInput, type EventsResult, type GatewayEvent,
  type HealthResult, type MessageInput, type MessageResult, type OpenContextInput, type OpenContextResult, type TaskInfo,
} from "@allternit/agent-gateway";
import { ADAPTER_ID, AGENT_ID, APP_NAME, CAPABILITIES, PACING } from "./manifest.js";
import { DriverError, type MuseDriver } from "./driver.js";
import { classify, type PageState, type Policy } from "./observe.js";
import { NAMES, SELECTORS_VERSION } from "./selectors.js";

export const MAIN_AGENT = `${AGENT_ID}:main`;

export interface MetaMuseProviderOptions {
  driver: MuseDriver;
  /** false disables human-like waits (tests/replay only; caps still apply). Default true. */
  pacing?: boolean;
  pollMs?: number;
  replyTimeoutMs?: number;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
  random?: () => number;
}

interface Ctx {
  id: string; threadId: string; closed: boolean;
  events: CursoredEvent[]; seq: number; baseline: number;
  seen: Map<number, { text: string; completed: boolean }>;
  goals: Map<string, string>; steps: Map<string, string>; currentCorr?: string; msgN: number; activity: boolean;
  done: Map<string, Promise<AaiResult<MessageResult>>>; lock: Promise<unknown>; sending: number;
}
interface Stored { approval: Approval; id: string; policy: Policy; ctxId?: string }

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export class MetaMuseProvider extends BaseAaiProvider {
  readonly adapterId = ADAPTER_ID;
  private ctxs = new Map<string, Ctx>();
  private n = 0;
  private halted: AAIError | undefined;
  private cooldownUntil = 0;
  private everLoggedIn = false;
  private approvalsStore = new Map<string, Stored>();
  private pacer: ReturnType<typeof createPacer>;
  private o: Required<Omit<MetaMuseProviderOptions, "driver">> & { driver: MuseDriver };

  constructor(opts: MetaMuseProviderOptions) {
    super();
    this.o = { pacing: true, pollMs: 300, replyTimeoutMs: 120_000, now: Date.now, sleep: (ms) => new Promise((r) => setTimeout(r, ms)), random: Math.random, ...opts };
    this.pacer = createPacer(PACING, { now: this.o.now, rng: this.o.random, sleep: this.o.pacing ? this.o.sleep : async () => {} });
  }

  /** After a selector-pack update / the user resolving a challenge, clear a latched drift/block. */
  clearHalt() { this.halted = undefined; }

  // ---------- identity ----------
  private state(): "blocked" | "linked" { return this.halted ? "blocked" : "linked"; }
  private isOurs(agentId: string) { return agentId === AGENT_ID || agentId === MAIN_AGENT; }

  async list(): Promise<AaiResult<AgentSummary[]>> {
    return ok([{ agentId: MAIN_AGENT, displayName: APP_NAME, vendor: "meta", state: this.state() }]);
  }
  async get(agentId: string): Promise<AaiResult<AgentDetail>> {
    if (!this.isOurs(agentId)) return fail("UNKNOWN", `No such agent ${agentId}`);
    return ok({ agentId, displayName: APP_NAME, vendor: "meta", state: this.state(), remoteIds: {}, capabilities: CAPABILITIES });
  }
  async capabilities(agentId: string): Promise<AaiResult<AgentCapabilityManifest>> {
    return this.isOurs(agentId) ? ok(CAPABILITIES) : fail("UNKNOWN", `No such agent ${agentId}`);
  }
  async identity(agentId: string): Promise<AaiResult<AgentIdentity>> {
    if (!this.isOurs(agentId)) return fail("UNKNOWN", `No such agent ${agentId}`);
    return ok({ agentId, displayName: APP_NAME, vendor: "meta", lookPack: "muse" } as AgentIdentity);
  }

  // ---------- page gate ----------
  private async check(allowRateLimited = false): Promise<AaiResult<PageState>> {
    if (this.halted) return { ok: false, error: this.halted };
    let html: string;
    try {
      await this.o.driver.connect();
      html = await this.o.driver.html();
    } catch (e) {
      if (e instanceof DriverError) {
        if (e.fault === "not_trusted") return fail("AUTH_REQUIRED", e.message);
        if (e.fault === "consent_required") return fail("LANE_BLOCKED", e.message);
        return fail("VENDOR_UNAVAILABLE", e.fault === "not_running" ? `${APP_NAME}: the Muse browser session is not open. Connect it and sign in, then try again.` : e.message);
      }
      return fail("VENDOR_UNAVAILABLE", `Could not read Muse: ${(e as Error).message}`);
    }
    const st = classify(html);
    switch (st.kind) {
      case "ok": this.everLoggedIn = true; return ok(st);
      case "unreachable": return fail("VENDOR_UNAVAILABLE", `Muse is not ready (${st.detail}).`);
      case "unavailable": return fail("VENDOR_UNAVAILABLE", `Muse says it is not available for this account (${st.detail}).`, { details: { banner: st.detail } });
      case "logged_out":
        return fail(this.everLoggedIn ? "AUTH_REVOKED" : "AUTH_REQUIRED", "Muse is signed out. Sign in in the Muse browser window yourself, then reconnect.");
      case "rate_limited": {
        this.cooldownUntil = this.o.now() + (st.retryAfterMs ?? 60_000);
        if (allowRateLimited) return ok(st);
        return fail("RATE_LIMITED", "Muse reports its usage allowance is used up. Allternit will wait before sending again.", { retryAfterMs: st.retryAfterMs, details: { banner: st.detail } });
      }
      case "blocked":
        // A verification step of any kind: latched, never retried, never solved.
        this.halted = { code: "LANE_BLOCKED", retryable: false, humanMessage: "Muse is asking for verification or reports unusual activity. Allternit has stopped and will not attempt it; please resolve it in the browser yourself.", details: { banner: st.detail } };
        return { ok: false, error: this.halted };
      case "drift":
        this.halted = { code: "ADAPTER_DRIFT", retryable: false, humanMessage: `Muse's screen no longer matches what this adapter expects (selectors ${SELECTORS_VERSION}, never checked live). Allternit has stopped driving it until the adapter is updated.`, details: { missing: st.missing, selectorsVersion: SELECTORS_VERSION, detail: st.detail } };
        return { ok: false, error: this.halted };
    }
  }
  private cooldown(): AaiResult<never> | undefined {
    const left = this.cooldownUntil - this.o.now();
    return left > 0 ? fail("RATE_LIMITED", "Muse usage-allowance cooldown in effect.", { retryAfterMs: left }) : undefined;
  }
  private drift(missing: string): AaiResult<never> {
    this.halted = { code: "ADAPTER_DRIFT", retryable: false, humanMessage: `Muse's ${missing.replace("_", " ")} control was not found. Allternit has stopped driving it until the adapter is updated.`, details: { missing: [missing], selectorsVersion: SELECTORS_VERSION } };
    return { ok: false, error: this.halted };
  }

  // ---------- events ----------
  private push(c: Ctx, type: GatewayEvent["type"], guarantee: GatewayEvent["guarantee"], payload: Record<string, unknown>, source: GatewayEvent["source"] = "vendor", corr?: string) {
    c.seq += 1;
    const correlationId = corr ?? c.currentCorr ?? `obs-${c.id}`;
    c.events.push({
      cursor: String(c.seq),
      event: {
        type, botId: MAIN_AGENT, threadId: c.threadId, generationId: String(c.msgN), source, vendor: "meta", adapter: ADAPTER_ID, lane: "ui_bridge",
        remoteEventId: `${c.id}:${c.seq}`, remoteContextId: c.id, causationId: correlationId, correlationId, guarantee,
        at: new Date(this.o.now()).toISOString(), payload,
      },
    });
  }

  /** Diff a page snapshot into events (idempotent: repeated calls with the same page emit nothing). */
  private observe(c: Ctx, st: PageState) {
    st.turns.forEach((t, i) => {
      if (i < c.baseline || t.role !== "assistant") return;
      const prev = c.seen.get(i) ?? { text: "", completed: false };
      if (t.text !== prev.text) {
        if (!c.activity) { c.activity = true; this.push(c, "agent.activity.started", "inferred", { state: "streaming", ...(st.working ? { label: st.working } : {}) }); }
        const grew = t.text.startsWith(prev.text);
        this.push(c, "agent.message.delta", "best_effort", { text: grew ? t.text.slice(prev.text.length) : t.text, turnIndex: i, ...(grew ? {} : { replace: true }) });
        prev.text = t.text;
      }
      const last = i === st.turns.length - 1;
      if (!prev.completed && !(last && st.streaming) && t.text) {
        prev.completed = true;
        this.push(c, "agent.message.completed", "inferred", { text: t.text, turnIndex: i });
        c.activity = false;
      }
      c.seen.set(i, prev);
    });
    // Activity log: each entry is a step (the card's "step" item); a status change re-emits the same entryId.
    for (const a of st.activity) {
      if (c.steps.get(a.id) === a.status) continue;
      c.steps.set(a.id, a.status);
      this.push(c, "agent.tool.called", "inferred", { kind: "activity", entryId: a.id, tool: a.tool, arg: a.arg, status: a.status });
    }
    for (const g of st.goals) {
      const key = `${g.state}|${g.progress?.join("/") ?? ""}`;
      if (c.goals.get(g.id) === key) continue;
      c.goals.set(g.id, key);
      this.push(c, "agent.task.updated", "inferred", { taskId: g.id, title: g.title, state: g.state, ...(g.progress ? { progress: g.progress } : {}) });
    }
    this.syncApprovals(st, c);
  }

  private syncApprovals(st: PageState, c?: Ctx) {
    const present = new Set(st.approvals.map((a) => a.id));
    for (const a of st.approvals) {
      const cur = this.approvalsStore.get(a.id);
      if (!cur || cur.approval.state !== "pending") {
        const action = a.text;
        this.approvalsStore.set(a.id, { id: a.id, policy: a.policy, ctxId: c?.id, approval: { authority: "vendor", actor: MAIN_AGENT, action, threadId: c?.threadId ?? "", remoteRef: a.id, state: "pending" } });
        // approve = Muse wants a yes/no (variant "approve"). hand_off = it cannot proceed; the person must do it (variant "handoff", needsYou).
        if (c) this.push(c, "agent.approval.requested", "inferred", { approvalId: a.id, action, policy: a.policy, variant: a.policy === "hand_off" ? "handoff" : "approve", needsYou: a.policy === "hand_off" });
      }
    }
    for (const s of this.approvalsStore.values()) {
      if (s.approval.state === "pending" && !present.has(s.id)) {
        s.approval = { ...s.approval, state: "cancelled" };
        if (c) this.push(c, "agent.approval.resolved", "inferred", { approvalId: s.id, outcome: "unknown", where: "in_app", policy: s.policy });
      }
    }
  }

  // ---------- context ----------
  async contextOpen(input: OpenContextInput): Promise<AaiResult<OpenContextResult>> {
    if (input.adoptContextId) return fail("UNSUPPORTED", "Muse's thread cannot be adopted by id; its own thread is opened.");
    if (!this.isOurs(input.agentId)) return fail("CONTEXT_NOT_FOUND", `No such agent ${input.agentId}`);
    // One thread: a new context replaces an idle open one (the thread stays in Muse, it is only no longer driven).
    const open = [...this.ctxs.values()].filter((c) => !c.closed);
    if (open.some((c) => c.sending > 0)) return this.busy();
    const cd = this.cooldown(); if (cd) return cd;
    const g = await this.check(); if (!g.ok) return g;
    if (open.length && g.value.streaming) return this.busy();
    for (const o of open) o.closed = true;
    await this.pacer.beforeAction();
    if (!(await this.o.driver.openThread())) return fail("CONTEXT_NOT_FOUND", "Could not open the Muse thread.");
    const after = await this.check(); if (!after.ok) return after;
    // Random suffix: after a gateway restart the counter starts over, and a new context must never take the id of a lost one.
    const id = `mm-ctx-${++this.n}-${Math.random().toString(36).slice(2, 8)}`;
    const c: Ctx = {
      id, threadId: input.threadId ?? id, closed: false, events: [], seq: 0,
      baseline: after.value.turns.length, seen: new Map(), goals: new Map(), steps: new Map(), msgN: 0, activity: false, done: new Map(), lock: Promise.resolve(), sending: 0,
    };
    // Entries already on screen are history, not new steps.
    for (const a of after.value.activity) c.steps.set(a.id, a.status);
    this.ctxs.set(id, c);
    this.push(c, "agent.context.opened", "best_effort", { title: input.title ?? null }, "allternit", id);
    this.syncApprovals(after.value, c);
    return ok({ contextId: id, isolation: CAPABILITIES.context.isolation, guarantee: CAPABILITIES.guarantee, resumed: false });
  }

  private busy(): AaiResult<never> {
    return fail("CONTEXT_BUSY", `${APP_NAME} is still answering in another conversation. Try again when that reply finishes.`, { retryAfterMs: 30_000 });
  }
  private live(id: string): AaiResult<Ctx> {
    const c = this.ctxs.get(id);
    return c && !c.closed ? ok(c) : fail("CONTEXT_NOT_FOUND", "No such open Muse conversation.");
  }

  async contextMessage(input: MessageInput): Promise<AaiResult<MessageResult>> {
    const l = this.live(input.contextId); if (!l.ok) return l;
    const c = l.value;
    const prior = c.done.get(input.correlationId);
    if (prior) return prior; // idempotent: replays (sequential or concurrent) return the first result
    c.sending += 1;
    const run = c.lock.then(() => this.sendOne(c, input)).finally(() => { c.sending -= 1; });
    c.lock = run.catch(() => undefined);
    c.done.set(input.correlationId, run);
    return run;
  }

  private async sendOne(c: Ctx, input: MessageInput): Promise<AaiResult<MessageResult>> {
    const cd = this.cooldown(); if (cd) return cd;
    const g = await this.check(); if (!g.ok) return g;
    try { await this.pacer.beforeTask(); }
    catch (e) {
      if (e instanceof PacingCapExceeded) return fail("RATE_LIMITED", `Allternit's own pacing limit for Muse (${e.cap.replace(/_/g, " ")}) was reached.`, { retryAfterMs: (e.retryAfterS ?? 600) * 1000 });
      throw e;
    }
    const sendIndex = g.value.turns.length;
    await this.pacer.beforeAction();
    if (!(await this.o.driver.typeText(input.text))) return this.drift("composer");
    await this.pacer.beforeAction();
    if (!(await this.o.driver.clickButton(NAMES.send))) return this.drift("send_button");
    c.msgN += 1; c.currentCorr = input.correlationId;
    this.push(c, "agent.activity.started", "best_effort", { state: "sent" }, "allternit", input.correlationId);
    const messageId = `mm-msg-${c.id}-${c.msgN}`;
    const deadline = this.o.now() + this.o.replyTimeoutMs;
    let reply: string | undefined;
    for (;;) {
      const st = await this.check(true); if (!st.ok) return st;
      this.observe(c, st.value);
      const a = st.value.turns.slice(sendIndex + 1).find((t) => t.role === "assistant");
      if (a && a.text && !st.value.streaming) { reply = a.text; break; }
      // Muse waiting on an approval may never finish: the deadline returns with no reply and the card is in events().
      if (this.o.now() >= deadline) break;
      await this.o.sleep(this.o.pollMs);
    }
    return ok({ messageId, correlationId: input.correlationId, reply, guarantee: CAPABILITIES.guarantee });
  }

  async contextCancel(input: { contextId: string }): Promise<AaiResult<CancelResult>> {
    const l = this.live(input.contextId); if (!l.ok) return l;
    const g = await this.check(true); if (!g.ok) return g;
    if (g.value.streaming) await this.o.driver.clickButton(NAMES.stop);
    const after = await this.check(true); if (!after.ok) return after;
    this.observe(l.value, after.value);
    return ok({ confirmed: !after.value.streaming });
  }

  async contextClose(input: { contextId: string }): Promise<AaiResult<{ closed: boolean }>> {
    const c = this.ctxs.get(input.contextId);
    if (!c) return fail("CONTEXT_NOT_FOUND", "No such Muse conversation.");
    c.closed = true; // UI is left as-is: closing never deletes the thread or resets Muse's memory
    return ok({ closed: true });
  }

  async events(input: EventsInput): Promise<AaiResult<EventsResult>> {
    const l = this.live(input.contextId); if (!l.ok) return l;
    const c = l.value;
    const g = await this.check(true); if (!g.ok) return g;
    this.observe(c, g.value);
    const from = Number(input.cursor ?? 0) || 0;
    const evs = c.events.filter((e) => Number(e.cursor) > from).slice(0, input.limit ?? 500);
    return ok({ events: evs, nextCursor: evs.length ? evs[evs.length - 1].cursor : String(from) });
  }

  // ---------- tasks (goals, read-only) ----------
  async tasks(input: { agentId: string }): Promise<AaiResult<TaskInfo[]>> {
    if (!this.isOurs(input.agentId)) return fail("UNKNOWN", `No such agent ${input.agentId}`);
    const open = [...this.ctxs.values()].find((c) => !c.closed);
    if (!open) { const g0 = await this.check(true); if (!g0.ok) return g0; await this.pacer.beforeAction(); if (!(await this.o.driver.openThread())) return fail("CONTEXT_NOT_FOUND", "Could not open the Muse thread."); }
    await this.pacer.beforeAction();
    await this.o.driver.showGoals();
    const g = await this.check(true); if (!g.ok) return g;
    if (open) this.observe(open, g.value);
    return ok(g.value.goals.map((t) => ({ taskId: t.id, title: t.title, state: t.state })));
  }

  // ---------- approvals ----------
  async approvals(input: ApprovalsInput): Promise<AaiResult<ApprovalsResult>> {
    if (input.op === "list") {
      const g = await this.check(true); if (!g.ok) return g;
      const c = input.contextId ? this.ctxs.get(input.contextId) : [...this.ctxs.values()].find((x) => !x.closed);
      this.syncApprovals(g.value, c);
      return ok({ approvals: [...this.approvalsStore.values()].map((s) => s.approval) });
    }
    if (input.actor.type !== "human") return fail("APPROVAL_REQUIRED", "Only a person can answer a Muse approval. Allternit never auto-approves.");
    const s = this.approvalsStore.get(input.approvalId);
    if (!s) return fail("UNKNOWN", "No such approval is known. List approvals first.");
    if (s.approval.state !== "pending") return fail("SYNC_CONFLICT", `That approval is already ${s.approval.state}.`);
    if (s.policy === "hand_off") return fail("POLICY_DENIED", "Muse has handed this to you (for example a password or a payment). Do it yourself in Muse; Allternit cannot.");
    const g = await this.check(true); if (!g.ok) return g;
    if (!g.value.approvals.some((a) => a.id === s.id)) { this.syncApprovals(g.value); return fail("SYNC_CONFLICT", "That request is no longer showing in Muse."); }
    const clicked = await this.o.driver.clickButton(input.decision === "approve" ? NAMES.approve : NAMES.deny, { withinText: escapeRe(s.approval.action.slice(0, 60)) });
    if (!clicked) return this.drift("approval_button");
    s.approval = { ...s.approval, state: input.decision === "approve" ? "approved" : "denied" };
    const c = s.ctxId ? this.ctxs.get(s.ctxId) : undefined;
    if (c) this.push(c, "agent.approval.resolved", "inferred", { approvalId: s.id, outcome: s.approval.state, actorId: input.actor.id, policy: s.policy }, "allternit");
    return ok({ resolved: s.approval });
  }

  // ---------- health ----------
  async health(_i: { agentId?: string }): Promise<AaiResult<HealthResult>> {
    const g = await this.check(true);
    if (!g.ok) return ok({ status: "down", lane: "ui_bridge", detail: `${g.error.code}: ${g.error.humanMessage}` });
    const cool = this.cooldownUntil > this.o.now();
    return ok({ status: cool ? "degraded" : "healthy", lane: "ui_bridge", detail: cool ? "usage-allowance cooldown" : undefined });
  }
}
