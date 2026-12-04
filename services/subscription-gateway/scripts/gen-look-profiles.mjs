#!/usr/bin/env node
/**
 * Seeds `adapters/<adapterId>/look-profile.json` for every vendor-bot adapter that has none.
 * Source of the values: the ported vendor skin of the bot (cmd/allternit-api/assets/vendor-skins/<skin>.css + .json):
 * accent and palette (light and dark) from the skin's root rule, status words from the skin json, `sources` copied.
 * A bot with no skin gets Allternit's neutral default (assets/vendor-bot-card-packs.json "default"), not a made-up brand colour.
 * The six iMessage bots (cue, flip, instinct, iris, pally, poke) share the Messages skin, so they get the same palette.
 *
 * A look-profile.json that already exists is never touched (grok-bot, chatgpt-dots, hermes, openclaw, claude-desktop,
 * claude-managed-agents are hand written). Idempotent: a second run writes nothing.
 *
 * Which adapters: every `runtime.profiles[]` of a pack in assets/gateway-catalog.json whose adapter folder exists.
 * An adapter that is not built yet (profile.adapterPending, e.g. meta-muse-web) is skipped and listed.
 *
 * Run: node services/subscription-gateway/scripts/gen-look-profiles.mjs           (write what is missing)
 *      node services/subscription-gateway/scripts/gen-look-profiles.mjs --check   (exit 1 when something is missing)
 * Not a build. Also exports `loadSkin`, `skinPalette` for gen-gateway-runtimes.ts.
 */
import { existsSync, readFileSync, writeFileSync } from "node:fs"
import path from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const here = path.dirname(fileURLToPath(import.meta.url))
const repo = path.resolve(here, "../../..")
export const ASSETS = path.join(repo, "cmd/allternit-api/assets")
export const SKINS = path.join(ASSETS, "vendor-skins")
const ADAPTERS = path.join(here, "../adapters")

