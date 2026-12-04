#!/usr/bin/env bun
/**
 * Fails (exit 1) when cli-catalog.json `runtimes[]` is inconsistent:
 *   - a non-LLM tool has no runtime
 *   - an id or alias repeats
 *   - an acp / stream-json runtime has no CLI_ADAPTERS key in local-cli-driver.ts
 *   - a `tool` points to a missing tools[].id
 *   - a Line uses an unknown role
 *   - `plans` is missing, not a list, repeats, or names a provider outside
 *     the subscription providers (claude, chatgpt, kimi, gemini, copilot)
 *   - vendor bot runtimes (CONTRACT-vendor-bot-cards 4a): adapter gateway needs connect gateway and a `gateway`
 *     block whose pack is in gateway-catalog.json and whose profiles[].adapterId is an adapter folder or a channel
 *     provider; hosts/window/input/browsers rules; look.desktop tokens, a launch URL, a skin that exists
 *     (css scoped to its data-vendor, json with `sources`, no private refs); the generated entries equal a
 *     fresh run of gen-gateway-runtimes.ts and every adapter has a look-profile.json (gen-look-profiles.mjs)
 * Run: bun script/check-runtime-registry.ts   (not a build)
 */
import { existsSync, readFileSync } from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { generate } from "./gen-gateway-runtimes.ts"

const here = path.dirname(fileURLToPath(import.meta.url))
const root = path.resolve(here, "../src/runtime")
const catalog = JSON.parse(readFileSync(path.join(root, "providers/discovery/cli-catalog.json"), "utf8"))
const driver = readFileSync(path.join(root, "drivers/local-cli-driver.ts"), "utf8")

const errors: string[] = []
const tools: { id: string; category?: string }[] = catalog.tools ?? []
const runtimes: any[] = catalog.runtimes ?? []
if (catalog.version < 3) errors.push(`catalog version is ${catalog.version}, expected 3 or higher`)
if (!runtimes.length) errors.push("catalog has no runtimes[]")

const toolIds = new Set(tools.map((t) => t.id))
const used = new Set(runtimes.map((r) => r.tool).filter(Boolean))
for (const t of tools) {
  if (t.category === "llm") continue
  if (!used.has(t.id)) errors.push(`tool "${t.id}" has no runtime`)
}

const seen = new Map<string, string>()
for (const r of runtimes) {
  for (const k of [r.id, ...(r.aliases ?? [])]) {
    if (seen.has(k)) errors.push(`id/alias "${k}" repeats (${seen.get(k)} and ${r.id})`)
    else seen.set(k, r.id)
  }
}

