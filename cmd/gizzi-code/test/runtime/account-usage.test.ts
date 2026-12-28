import { afterEach, beforeEach, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { ProviderQuotas, claudeKeychainService } from "@/runtime/providers/quota"
import { quotaView, webRow } from "@/runtime/session/accounts"

let dir: string
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "account-usage-"))
  ProviderQuotas.clearCache()
})
afterEach(() => {
  ProviderQuotas.clearCache()
  fs.rmSync(dir, { recursive: true, force: true })
})

function codexHome(name: string, used: number, timestamp: string) {
  const home = path.join(dir, name)
  const day = path.join(home, "sessions", "2026", "12", "27")
  fs.mkdirSync(day, { recursive: true })
  const resets_at = Math.floor(Date.now() / 1000) + 3600
  fs.writeFileSync(
    path.join(day, "rollout-a.jsonl"),
    JSON.stringify({ timestamp, type: "event_msg", payload: { rate_limits: { primary: { used_percent: used, window_minutes: 300, resets_at }, secondary: null } } }) + "\n",
  )
  return home
}

test("each account reads its own Codex record, dated when Codex wrote it", async () => {
  const a = { id: "ca_a", home: codexHome("a", 20, "2026-12-27T08:00:00.000Z") }
  const b = { id: "ca_b", home: codexHome("b", 90, "2026-12-26T09:30:00.000Z") }
  const [first, second] = await Promise.all([ProviderQuotas.get("codex-cli", a), ProviderQuotas.get("codex-cli", b)])
  expect(quotaView(first)).toMatchObject({ state: "ok", source: "last_run", observedAt: "2026-12-27T08:00:00.000Z", windows: [{ id: "5h", usedRatio: 0.2 }] })
  expect(quotaView(second)).toMatchObject({ observedAt: "2026-12-26T09:30:00.000Z", windows: [{ usedRatio: 0.9 }] })
  // Cached reads stay apart too.
  expect(quotaView(ProviderQuotas.peek("codex-cli", a)).windows[0].usedRatio).toBe(0.2)
})

test("limits recorded for one account never show on another", () => {
  ProviderQuotas.record("subs-claude", [{ id: "7d", label: "Weekly", usedRatio: 0.97 }], Date.now(), { id: "acc-1" })
  expect(ProviderQuotas.peek("subs-claude", { id: "acc-1" })?.status).toBe("ok")
  expect(ProviderQuotas.peek("subs-claude", { id: "acc-2" })).toBeUndefined()
  expect(ProviderQuotas.peek("subs-claude")).toBeUndefined()
})

test("Claude's Keychain entry is named after the exact folder path", () => {
  const home = "/Users/someone/.allternit/claude-profiles/second"
  expect(claudeKeychainService()).toBe("Claude Code-credentials")
  expect(claudeKeychainService(home)).toBe("Claude Code-credentials-" + createHash("sha256").update(home).digest("hex").slice(0, 8))
})

test("a window that already reset is not shown as current usage", () => {
  const row = webRow({
    account_id: "acc-1", provider: "claude", label: "Claude", enabled: true, session_health: "ready",
    usage: { remaining_pct: 10, resets_at: null, observed_at: "2026-12-27T08:00:00Z", windows: [
      { id: "5h", label: "5-hour", remaining_pct: 10, resets_at: "2020-01-01T00:00:00Z" },
      { id: "7d", label: "Weekly", remaining_pct: 60, resets_at: null },
    ] },
  })
  expect(row.usage.windows.map((w) => [w.id, w.usedRatio])).toEqual([["7d", 0.4]])
})
