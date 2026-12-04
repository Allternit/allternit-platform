// Fixture markup builder for the Muse web UI. INFERRED, OFFLINE: nobody on the team has a Muse account, so every element
// here is written from public descriptions (chat, Activity log, goals, approvals), never copied from a real page.
// All text is placeholder; no ids, urls or avatars from a real account. Generated .html files carry the same marker.
export interface Scenario {
  turns?: Array<{ role: "user" | "assistant"; text: string }>;
  streaming?: boolean;
  composerText?: string;
  banner?: string;
  working?: string;
  activity?: Array<{ text: string; status?: "running" | "done" | "error" }>;
  approval?: { kind: "approve" | "takeover"; text: string };
  goals?: Array<{ title: string; state: "in_progress" | "done"; progress?: string }>;
  loggedOut?: boolean;
  challenge?: boolean;
  unavailable?: boolean;
  drift?: "composer";
}
export const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const MARK = "<!-- INFERRED fixture: Muse markup was never observed (no account). -->";
const shell = (inner: string) => `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Muse</title></head><body>${MARK}${inner}</body></html>`;

const turn = (t: { role: string; text: string }) => t.role === "user"
  ? `<div data-testid="muse-user-message">${esc(t.text)}</div>`
  : `<div data-testid="muse-agent-message"><p>${esc(t.text)}</p></div>`;

export function renderPage(s: Scenario = {}): string {
  if (s.loggedOut) return shell(`<header><button type="button">Log in</button></header><main><h1>Your Personal AI Agent</h1><label>Mobile number or email (required)<input type="text"></label><button type="button">Continue</button></main>`);
  if (s.challenge) return shell(`<main><h1>Verify you are human</h1><iframe src="https://challenges.cloudflare.com/turnstile/v0/b/abc123" title="verification"></iframe><p>Complete the security check to continue.</p></main>`);
  if (s.unavailable) return shell(`<main><h1>Muse isn't available in your region yet</h1></main>`);
  const banner = s.banner ? `<div data-testid="muse-banner" role="alert"><p>${esc(s.banner)}</p></div>` : "";
  const working = s.working ? `<div data-testid="muse-working">${esc(s.working)}</div>` : "";
  const act = s.activity ? `<section aria-label="Activity" data-testid="muse-activity-log"><ul>${s.activity.map((a) => `<li data-testid="muse-activity-entry" data-status="${a.status ?? "done"}">${esc(a.text)}</li>`).join("")}</ul></section>` : "";
  const goals = s.goals ? `<section aria-label="Goals" data-testid="muse-goals"><ul>${s.goals.map((g) => `<li data-testid="muse-goal" data-state="${g.state}"${g.progress ? ` data-progress="${g.progress}"` : ""}>${esc(g.title)}</li>`).join("")}</ul></section>` : "";
  const appr = s.approval
    ? `<div role="group" data-testid="muse-approval" data-approval="${s.approval.kind}"><span>${s.approval.kind === "takeover" ? "Muse needs you" : "Approval needed"}</span><p>${esc(s.approval.text)}</p>` +
      (s.approval.kind === "takeover" ? `<button type="button">Take over</button>` : `<button type="button">Approve</button><button type="button">Deny</button>`) + `</div>`
    : "";
  const action = s.streaming ? `<button type="button" aria-label="Stop">Stop</button>` : `<button type="submit" aria-label="Send">Send</button>`;
  const composer = `<form>` + (s.drift === "composer"
    ? `<div class="composer-x9">${esc(s.composerText ?? "")}</div>`
    : `<textarea data-testid="muse-composer" aria-label="Message Muse">${esc(s.composerText ?? "")}</textarea>`) + action + `</form>`;
  return shell(`<main>${banner}${working}<div id="thread">${(s.turns ?? []).map(turn).join("")}${appr}</div>${act}${goals}${composer}</main>`);
}

export const SCENARIOS: Record<string, Scenario> = {
  idle: {},
  streaming: { turns: [{ role: "user", text: "Summarise my inbox" }, { role: "assistant", text: "Looking at your inbox. So far I see 12 unread" }], streaming: true, working: "Working" },
  complete: { turns: [{ role: "user", text: "Summarise my inbox" }, { role: "assistant", text: "You have 12 unread messages; 2 need a reply today." }] },
  activity: { turns: [{ role: "user", text: "Find flights" }], activity: [{ text: "Browsing — example.com", status: "done" }, { text: "Searching — flights to Denver", status: "running" }] },
  approval: { turns: [{ role: "user", text: "Email Sam the notes" }, { role: "assistant", text: "Ready to send the notes to Sam." }], approval: { kind: "approve", text: "Send email to sam@example.com" } },
  takeover: { turns: [{ role: "user", text: "Rotate my hosting password" }], approval: { kind: "takeover", text: "Enter the new password for the hosting account yourself" } },
  goals: { goals: [{ title: "Compile vendor notes", state: "in_progress", progress: "2/5" }, { title: "Book travel research", state: "done" }] },
  "rate-limit": { banner: "You've used all of your free allowance. It resets in 2 hours." },
  challenge: { challenge: true },
  "logged-out": { loggedOut: true },
  unavailable: { unavailable: true },
  drift: { drift: "composer", turns: [{ role: "user", text: "hi" }] },
};
