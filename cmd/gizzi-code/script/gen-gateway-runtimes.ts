#!/usr/bin/env bun
/**
 * Writes the vendor-bot runtime entries of CONTRACT-vendor-bot-cards 4a into
 *   src/runtime/providers/discovery/cli-catalog.json  `runtimes[]`
 * from the one table for pack, profile, adapter and runtime id:
 *   cmd/allternit-api/assets/gateway-catalog.json     (`packs[].runtime`, `profiles[].hosts|window|...`)
 * and the ported vendor skins:
 *   cmd/allternit-api/assets/vendor-skins/<skinId>.{css,json}
 *
 * What it owns, per runtime id:
 *   - the 33 gateway runtimes (one per pack with a `runtime` block): adapter, connect, gateway{}, look.desktop
 *     tokens (only when the entry has none), look.desktop.skin, look.avatar. Hand-written fields of an existing
 *     entry (desktopApp, docs, liveUi, existing look tokens) are kept; new entries are appended.
 *   - look.desktop.skin on the registry runtimes that have a skin but are not gateway bots (hermes, openclaw,
 *     manus, perplexity-computer).
 * Every other entry keeps its exact text; the file is spliced, never re-serialised as a whole.
 *
 * Run: bun script/gen-gateway-runtimes.ts           (write if stale)
 *      bun script/gen-gateway-runtimes.ts --check   (exit 1 if stale; not a build)
 * After a write run `bun script/gen-picker-snapshot.ts` (the checker fails while the snapshot is stale).
 */
import { readFileSync, writeFileSync } from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"
// @ts-ignore plain .mjs shared with the look-profile seeder (one palette parser)
import { ASSETS, loadSkin, skinPalette } from "../../../services/subscription-gateway/scripts/gen-look-profiles.mjs"

const here = path.dirname(fileURLToPath(import.meta.url))
const catalogPath = path.resolve(here, "../src/runtime/providers/discovery/cli-catalog.json")
const gatewayPath = path.join(ASSETS, "gateway-catalog.json")
const CHECKED = "2026-12-04"

const NEUTRAL = {
  dark: { bg: "#18181b", fg: "#f4f4f5", mu: "#a1a1aa", ac: "#f4f4f5", ac2: "#f4f4f5", ok: "#4caf50", err: "#ff6b6b" },
  light: { bg: "#ffffff", fg: "#18181b", mu: "#71717a", ac: "#18181b", ac2: "#18181b", ok: "#1a7f37", err: "#cf222e" },
}

type Json = Record<string, any>

function skinObject(skinId: string): Json | null {
  const skin = loadSkin(skinId)
  if (!skin) return null
  return { id: skinId, ...skin.json }
}

function desktopTokens(runtime: Json, skinId: string | null): Json {
  const skin = skinId ? loadSkin(skinId) : null
  const pal = skin ? skinPalette(skin) : null
  const pick = (m: Json | undefined, d: Json) => ({
    bg: m?.bg ?? d.bg,
    fg: m?.fg ?? d.fg,
    mu: m?.mu ?? d.mu,
    ac: m?.ac ?? d.ac,
    ac2: m?.ac2 ?? m?.ac ?? d.ac2,
    ok: m?.ok ?? d.ok,
    err: m?.err ?? d.err,
  })
  const dark = pick(pal?.dark, NEUTRAL.dark)
  const light = pick(pal?.light, NEUTRAL.light)
  const placeholder = (skin?.json.placeholder ?? "Message {name}").replace("{name}", runtime.name)
  const line = (s: string) => [[[s, "mu"]]]
  return {
    kind: "app",
    ...dark,
    banner: [],
    userStyle: "bubble",
    prompt: "",
    input: "round",
    placeholder,
    steps: { Read: line("Read {a}"), Edit: line("Edit {a}"), Run: line("Run {a}") },
    footer: { l: [["{model}", "mu"]] },
    header: runtime.name,
    status: "Ready",
    radius: 18,
    font: "sans",
    light: { bg: light.bg, fg: light.fg, mu: light.mu, ok: light.ok, err: light.err, ac: light.ac, ac2: light.ac2 },
  }
}

function gatewayBlock(pack: Json, rt: Json): Json {
  const profiles = rt.profiles.map((pid: string) => {
    const p = pack.profiles.find((x: Json) => x.id === pid)
    if (!p) throw new Error(`runtime "${rt.id}": profile "${pid}" is not in pack "${pack.id}"`)
    const o: Json = { id: p.id, adapterId: p.adapterId, authType: p.authType, hosts: p.hosts }
    if (p.browsers) o.browsers = p.browsers
    o.window = p.window
    if (p.windowSafari) o.windowSafari = p.windowSafari
    o.input = p.input
    o.guarantee = p.guarantee
    if (p.verified) o.verified = p.verified
    if (p.adapterPending) o.adapterPending = true
    return o
  })
  const block: Json = { pack: pack.id, agentNoun: pack.agentNoun, agents: rt.agents, consumesMcp: rt.consumesMcp, mcp: rt.mcp, profiles }
  // G-Muse-3: send over WhatsApp when the lane cannot be reached. Emitted only where the pack sets it; absent means off.
  if (typeof rt.whatsappFallback === "boolean") block.whatsappFallback = rt.whatsappFallback
  return block
}

