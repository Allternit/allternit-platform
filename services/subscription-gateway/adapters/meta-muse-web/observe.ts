// Pure page observation: HTML string -> PageState. Same code path for the live browser page and offline fixtures.
// The tiny DOM engine is shared with grok-bot and chatgpt-dots (adapters/grok-bot/minidom.ts).
import { allElements, nameOf, parseHtml, queryAll, query, textOf, type El } from "../grok-bot/minidom.js";
import { NAMES, PATTERNS, SELECTORS, nameRe } from "./selectors.js";

export interface Turn { role: "user" | "assistant"; text: string }
/** approve = Muse asks yes/no (variant "approve"); hand_off = Muse needs the person to do it (takeover): never answerable here. */
export type Policy = "approve" | "hand_off";
export interface Approval { id: string; policy: Policy; text: string }
export interface ActivityEntry { id: string; tool: string; arg: string; status: "running" | "done" | "error" }
export interface Goal { id: string; title: string; state: "in_progress" | "completed"; progress?: [number, number] }
export type PageKind = "ok" | "unreachable" | "logged_out" | "rate_limited" | "blocked" | "unavailable" | "drift";
export interface PageState {
  kind: PageKind;
  detail: string;
  retryAfterMs?: number;
  composer: boolean;
  streaming: boolean;
  turns: Turn[];
  working?: string;
  activity: ActivityEntry[];
  approvals: Approval[];
  goals: Goal[];
  /** selector keys that failed to resolve (drift evidence) */
  missing: string[];
}

export const APPROVAL_ID_PREFIX = "ma-";
export function deriveId(prefix: string, text: string): string {
  let h = 5381; for (const c of text.replace(/\s+/g, " ").trim()) h = ((h * 33) ^ c.charCodeAt(0)) >>> 0;
  return prefix + h.toString(36);
}
function firstMatch(root: El, key: string): El | null {
  for (const css of SELECTORS[key].css) { const el = query(root, css); if (el) return el; }
  return null;
}
function allMatches(root: El, key: string): El[] {
  for (const css of SELECTORS[key].css) { const els = queryAll(root, css); if (els.length) return els; }
  return [];
}
const buttons = (root: El) => allElements(root).filter((e) => e.tag === "button" || e.attrs.role === "button");
const hasButton = (root: El, k: keyof typeof NAMES) => buttons(root).some((b) => nameRe(k).test(nameOf(b).trim()));

function findApprovals(root: El): Approval[] {
  const out: Approval[] = [];
  for (const card of allMatches(root, "approval")) {
    const full = textOf(card);
    const policy: Policy = card.attrs["data-approval"] === "takeover" || PATTERNS.takeover.test(full) ? "hand_off" : "approve";
    const parts = card.children.flatMap((ch) => (typeof ch === "string" ? [ch] : ch.tag === "button" || ch.tag === "span" || ch.attrs.role === "button" ? [] : [textOf(ch)]));
    const body = parts.map((t) => t.trim()).filter(Boolean).join(" ").replace(/\s+/g, " ").trim() || full;
    out.push({ id: card.attrs["data-approval-id"] ?? deriveId(APPROVAL_ID_PREFIX, `${policy}|${body}`), policy, text: body });
  }
  return out;
}

function findActivity(root: El): ActivityEntry[] {
  const log = firstMatch(root, "activityLog");
  if (!log) return [];
  const rows = SELECTORS.activityEntry.css.map((c) => queryAll(log, c)).find((r) => r.length) ?? [];
  return rows.map((row, i) => {
    const text = textOf(row);
    const [tool, ...rest] = text.split(/\s[—-]\s/);
    const status = row.attrs["data-status"] === "running" ? "running" : row.attrs["data-status"] === "error" ? "error" : "done";
    return { id: row.attrs["data-entry-id"] ?? deriveId("mact-", `${i}|${text}`), tool: tool.trim(), arg: rest.join(" — ").trim(), status } as ActivityEntry;
  }).filter((a) => a.tool);
}

function findGoals(root: El): Goal[] {
  const panel = firstMatch(root, "goals");
  if (!panel) return [];
  const rows = SELECTORS.goalRow.css.map((c) => queryAll(panel, c)).find((r) => r.length) ?? [];
  return rows.map((row) => {
    const title = textOf(row);
    const m = (row.attrs["data-progress"] ?? "").match(/^(\d+)\/(\d+)$/);
    return { id: deriveId("mg-", title), title, state: row.attrs["data-state"] === "done" ? "completed" : "in_progress", ...(m ? { progress: [Number(m[1]), Number(m[2])] as [number, number] } : {}) } as Goal;
  }).filter((g) => g.title);
}

export function classify(html: string): PageState {
  const base: PageState = { kind: "ok", detail: "", composer: false, streaming: false, turns: [], activity: [], approvals: [], goals: [], missing: [] };
  if (!html || !html.trim()) return { ...base, kind: "unreachable", detail: "empty page" };
  const root = parseHtml(html);
  const text = textOf(root);
  // Challenge and region pages may render without the app shell: check them before appRoot or they read as "loading".
  const composer0 = !!firstMatch(root, "composer");
  const alerts = allMatches(root, "alert").map(textOf).join(" | ");
  if (PATTERNS.challenge.test(alerts) || queryAll(root, "iframe[src*='challenges.cloudflare.com']").length || queryAll(root, SELECTORS.challenge.css.join(", ")).length || (PATTERNS.challenge.test(text) && !composer0)) {
    return { ...base, composer: composer0, kind: "blocked", detail: alerts || "verification challenge" };
  }
  const region = text.match(PATTERNS.unavailable);
  if (region) return { ...base, kind: "unavailable", detail: region[0] };
  if (!firstMatch(root, "appRoot")) return { ...base, kind: "unreachable", detail: "app root not present (page still loading?)" };

  const s: PageState = { ...base, composer: composer0 };
  if (PATTERNS.rateLimit.test(alerts)) return { ...s, kind: "rate_limited", detail: alerts, retryAfterMs: /resets? (at|in|on)|renews/i.test(alerts) ? 3_600_000 : 60_000 };
  if (!s.composer) {
    if (hasButton(root, "signIn") || PATTERNS.loggedOut.test(text)) return { ...s, kind: "logged_out", detail: "Log in gate visible" };
    return { ...s, kind: "drift", detail: "the composer was not found by any selector strategy", missing: ["composer"] };
  }
  s.streaming = hasButton(root, "stop");
  const userEls = new Set(allMatches(root, "userTurn"));
  const assistants = allMatches(root, "assistantTurn");
  for (const e of allElements(root)) if (userEls.has(e) || assistants.includes(e)) s.turns.push({ role: userEls.has(e) ? "user" : "assistant", text: textOf(e) });
  const w = firstMatch(root, "working");
  if (w) s.working = textOf(w);
  s.activity = findActivity(root);
  s.approvals = findApprovals(root);
  s.goals = findGoals(root);
  return s;
}
export { NAMES };