const start = driver.indexOf("const CLI_ADAPTERS")
const adapterKeys = new Map<string, string>()
if (start < 0) errors.push("CLI_ADAPTERS not found in local-cli-driver.ts")
else {
  for (const m of driver.slice(start).matchAll(/\n  "?([\w-]+)"?: \{\n    mode: "([\w-]+)"/g)) adapterKeys.set(m[1], m[2])
}

const ROLES = new Set(["fg", "mu", "ac", "ac2", "ok", "err", "b", "pill"])
function checkLines(owner: string, lines: unknown) {
  if (!Array.isArray(lines)) return
  for (const line of lines) {
    if (!Array.isArray(line)) { errors.push(`${owner}: a Line is not an array`); continue }
    for (const seg of line) {
      if (!Array.isArray(seg) || typeof seg[0] !== "string") errors.push(`${owner}: bad Line segment ${JSON.stringify(seg)}`)
      else if (!ROLES.has(seg[1] ?? "fg")) errors.push(`${owner}: unknown Line role "${seg[1]}"`)
    }
  }
}

// MCP app card fields: connect, terminal, desktopApp, banner slots + look.sample (PLAN-mcp-runtimes section 3 A).
const CONNECT_KINDS = new Set(["cli", "acp", "stream", "app-server", "gateway", "mcp", "launch", "channel", "none"])
const SLOTS = ["version", "model", "plan", "cwd"]
function lineStrings(look: any): string[] {
  const out: string[] = []
  for (const side of ["terminal", "desktop"]) {
    const t = look?.[side]
    if (!t) continue
    const lines: any[] = [...(t.banner ?? []), ...(t.pre ?? [])]
    for (const s of ["l", "m", "r"]) if (t.footer?.[s]) lines.push(t.footer[s])
    for (const ln of lines) if (Array.isArray(ln)) for (const seg of ln) if (Array.isArray(seg) && typeof seg[0] === "string") out.push(seg[0])
  }
  return out
}
function checkMcpAppFields(r: any) {
  const id = r.id
  const kind = r.connect?.kind
  // 1
  if (!CONNECT_KINDS.has(kind)) errors.push(`runtime "${id}": connect.kind "${kind}" is missing or unknown`)
  if (kind === "launch" && !Object.values(r.connect?.launch ?? {}).some((u) => typeof u === "string" && u)) errors.push(`runtime "${id}": connect.kind launch needs a connect.launch URL`)
  if (kind === "channel" && !r.connect?.channel?.via) errors.push(`runtime "${id}": connect.kind channel needs connect.channel.via`)
  // 2
  const unsupported = r.adapter?.kind === "unsupported"
  if (unsupported && !["launch", "channel", "none"].includes(kind)) errors.push(`runtime "${id}": adapter unsupported needs connect.kind launch, channel or none (has "${kind}")`)
  if (!unsupported && (kind === "launch" || kind === "channel")) errors.push(`runtime "${id}": connect.kind "${kind}" needs adapter.kind unsupported`)
  // 3
  if (r.tool != null) {
    const argv = r.terminal?.argv
    if (!Array.isArray(argv) || !argv.length || argv.some((a: unknown) => typeof a !== "string" || !a)) errors.push(`runtime "${id}": has a tool but terminal.argv is missing`)
    const res = r.terminal?.resume
    if (res != null && (!Array.isArray(res) || !res.some((a: unknown) => typeof a === "string" && a.includes("{id}")))) errors.push(`runtime "${id}": terminal.resume must be null or contain {id}`)
    if (r.desktopApp == null) errors.push(`runtime "${id}": desktopApp is missing`)
  }
  const da = r.desktopApp
  if (da != null) {
    if (![true, false, "unverified"].includes(da.has)) errors.push(`runtime "${id}": desktopApp.has must be true, false or "unverified"`)
    if (typeof da.checked !== "string") errors.push(`runtime "${id}": desktopApp.checked (date) is missing`)
  }
  // 4 and 5 (a web control UI, liveUi, counts as the GUI look)
  const desk = r.look?.desktop
  const skinned = !!r.gateway // a gateway bot's tokens come from its vendor skin (own `sources`, checked below) or the neutral default
  if (desk && !(da?.has === true && da.source && da.checked) && !r.liveUi && !skinned) errors.push(`runtime "${id}": look.desktop needs desktopApp.has true with source and checked, or liveUi`)
  if (da?.has === true && !desk && !(typeof da.note === "string" && da.note.startsWith("no look:"))) errors.push(`runtime "${id}": desktopApp.has is true but there is no look.desktop (or a desktopApp.note starting "no look:")`)
  // 6
  const strs = lineStrings(r.look)
  const sample = r.look?.sample
  let usesSlot = false
  for (const s of strs) {
    for (const m of s.matchAll(/\{(version|model|plan|cwd)\}/g)) usesSlot = true
    if (/~\/|\/Users\/|\bv\d+(\.\d+)+/.test(s)) errors.push(`runtime "${id}": banner/footer text "${s}" holds a hard-coded path or version; use a slot`)
    if (sample) for (const k of SLOTS) if (typeof sample[k] === "string" && sample[k].length >= 3 && s.includes(sample[k])) errors.push(`runtime "${id}": banner/footer text "${s}" holds the sample ${k}; use {${k}}`)
  }
  if (usesSlot || sample) for (const k of SLOTS) if (typeof sample?.[k] !== "string" || !sample[k]) errors.push(`runtime "${id}": look.sample.${k} is missing`)
  // 7
  const def = r.look?.default
  if (def === "launch") {
    if (!["launch", "channel"].includes(kind) || r.look?.terminal || r.look?.desktop) errors.push(`runtime "${id}": look.default "launch" is only for launch/channel entries with no look`)
  } else if (r.look?.[def] == null && id !== "allternit") errors.push(`runtime "${id}": look.default has no tokens`)
}

const PLAN_PROVIDERS = new Set(["claude", "chatgpt", "kimi", "gemini", "copilot"])

for (const r of runtimes) {
  if (!Array.isArray(r.plans)) errors.push(`runtime "${r.id}": plans is missing (a list of subscription providers, [] for none)`)
  else {
    for (const p of r.plans) {
      if (!PLAN_PROVIDERS.has(p)) errors.push(`runtime "${r.id}": plans names "${p}", not a subscription provider (${[...PLAN_PROVIDERS].join(", ")})`)
    }
    if (new Set(r.plans).size !== r.plans.length) errors.push(`runtime "${r.id}": plans repeats a provider`)
  }
  if (r.tool != null && !toolIds.has(r.tool)) errors.push(`runtime "${r.id}": tool "${r.tool}" is not in tools[]`)
  if ((r.adapter?.kind === "acp" || r.adapter?.kind === "stream-json") && !adapterKeys.has(r.tool)) {
    errors.push(`runtime "${r.id}": ${r.adapter.kind} but "${r.tool}" has no CLI_ADAPTERS key`)
  }
  for (const side of ["terminal", "desktop"] as const) {
    const t = r.look?.[side]
    if (!t) continue
    const o = `runtime "${r.id}" look.${side}`
    checkLines(`${o}.banner`, t.banner)
    for (const v of ["Read", "Edit", "Run"]) checkLines(`${o}.steps.${v}`, t.steps?.[v])
    checkLines(`${o}.pre`, t.pre)
    for (const s of ["l", "m", "r"]) if (t.footer?.[s]) checkLines(`${o}.footer.${s}`, [t.footer[s]])
  }
  if (r.look && !["terminal", "desktop", "launch"].includes(r.look.default)) errors.push(`runtime "${r.id}": look.default must be terminal, desktop or launch`)
  checkMcpAppFields(r)
}

// Vendor bot runtimes (CONTRACT-vendor-bot-cards 4a).
const repoRoot = path.resolve(here, "../../..")
const gwAssets = path.join(repoRoot, "cmd/allternit-api/assets")
const adapterDir = path.join(repoRoot, "services/subscription-gateway/adapters")
const CHANNEL_ADAPTERS = new Set(["whatsapp"]) // channel providers have no adapter folder
const gwCatalog = JSON.parse(readFileSync(path.join(gwAssets, "gateway-catalog.json"), "utf8"))
const gwPacks: any[] = gwCatalog.packs ?? []
const rtPacks = gwPacks.filter((p) => p.runtime)
const rtById = new Map<string, any>(rtPacks.map((p) => [p.runtime.id, p]))
const HOSTS = new Set(["this_device", "cloud_computer"])
const BROWSERS = new Set(["chrome_profile", "safari"])
const WINDOWS = new Set(["cdp", "capture", "none"])
const MCP_SETUP = new Set(["connector", "claude_code_mcp_add", "developer_mode", "none"])
const MCP_STATUS = new Set(["unverified", "confirmed", "not_supported"])

function checkSkin(id: string, skin: any) {
  const o = `runtime "${id}" look.desktop.skin`
  const sid = skin?.id
  if (typeof sid !== "string" || !sid) return errors.push(`${o}: id is missing`)
  const cssFile = path.join(gwAssets, "vendor-skins", `${sid}.css`)
  const jsonFile = path.join(gwAssets, "vendor-skins", `${sid}.json`)
  if (!existsSync(cssFile) || !existsSync(jsonFile)) return errors.push(`${o}: skin "${sid}" has no assets/vendor-skins/${sid}.css and .json`)
  if (!Array.isArray(skin.sources) || !skin.sources.length || skin.sources.some((x: unknown) => typeof x !== "string" || !x)) errors.push(`${o}: sources is missing`)
  const css = readFileSync(cssFile, "utf8")
  const json = readFileSync(jsonFile, "utf8")
  if (/refs-private/.test(css + json)) errors.push(`${o}: "${sid}" mentions refs-private`)
  const scope = `[data-vendor="${sid}"]`
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "")
  if (/@font-face/.test(stripped)) errors.push(`${o}: "${sid}".css has @font-face (bundled fonts need a licence check first)`)
  for (const m of stripped.matchAll(/(?:^|\})\s*([^{}@]+)\{/g)) {
    for (const sel of m[1].split(",")) if (sel.trim() && !sel.includes(scope)) errors.push(`${o}: "${sid}".css selector "${sel.trim().slice(0, 60)}" is not scoped to ${scope}`)
  }
}

