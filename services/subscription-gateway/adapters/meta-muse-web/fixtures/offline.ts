// Offline AAI registration (replay driver, no browser/network) for POST /aai/conformance/meta-muse-web. INFERRED markup.
import type { AaiRegistration } from "../../../src/aai/registry.js";
import { MetaMuseProvider, MAIN_AGENT, ReplayMuseDriver, type ReplayMode, type ReplayOptions } from "../index.js";

const mk = (mode: ReplayMode = "normal", extra: ReplayOptions = {}) => {
  const driver = new ReplayMuseDriver({ mode, ...extra });
  return { driver, p: new MetaMuseProvider({ driver, pacing: false, pollMs: 1, replyTimeoutMs: 2000 }) };
};
export function createOfflineAaiRegistration(): { registration: AaiRegistration; close?: () => Promise<void> } {
  const { driver, p } = mk("normal", { approval: { kind: "approve", text: "Send email to sam@example.com" }, goals: [{ title: "Compile vendor notes", state: "in_progress", progress: "2/5" }] });
  return { registration: { provider: p, fixtures: {
    agentId: MAIN_AGENT, approvalId: driver.approvalId, settleMs: 10,
    faulty: { vendor_down: () => mk("down").p, rate_limited: () => mk("rate_limited").p, auth_revoked: () => mk("logged_out").p, account_banned: () => mk("blocked").p, ui_changed: () => mk("drift").p },
  } } };
}