export function buildEntry(pack: Json, existing: Json | null): Json {
  const rt = pack.runtime
  const e: Json = existing ? structuredClone(existing) : { id: rt.id }
  e.name = rt.name
  e.vendor = rt.vendor
  e.category = rt.category
  if (!("tool" in e)) e.tool = null
  e.adapter = { kind: "gateway" }
  e.brains ??= "any"
  e.access ??= []
  e.plans ??= []
  e.more = rt.more
  e.systemLayer ??= { via: "none" }
  e.connect = { kind: "gateway", launch: rt.launch, note: rt.note ?? `Connects ${rt.name} through the subscription gateway.` }
  e.gateway = gatewayBlock(pack, rt)
  e.desktopApp ??= { has: "unverified", checked: CHECKED }
  if (typeof e.desktopApp.note === "string" && e.desktopApp.note.startsWith("no look:")) delete e.desktopApp.note
  const look: Json = e.look ?? {}
  look.default = "desktop"
  look.sample ??= { version: "1.0.0", model: "Default model", plan: "Account plan", cwd: "~/project" }
  look.desktop ??= desktopTokens(rt, rt.skin)
  const skin = rt.skin ? skinObject(rt.skin) : null
  if (rt.skin && !skin) throw new Error(`runtime "${rt.id}": skin "${rt.skin}" has no files in assets/vendor-skins`)
  if (skin) look.desktop.skin = skin
  look.avatar = { default: "official", options: rt.avatar?.options ?? ["official"], official: { icon: rt.skin ?? rt.id } }
  e.look = look
  e.docs = rt.docs ?? rt.launch.web
  return e
}

/** Skin on a registry runtime that is not a gateway bot (hermes, openclaw, manus, perplexity-computer). */
function injectSkin(e: Json): Json | null {
  const skin = skinObject(e.id)
  if (!skin || !e.look?.desktop) return null
  const out = structuredClone(e)
  out.look.desktop.skin = skin
  return out
}

/** [start, end) of each top-level element of the `"runtimes": [ ... ]` array in the file text, and the array's close index. */
function runtimeSpans(text: string): { spans: [number, number][]; close: number } {
  const m = /\n {2}"runtimes": \[/.exec(text)
  if (!m) throw new Error('no "runtimes": [ in cli-catalog.json')
  let i = m.index + m[0].length
  const spans: [number, number][] = []
  let depth = 0
  let start = -1
  let inStr = false
  for (; i < text.length; i++) {
    const c = text[i]
    if (inStr) {
      if (c === "\\") i++
      else if (c === '"') inStr = false
      continue
    }
    if (c === '"') inStr = true
    else if (c === "{") {
      if (depth++ === 0) start = i
    } else if (c === "}") {
      if (--depth === 0) spans.push([start, i + 1])
    } else if (c === "]" && depth === 0) return { spans, close: i }
  }
  throw new Error("runtimes array not closed")
}

const indent = (v: unknown) => JSON.stringify(v, null, 2).replace(/\n/g, "\n    ")

export function generate(text: string): string {
  const gateway = JSON.parse(readFileSync(gatewayPath, "utf8"))
  const packs: Json[] = gateway.packs.filter((p: Json) => p.runtime)
  const byId = new Map<string, Json>(packs.map((p) => [p.runtime.id, p]))
  const { spans, close } = runtimeSpans(text)
  const seen = new Set<string>()
  let out = ""
  let cursor = 0
  for (const [s, e] of spans) {
    const entry = JSON.parse(text.slice(s, e))
    seen.add(entry.id)
    const pack = byId.get(entry.id)
    const next = pack ? buildEntry(pack, entry) : injectSkin(entry)
    if (!next) continue
    out += text.slice(cursor, s) + indent(next)
    cursor = e
  }
  // New entries go after the last element, in catalog order.
  const added = packs.filter((p) => !seen.has(p.runtime.id)).map((p) => indent(buildEntry(p, null)))
  const tail = added.length ? ",\n    " + added.join(",\n    ") : ""
  const lastEnd = spans[spans.length - 1][1]
  if (cursor > lastEnd) throw new Error("internal: cursor past the last runtime")
  out += text.slice(cursor, lastEnd) + tail + text.slice(lastEnd)
  void close
  return out
}

function main() {
  const check = process.argv.includes("--check")
  const text = readFileSync(catalogPath, "utf8")
  const next = generate(text)
  JSON.parse(next)
  if (next === text) {
    console.log("gen-gateway-runtimes: up to date")
    return
  }
  if (check) {
    console.error("gen-gateway-runtimes: cli-catalog.json is stale: run bun script/gen-gateway-runtimes.ts && bun script/gen-picker-snapshot.ts")
    process.exit(1)
  }
  writeFileSync(catalogPath, next)
  console.log("gen-gateway-runtimes: wrote cli-catalog.json")
}

if (import.meta.main) main()