for (const r of runtimes) {
  if (r.adapter?.kind === "gateway" && r.connect?.kind !== "gateway") errors.push(`runtime "${r.id}": adapter gateway needs connect.kind gateway`)
  if (r.look?.desktop?.skin) checkSkin(r.id, r.look.desktop.skin)
  const g = r.gateway
  if (!g) {
    if (rtById.has(r.id)) errors.push(`runtime "${r.id}": gateway-catalog.json has a runtime block for it but the entry has no gateway block`)
    continue
  }
  const id = r.id
  if (r.adapter?.kind !== "gateway" || r.connect?.kind !== "gateway") errors.push(`runtime "${id}": a gateway block needs adapter.kind and connect.kind gateway`)
  const pack = gwPacks.find((p) => p.id === g.pack)
  if (!pack) { errors.push(`runtime "${id}": gateway.pack "${g.pack}" is not in gateway-catalog.json`); continue }
  if (pack.runtime?.id !== id) errors.push(`runtime "${id}": pack "${g.pack}" names runtime "${pack.runtime?.id}"`)
  if (!MCP_SETUP.has(g.mcp?.setup) || !MCP_STATUS.has(g.mcp?.status)) errors.push(`runtime "${id}": gateway.mcp needs setup (${[...MCP_SETUP].join("|")}) and status (${[...MCP_STATUS].join("|")})`)
  if (!["one", "many"].includes(g.agents)) errors.push(`runtime "${id}": gateway.agents must be one or many`)
  if (!Array.isArray(g.profiles) || !g.profiles.length) errors.push(`runtime "${id}": gateway.profiles is empty`)
  if ("whatsappFallback" in g && typeof g.whatsappFallback !== "boolean") errors.push(`runtime "${id}": gateway.whatsappFallback must be a boolean when present`)
  for (const p of g.profiles ?? []) {
    const o = `runtime "${id}" profile "${p.id}"`
    const src = pack.profiles?.find((x: any) => x.id === p.id)
    if (!src) { errors.push(`${o}: not in pack "${g.pack}"`); continue }
    if (src.adapterId !== p.adapterId) errors.push(`${o}: adapterId "${p.adapterId}" differs from gateway-catalog.json "${src.adapterId}"`)
    if (!p.adapterPending && !CHANNEL_ADAPTERS.has(p.adapterId) && !existsSync(path.join(adapterDir, p.adapterId))) errors.push(`${o}: adapterId "${p.adapterId}" is not an adapter folder or a channel provider`)
    if (!Array.isArray(p.hosts) || !p.hosts.length || p.hosts.some((h: string) => !HOSTS.has(h))) errors.push(`${o}: hosts must hold this_device and/or cloud_computer`)
    if (!WINDOWS.has(p.window)) errors.push(`${o}: window must be cdp, capture or none`)
    if (p.windowSafari != null && !WINDOWS.has(p.windowSafari)) errors.push(`${o}: windowSafari must be cdp, capture or none`)
    if (typeof p.input !== "boolean") errors.push(`${o}: input must be true or false`)
    if (p.window === "none" && p.input !== false) errors.push(`${o}: window none implies input false`)
    if (p.browsers != null && p.authType !== "browser_session") errors.push(`${o}: browsers only with authType browser_session`)
    if (p.authType === "browser_session" && p.browsers != null && (!Array.isArray(p.browsers) || p.browsers.some((b: string) => !BROWSERS.has(b)))) errors.push(`${o}: browsers must hold chrome_profile and/or safari`)
    if (p.adapterId && !CHANNEL_ADAPTERS.has(p.adapterId) && !p.adapterPending && !existsSync(path.join(adapterDir, p.adapterId, "look-profile.json"))) errors.push(`${o}: adapter "${p.adapterId}" has no look-profile.json (run node services/subscription-gateway/scripts/gen-look-profiles.mjs)`)
  }
  const d = r.look?.desktop
  if (!d || !["bg", "fg", "ac"].every((k) => typeof d[k] === "string")) errors.push(`runtime "${id}": gateway entry needs look.desktop tokens (bg, fg, ac)`)
  if (!Object.values(r.connect?.launch ?? {}).some((u) => typeof u === "string" && u)) errors.push(`runtime "${id}": gateway entry needs a connect.launch URL`)
  if (!r.look?.avatar?.options?.includes("official")) errors.push(`runtime "${id}": look.avatar.options must include "official"`)
}
for (const [rid, p] of rtById) if (!runtimes.some((r) => r.id === rid)) errors.push(`gateway-catalog.json pack "${p.id}" names runtime "${rid}", missing from cli-catalog.json`)

