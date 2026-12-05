/**
 * `gizzi bot triggers | abilities | permission | style | --accent`: the bot
 * workspace settings (shell IA 1G1). Pure helpers plus thin platform calls,
 * free of CLI/UI imports so bun tests can drive them.
 *
 * Routes: GET /bots/:id/triggers (1C1), GET|PUT /bots/:id/abilities (1C2),
 * GET|PUT /agents/:id/behavior (2C6). A bot with a local folder keeps its
 * Behavior in SOUL.md front matter (bot-store); every other setting lives on
 * the platform agent the local bot is registered as.
 */
import {
  STYLE_FIELDS,
  type BehaviorStyle,
  type StyleField,
  type Stop,
  INSTRUCTIONS_MAX,
} from "@/runtime/bots/behavior-style"
import { getBot, readSoulStyle, writeSoulStyleFor } from "@/runtime/bots/bot-store"
import { PlatformSignedOutError, platformRequest, type PlatformRequestOptions } from "@/runtime/bots/platform-api"
import { ensurePlatformBot } from "@/runtime/bots/platform-bot"
import { botRoutineLabel, listBotRoutines } from "@/runtime/bots/bot-routines"
import { describeSchedule } from "@/runtime/automation/cron/parser"
import { scheduleWords } from "@/runtime/bots/routine-words"

const LOOKUP: PlatformRequestOptions = { timeoutMs: 15_000 }

/* ------------------------------ permission ------------------------------- */

export const PERMISSION_LEVELS = ["ask", "low_risk", "all"] as const
export type PermissionLevel = (typeof PERMISSION_LEVELS)[number]

const LEVEL_LABELS: Record<PermissionLevel, string> = {
  ask: "Ask every time",
  low_risk: "Allow low-risk",
  all: "Allow all",
}

export function permissionLabel(level: PermissionLevel): string {
  return LEVEL_LABELS[level]
}

/** Accepts `ask`, `low_risk`, `low-risk`, `all` and the plain-word labels. */
export function parsePermissionLevel(input: string): PermissionLevel {
  const key = input.trim().toLowerCase().replace(/[\s-]+/g, "_")
  if (key === "ask" || key === "ask_every_time") return "ask"
  if (key === "low_risk" || key === "allow_low_risk" || key === "lowrisk") return "low_risk"
  if (key === "all" || key === "allow_all") return "all"
  throw new Error(`'${input}' is not a permission level. Use ask, low_risk or all.`)
}

/* -------------------------------- accent -------------------------------- */

/** `#3d6bff` or `3D6BFF` become `#3D6BFF`. The API takes any 6-digit hex, so only that is checked. */
export function parseAccent(input: string): string {
  const m = /^#?([0-9a-fA-F]{6})$/.exec(input.trim())
  if (!m) throw new Error(`'${input}' is not a colour. Use a 6-digit hex like #3D6BFF.`)
  return `#${m[1].toUpperCase()}`
}

/* -------------------------------- abilities ------------------------------ */

export const ABILITY_KINDS = ["connector", "skill", "plugin", "tool"] as const
export type AbilityKind = (typeof ABILITY_KINDS)[number]

const KIND_ALIASES: Record<string, AbilityKind> = {
  connector: "connector",
  connectors: "connector",
  mcp: "connector",
  skill: "skill",
  skills: "skill",
  plugin: "plugin",
  plugins: "plugin",
  tool: "tool",
  tools: "tool",
}

/** `<kind>:<id>`, for example `skill:research` or `connector:mcp_1`. */
export function parseAbilityRef(input: string): { kind: AbilityKind; id: string } {
  const i = input.indexOf(":")
  const kind = i > 0 ? KIND_ALIASES[input.slice(0, i).trim().toLowerCase()] : undefined
  const id = i > 0 ? input.slice(i + 1).trim() : ""
  if (!kind || !id) {
    throw new Error(`'${input}' is not an ability. Use <kind>:<id> with kind connector, skill, plugin or tool.`)
  }
  return { kind, id }
}