/** Flat top-level CSS rules as [selector, body] (comments dropped, quotes and nested braces respected). */
export function cssRules(css) {
  css = css.replace(/\/\*[\s\S]*?\*\//g, "")
  const out = []
  let i = 0
  while (i < css.length) {
    const open = css.indexOf("{", i)
    if (open < 0) break
    let depth = 1
    let j = open + 1
    let quote = null
    while (j < css.length && depth > 0) {
      const c = css[j]
      if (quote) {
        if (c === quote) quote = null
      } else if (c === '"' || c === "'") quote = c
      else if (c === "{") depth++
      else if (c === "}") depth--
      j++
    }
    out.push([css.slice(i, open).trim(), css.slice(open + 1, j - 1)])
    i = j
  }
  return out
}

const TOKENS = ["bg", "fg", "mu", "ac", "ac2", "fill", "fillfg", "tint", "rule", "ok", "err"]
const DARK_BASE = { bg: "#161616", fg: "#ececec", mu: "#8e8e93", tint: "rgba(255,255,255,.08)", rule: "rgba(255,255,255,.12)" }

export function loadSkin(id) {
  const css = path.join(SKINS, `${id}.css`)
  const json = path.join(SKINS, `${id}.json`)
  if (!existsSync(css) || !existsSync(json)) return null
  return { id, css: readFileSync(css, "utf8"), json: JSON.parse(readFileSync(json, "utf8")) }
}

/** { light, dark } token maps from the skin's root rule `.card[data-vendor="<id>"]` (dark = `:host([data-theme="dark"])` form). */
export function skinPalette(skin) {
  const root = new RegExp(`^(section)?\\.card\\[data-vendor="${skin.id}"\\]$`)
  const light = {}
  const dark = {}
  for (const [sel, body] of cssRules(skin.css)) {
    for (const s of sel.split(",").map((x) => x.trim())) {
      const isDark = /^:host\(\[data-theme="dark"\]\)\s+/.test(s)
      if (!root.test(s.replace(/^:host\(\[data-theme="dark"\]\)\s+/, ""))) continue
      const target = isDark ? dark : light
      for (const m of body.matchAll(new RegExp(`--(${TOKENS.join("|")}):\\s*([^;]+);`, "g"))) target[m[1]] = m[2].trim()
    }
  }
  // A dark block usually overrides only some tokens: the rest follow the light ones. No dark block at all: neutral dark surface, light accents.
  const darkFull = dark.bg ? { ...light, ...dark } : { ...light, ...DARK_BASE }
  return { light, dark: darkFull }
}

const NEUTRAL = { accent: "#18181b", accentForeground: "#ffffff", surface: "#ffffff", surfaceMuted: "#f4f4f5", border: "#e4e4e7", orb: "#18181b", surfaceDark: "#18181b" }
const LANE_BADGE = { browser: "UI bridge", desktop: "UI bridge", local: "Local", official: "API", whatsapp: "Channel" }
const APPROVAL_CARD = { allow3: "allow_once_always_allow_deny", askfirst: "ask_first_approve_deny__hand_off_open", approve: "approve_deny", handoff: "hand_off_open" }

export function buildProfile({ adapterId, runtime, profile, skin }) {
  const askFirst = runtime.approval === "askfirst"
  const words = {
    idle: "Ready",
    streaming: "Working",
    working: "Working",
    thinking: "Thinking",
    paused: "Paused",
    needs_approval: askFirst ? "Ask first" : "Needs your approval",
    rate_limited: "Usage limit reached",
    reconnecting: "Reconnecting",
    signed_out: "Sign in",
  }
  let tokens = NEUTRAL
  const extra = {}
  if (skin) {
    const { light, dark } = skinPalette(skin)
    tokens = {
      accent: light.ac ?? NEUTRAL.accent,
      accentForeground: light.fillfg ?? "#ffffff",
      surface: light.bg ?? NEUTRAL.surface,
      surfaceMuted: light.tint ?? NEUTRAL.surfaceMuted,
      border: light.rule ?? NEUTRAL.border,
      orb: light.ac2 ?? light.ac ?? NEUTRAL.orb,
      text: light.fg ?? "#111111",
      textMuted: light.mu ?? "#6e6e73",
      surfaceDark: dark.bg,
      textDark: dark.fg,
      accentDark: dark.ac ?? light.ac,
      borderDark: dark.rule,
    }
    if (skin.json.stepStatus) words.step_done = skin.json.stepStatus
    if (skin.json.stampTop) words.stamp_top = skin.json.stampTop
    if (skin.json.placeholder) words.composer_placeholder = skin.json.placeholder.replace("{name}", runtime.name)
    extra.skin = skin.id
    extra.sources = skin.json.sources
  }
  return {
    vendorId: adapterId,
    avatarTreatment: "vendor_icon_rounded_square",
    accentTokens: tokens,
    threadHeader: "bot_name_with_status",
    activityView: "inline_working_indicator",
    statusVocabulary: words,
    approvalCard: APPROVAL_CARD[runtime.approval] ?? APPROVAL_CARD.approve,
    taskCard: "none",
    composer: "rounded_prompt_with_send_stop",
    contentRenderers: ["markdown", "code"],
    viaBadge: "via Allternit",
    verifiedBadge: runtime.name,
    laneBadge: LANE_BADGE[profile.lane] ?? "UI bridge",
    ...extra,
  }
}

function main() {
  const check = process.argv.includes("--check")
  const catalog = JSON.parse(readFileSync(path.join(ASSETS, "gateway-catalog.json"), "utf8"))
  const missing = []
  const skipped = []
  let wrote = 0
  const seen = new Set()
  for (const pack of catalog.packs) {
    const rt = pack.runtime
    if (!rt) continue
    const skin = rt.skin ? loadSkin(rt.skin) : null
    if (rt.skin && !skin) throw new Error(`runtime "${rt.id}": skin "${rt.skin}" has no files in assets/vendor-skins`)
    for (const pid of rt.profiles) {
      const profile = pack.profiles.find((p) => p.id === pid)
      const dir = path.join(ADAPTERS, profile.adapterId)
      if (seen.has(profile.adapterId)) continue
      seen.add(profile.adapterId)
      if (!existsSync(dir)) {
        skipped.push(`${profile.adapterId}${profile.adapterPending ? " (adapter not built yet)" : " (no adapter folder: channel provider)"}`)
        continue
      }
      const file = path.join(dir, "look-profile.json")
      if (existsSync(file)) continue
      missing.push(profile.adapterId)
      if (!check) {
        writeFileSync(file, JSON.stringify(buildProfile({ adapterId: profile.adapterId, runtime: rt, profile, skin }), null, 2) + "\n")
        wrote++
      }
    }
  }
  if (skipped.length) console.log(`gen-look-profiles: skipped ${skipped.join(", ")}`)
  if (check && missing.length) {
    console.error(`gen-look-profiles: ${missing.length} adapter(s) have no look-profile.json: ${missing.join(", ")}`)
    process.exit(1)
  }
  console.log(`gen-look-profiles: ok (${wrote} written${wrote ? ": " + missing.join(", ") : ""})`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main()