// The generated entries must equal a fresh run of the generator.
try {
  if (generate(readFileSync(path.join(root, "providers/discovery/cli-catalog.json"), "utf8")) !== readFileSync(path.join(root, "providers/discovery/cli-catalog.json"), "utf8")) errors.push("cli-catalog.json vendor entries are stale: run bun script/gen-gateway-runtimes.ts && bun script/gen-picker-snapshot.ts")
} catch (e) {
  errors.push(`gen-gateway-runtimes could not run: ${(e as Error).message}`)
}
const lookCheck = Bun.spawnSync({ cmd: ["node", path.join(repoRoot, "services/subscription-gateway/scripts/gen-look-profiles.mjs"), "--check"], stderr: "pipe" })
if (lookCheck.exitCode !== 0) errors.push(`look profiles are missing: ${lookCheck.stderr.toString().trim()}`)

// choices[]: one cloud, one plan per provider in runtimes[].plans, one cli per runtime with a tool.
const choices: any[] = catalog.choices ?? []
if (!choices.length) errors.push("catalog has no choices[]")
const choiceIds = new Set<string>()
for (const c of choices) {
  if (choiceIds.has(c.id)) errors.push(`choice "${c.id}" repeats`)
  choiceIds.add(c.id)
  if (!["cloud", "plan", "cli"].includes(c.kind)) errors.push(`choice "${c.id}": kind "${c.kind}" is not cloud, plan or cli`)
  for (const f of ["name", "runtime", "logo"]) if (typeof c[f] !== "string" || !c[f]) errors.push(`choice "${c.id}": ${f} is missing`)
  if (c.kind === "cloud" && c.id !== "cloud") errors.push(`choice "${c.id}": a cloud choice has id "cloud"`)
  if (c.kind === "plan" && (c.id !== `plan:${c.plan}` || c.provider !== `plan-${c.plan}` || !PLAN_PROVIDERS.has(c.plan))) errors.push(`choice "${c.id}": plan fields do not match (plan:<p>, provider plan-<p>)`)
  if (c.kind === "cli" && (c.id !== `cli:${c.runtime}` || !runtimes.some((r) => r.id === c.runtime && r.tool === c.tool))) errors.push(`choice "${c.id}": no runtime "${c.runtime}" with tool "${c.tool}"`)
}
if (choices.filter((c) => c.kind === "cloud").length !== 1) errors.push("choices must hold exactly one cloud choice")
for (const p of new Set(runtimes.flatMap((r) => r.plans ?? []))) if (!choiceIds.has(`plan:${p}`)) errors.push(`no plan choice for "${p}"`)
for (const r of runtimes) if (r.tool && !choiceIds.has(`cli:${r.id}`)) errors.push(`runtime "${r.id}" has a tool but no cli choice`)
const cliCount = choices.filter((c) => c.kind === "cli").length
if (cliCount !== runtimes.filter((r) => r.tool).length) errors.push(`cli choices (${cliCount}) != runtimes with a tool`)

// Gizzi reads the generated snapshot, not cli-catalog.json: it must match the source.
const snapCheck = Bun.spawnSync({ cmd: [process.execPath, path.join(here, "gen-picker-snapshot.ts"), "--check"], stderr: "pipe" })
if (snapCheck.exitCode !== 0) errors.push(`catalog.snapshot.gen.json is stale: run bun script/gen-picker-snapshot.ts`)

if (errors.length) {
  console.error(`check-runtime-registry: ${errors.length} problem(s)`)
  for (const e of errors) console.error(`  - ${e}`)
  process.exit(1)
}
console.log(`check-runtime-registry: ok (${runtimes.length} runtimes, ${tools.length} tools, ${adapterKeys.size} driver adapters)`)