export interface BotAbilities {
  connectors?: { id: string; name?: string; status?: string }[]
  skills?: string[]
  plugins?: string[]
  tools?: { allowed?: string[]; permissions?: Record<string, string> }
  permission_level?: PermissionLevel
  permission_level_source?: string
}

/** The ids held for one kind. */
export function abilityIds(a: BotAbilities, kind: AbilityKind): string[] {
  if (kind === "connector") return (a.connectors ?? []).map((c) => c.id)
  if (kind === "skill") return a.skills ?? []
  if (kind === "plugin") return a.plugins ?? []
  return a.tools?.allowed ?? []
}

/** The PUT body that adds or removes one item; only the touched field is sent (the route keeps the rest). */
export function abilityPatch(
  current: BotAbilities,
  op: "add" | "remove",
  ref: { kind: AbilityKind; id: string },
): Record<string, unknown> {
  const held = abilityIds(current, ref.kind)
  const has = held.includes(ref.id)
  if (op === "add" && has) throw new Error(`${ref.kind}:${ref.id} is already on this bot.`)
  if (op === "remove" && !has) throw new Error(`${ref.kind}:${ref.id} is not on this bot.`)
  const next = op === "add" ? [...held, ref.id] : held.filter((x) => x !== ref.id)
  if (ref.kind === "connector") return { connectors: next }
  if (ref.kind === "skill") return { skills: next }
  if (ref.kind === "plugin") return { plugins: next }
  return { tools: { allowed: next } }
}

const KIND_HEADINGS: Record<AbilityKind, string> = {
  connector: "Connectors",
  skill: "Skills",
  plugin: "Plugins",
  tool: "Tools",
}

/** Lines for `gizzi bot abilities <bot>`: each kind, then the permission level. */
export function abilityLines(a: BotAbilities): string[] {
  const lines: string[] = []
  for (const kind of ABILITY_KINDS) {
    const ids = abilityIds(a, kind)
    lines.push(`${KIND_HEADINGS[kind]}: ${ids.length === 0 ? "none" : ""}`.trimEnd())
    for (const id of ids) {
      const c = kind === "connector" ? a.connectors?.find((x) => x.id === id) : undefined
      const label = c?.name && c.name !== id ? `${c.name} (${id})` : id
      lines.push(`  ${kind}:${label}${c?.status && c.status !== "enabled" ? `  [${c.status}]` : ""}`)
    }
  }
  lines.push(`Permission: ${permissionLabel(a.permission_level ?? "low_risk")}`)
  return lines
}

/* -------------------------------- triggers ------------------------------- */

export interface BotTrigger {
  kind: "schedule" | "webhook" | "connector_event"
  id: string
  name: string
  status: string
  lastFiredAt?: string | null
  errorReason?: string | null
  cron?: string | null
  nextRunAt?: string | null
  source?: string
  event?: string
  url?: string
}

const TRIGGER_HEADINGS: Record<BotTrigger["kind"], string> = {
  schedule: "Schedule",
  webhook: "Webhook",
  connector_event: "Connector event",
}

/** Lines for `gizzi bot triggers <bot>`, grouped Schedule / Webhook / Connector event. */
export function triggerLines(triggers: BotTrigger[]): string[] {
  if (triggers.length === 0) return ["No triggers. Nothing wakes this bot but a message."]
  const lines: string[] = []
  for (const kind of ["schedule", "webhook", "connector_event"] as const) {
    const group = triggers.filter((t) => t.kind === kind)
    if (group.length === 0) continue
    lines.push(`${TRIGGER_HEADINGS[kind]}:`)
    for (const t of group) {
      const what =
        kind === "schedule"
          ? (t.cron ?? "")
          : kind === "webhook"
            ? [t.source, t.event].filter(Boolean).join(" ")
            : (t.event ?? "")
      const bits = [t.status, what, t.lastFiredAt ? `last fired ${t.lastFiredAt}` : "", t.errorReason ?? ""]
      lines.push(`  ${t.name}  ${bits.filter(Boolean).join(" · ")}`)
    }
  }
  return lines
}

/* --------------------------------- style --------------------------------- */

const STOPS = ["less", "default", "more"] as const

