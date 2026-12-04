// claude-duet-web adapter — Claude Duet through claude.ai on the web (route 2,
// browser sign-in). It reuses ClaudeWebAdapter (same composer, reply
// extraction, readAccount and banners) and changes only the entry point: Duet
// keeps all history in one thread, so a task opens Duet's thread instead of a
// fresh Claude chat. Duet works on its own cloud computer and messages back
// later, so a reply may arrive long after the send (best-effort).
// Entry https://claude.ai/duet and the thread/composer selectors: live 12-04.
import { readFileSync } from "node:fs";
import type { DeclarativeChatConfig } from "@allternit/subscription-adapter-sdk";
import type { ExecutionContext, Task } from "@allternit/subscription-fabric-contracts";
import { ClaudeWebAdapter } from "../claude-web/adapter.js";
import { loadManifestAt, sdkPage, type WebChatOptions } from "../_shared/web-chat.js";
import { adapterFile } from "../_shared/adapter-file.js";

// live 12-04: Duet lives at /duet ("/agent" is 404).
const DUET_URL = "https://claude.ai/duet";

export function claudeDuetConfig(overrides: Partial<DeclarativeChatConfig> = {}): Partial<DeclarativeChatConfig> {
  return {
    manifest: loadManifestAt(adapterFile(import.meta.url, "claude-duet-web", "./manifest.yaml")),
    selectorsYaml: readFileSync(adapterFile(import.meta.url, "claude-duet-web", "./selectors/v1.yaml"), "utf8"),
    ...overrides,
  };
}

export class ClaudeDuetWebAdapter extends ClaudeWebAdapter {
  constructor(opts: WebChatOptions = {}, configOverrides: Partial<DeclarativeChatConfig> = {}) {
    super(opts, claudeDuetConfig(configOverrides));
  }

  // Entry point override: open Duet's own URL (live 12-04). If the account has
  // no Duet (waitlist, not Pro/Max, outside the US) the composer never appears
  // and the task fails at its first step instead of silently running as an
  // ordinary Claude chat; a redirect away from /duet is caught here.
  protected override async openFreshChat(ctx: ExecutionContext, _task?: Task): Promise<void> {
    if (this.opts.freshChat === false) return;
    const page = sdkPage(ctx.page);
    await page.goto(DUET_URL, { waitUntil: "domcontentloaded" });
    if (!/\/duet(\/|\?|$)/.test(page.url())) {
      throw new Error("Claude Duet not found: this Claude account may not have Duet yet (waitlist, Pro/Max in the US)");
    }
  }
}

export function createAdapter(): ClaudeDuetWebAdapter {
  return new ClaudeDuetWebAdapter();
}

export default createAdapter;
