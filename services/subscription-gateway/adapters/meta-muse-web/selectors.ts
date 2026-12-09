// meta-muse-web selector pack "muse-v1". OFFLINE ONLY: nothing here was checked against a live Muse session (Eoj has no
// Muse account, 12-04). Every key is INFERRED from public pages and press (FINDINGS-meta-muse.md, FINDINGS-muse-public-check.md):
// Muse is a chat-first agent with an Activity log ("complete audit trail of everything it has done"), goals/action plans
// with progress, and approvals. The signed-in DOM was never seen.
//   confidence "inferred" = written from public descriptions and ChatGPT/Claude conventions, unseen. The first consented live
//                           session (plan step 28) must confirm or fix each key.
//   confidence "guess"    = wording only (button/label text); expect to change.
// Nothing is "live" in this pack on purpose.
export const SELECTORS_VERSION = "muse-v1";
export type Confidence = "inferred" | "guess";
export interface KeySpec { critical: boolean; css: string[]; confidence: Confidence }

/**
 * UNVERIFIED entry URL. Evidence: ai.meta.com/muse/ is Meta's Muse page (it only links downloads) and gateway-catalog.json
 * `meta-web.loginUrl` points there; muse.ai is Meta's too ("© Meta 2026", a public "Log in" field, and Meta's launch post
 * names muse.ai as the web app). Which host serves the signed-in app is gate G-Muse-1, settled only by the live session.
 */
export const ENTRY_URL = "https://ai.meta.com/muse/"; // UNVERIFIED
/** UNVERIFIED: the host the public sign-in field was seen on. Tried only if ENTRY_URL shows no app. */
export const WEB_APP_URL = "https://muse.ai/"; // UNVERIFIED
export const ENTRY_ORIGINS = ["https://ai.meta.com", "https://muse.ai", "https://www.muse.ai"] as const; // UNVERIFIED

export const SELECTORS: Record<string, KeySpec> = {
  appRoot: { critical: true, css: ["main", "#root", "[data-testid='muse-app']"], confidence: "inferred" },
  composer: { critical: true, css: ["[data-testid='muse-composer']", "textarea[aria-label*='Muse' i]", "[contenteditable=true][role=textbox]", "textarea"], confidence: "inferred" },
  userTurn: { critical: false, css: ["[data-testid='muse-user-message']", "[data-role='user']"], confidence: "inferred" },
  assistantTurn: { critical: false, css: ["[data-testid='muse-agent-message']", "[data-role='assistant']"], confidence: "inferred" },
  alert: { critical: false, css: ["[role=alert]", "[data-testid='muse-banner']"], confidence: "inferred" },
  // Activity log: one entry per thing Muse did ("complete audit trail"). Entry state in data-status (running|done|error).
  activityLog: { critical: false, css: ["[data-testid='muse-activity-log']", "section[aria-label='Activity']"], confidence: "inferred" },
  activityEntry: { critical: false, css: ["[data-testid='muse-activity-entry']", "li"], confidence: "inferred" },
  // The one-line "working" indicator while a reply or task runs.
  working: { critical: false, css: ["[data-testid='muse-working']"], confidence: "inferred" },
  // Approval card: Muse asks before it acts (connectors can be read-only, require approval, or allow).
  approval: { critical: false, css: ["[data-testid='muse-approval']", "[role=group][data-approval]"], confidence: "inferred" },
  // Goals / action plans with progress.
  goals: { critical: false, css: ["[data-testid='muse-goals']", "section[aria-label='Goals']"], confidence: "inferred" },
  goalRow: { critical: false, css: ["[data-testid='muse-goal']", "li"], confidence: "inferred" },
  challenge: { critical: false, css: ["iframe[src*='challenges.cloudflare.com']", "iframe[src*='captcha']", "iframe[src*='recaptcha']"], confidence: "inferred" },
};

/** Accessible-name patterns (English), all wording guesses. Strings so a live driver can eval them. */
export const NAMES = {
  send: "^(send|send message)$",
  stop: "^(stop|stop generating|stop task)$",
  signIn: "^(log in|sign in|continue)$",
  approve: "^(approve|allow|allow once|yes)$",
  deny: "^(deny|decline|not now|no)$",
  activity: "^(activity|activity log)$",
  goals: "^(goals|action plan|plan)$",
} as const;
export const NAME_CONFIDENCE: Record<keyof typeof NAMES, Confidence> = { send: "guess", stop: "guess", signIn: "guess", approve: "guess", deny: "guess", activity: "guess", goals: "guess" };
export const nameRe = (k: keyof typeof NAMES) => new RegExp(NAMES[k], "i");

export const PATTERNS = {
  rateLimit: /(used|reached) (all )?(of )?your (free )?(allowance|usage|limit)|usage limit|limit reached|too many requests|rate limit|allowance (resets|renews)/i,
  // A verification step of any kind: never solved, always latches (LANE_BLOCKED).
  challenge: /verify (that )?you('| a)re (a )?human|confirm (that )?it'?s you|unusual activity|suspicious activity|captcha|security check|checkpoint|account (has been )?(suspended|restricted|locked)/i,
  unavailable: /(muse )?(is|isn'?t) (not )?available (in|for) your (region|country|location)|coming soon to your (region|country)/i,
  // Muse asking the person to take over its shared browser (passwords, payments): never answerable from here.
  takeover: /take over|enter (your )?(password|card)|sign in yourself|needs you to/i,
  loggedOut: /mobile number or email|log in to (continue|muse)/i,
} as const;