/** One style flag value (`less|default|more`), or a plain error naming the flag. */
export function parseStop(flag: string, value: unknown): Stop {
  if (typeof value === "string" && (STOPS as readonly string[]).includes(value)) return value as Stop
  throw new Error(`--${flag} takes less, default or more.`)
}

/** The style patch from CLI args; empty when no style flag was passed. */
export function stylePatchFromArgs(args: Partial<Record<StyleField | "instructions", unknown>>): BehaviorStyle {
  const patch: BehaviorStyle = {}
  for (const f of STYLE_FIELDS) {
    if (args[f] !== undefined) patch[f] = parseStop(f, args[f])
  }
  if (args.instructions !== undefined) {
    const text = String(args.instructions)
    if (text.length > INSTRUCTIONS_MAX) throw new Error(`--instructions is over ${INSTRUCTIONS_MAX} characters.`)
    patch.instructions = text
  }
  return patch
}

export function styleLines(style: BehaviorStyle): string[] {
  const lines = STYLE_FIELDS.map((f) => `${f}: ${style[f] ?? "default (inherits)"}`)
  lines.push(`instructions: ${style.instructions?.trim() ? style.instructions : "none"}`)
  return lines
}

/* --------------------------- where a bot's data is ----------------------- */

/**
 * The platform agent id behind `name`: a local bot is registered first (its
 * link is kept in bot.json); a name with no local folder is taken as an
 * agent id of the signed-in account.
 */
export async function platformIdFor(name: string): Promise<string> {
  const local = await getBot(name)
  if (!local) return name
  return (await ensurePlatformBot(local.name)).id
}

const enc = encodeURIComponent

export async function fetchTriggers(name: string): Promise<BotTrigger[]> {
  const local = await getBot(name)
  let found: BotTrigger[] = []
  try {
    const id = await platformIdFor(name)
    const res = await platformRequest<{ triggers?: BotTrigger[] }>("GET", `/api/v1/bots/${enc(id)}/triggers`, undefined, LOOKUP)
    found = res?.triggers ?? []
  } catch (e) {
    // Signed out: a local bot still lists the routines that run on this machine.
    if (!(e instanceof PlatformSignedOutError) || !local) throw e
  }
  // The local routines run on this machine; the platform list does not know them.
  if (!local) return found
  const jobs = await listBotRoutines(local.name)
  const routines: BotTrigger[] = jobs.map((job) => ({
    kind: "schedule",
    id: job.id,
    name: botRoutineLabel(job.name),
    status: job.status,
    cron: scheduleWords(job.schedule, describeSchedule),
    nextRunAt: job.nextRunAt ?? null,
  }))
  return [...routines, ...found]
}

export async function fetchAbilities(name: string): Promise<BotAbilities> {
  const id = await platformIdFor(name)
  const res = await platformRequest<{ abilities?: BotAbilities }>("GET", `/api/v1/bots/${enc(id)}/abilities`, undefined, LOOKUP)
  return res?.abilities ?? {}
}

export async function putAbilities(name: string, body: Record<string, unknown>): Promise<BotAbilities> {
  const id = await platformIdFor(name)
  const res = await platformRequest<{ abilities?: BotAbilities }>("PUT", `/api/v1/bots/${enc(id)}/abilities`, body, LOOKUP)
  return res?.abilities ?? {}
}

/** Read the bot's own Behavior: SOUL.md for a local bot, the route otherwise. */
export async function fetchStyle(name: string): Promise<BehaviorStyle> {
  if (await getBot(name)) return readSoulStyle(name)
  const res = await platformRequest<{ style?: BehaviorStyle }>("GET", `/api/v1/agents/${enc(name)}/behavior`, undefined, LOOKUP)
  return res?.style ?? {}
}

export async function saveStyle(name: string, patch: BehaviorStyle): Promise<BehaviorStyle> {
  if (await getBot(name)) return writeSoulStyleFor(name, patch)
  const res = await platformRequest<{ style?: BehaviorStyle }>("PUT", `/api/v1/agents/${enc(name)}/behavior`, { style: patch }, LOOKUP)
  return res?.style ?? {}
}
