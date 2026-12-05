/**
 * Behavior style: four three-stop controls (warmth, enthusiasm, headers and
 * lists, emoji) plus free-text instructions. A bot keeps it in the front
 * matter of its SOUL.md:
 *
 *   ---
 *   style:
 *     warmth: more
 *     emoji: less
 *     instructions: |
 *       Sign off with your name.
 *   ---
 *   # SOUL — ada
 *   ...
 *
 * `default` (or unset) adds nothing to the system prompt; each other stop adds
 * exactly one short line; instructions go in verbatim inside a delimited
 * block. A bot's set fields override the user's; unset fields inherit. The
 * Rust twin is cmd/allternit-api/src/behavior_style.rs — keep lines identical.
 */
import { parse as parseYaml, stringify as stringifyYaml } from "yaml"

export type Stop = "less" | "default" | "more"
export const STYLE_FIELDS = ["warmth", "enthusiasm", "headers", "emoji"] as const
export type StyleField = (typeof STYLE_FIELDS)[number]
export const INSTRUCTIONS_MAX = 4000

/** Every field optional: unset = inherit (bots) or default (the user). */
export type BehaviorStyle = Partial<Record<StyleField, Stop>> & { instructions?: string }

const LINES: Record<StyleField, Record<"less" | "more", string>> = {
  warmth: { more: "Be warm and personable.", less: "Keep a neutral, matter-of-fact tone." },
  enthusiasm: { more: "Be upbeat and show enthusiasm.", less: "Stay calm and low-key; skip exclamation marks." },
  headers: { more: "Use headers and lists to structure answers.", less: "Write in plain paragraphs; avoid headers and lists." },
  emoji: { more: "Use emoji where they fit.", less: "Do not use emoji." },
}

function asStop(v: unknown): Stop | undefined {
  return v === "less" || v === "default" || v === "more" ? v : undefined
}

/** Keep only valid fields; drops empty instructions. */
export function normalizeStyle(raw: unknown): BehaviorStyle {
  const out: BehaviorStyle = {}
  if (!raw || typeof raw !== "object") return out
  const r = raw as Record<string, unknown>
  for (const f of STYLE_FIELDS) {
    const s = asStop(r[f])
    if (s) out[f] = s
  }
  if (typeof r.instructions === "string" && r.instructions.trim()) out.instructions = r.instructions
  return out
}

export function isEmptyStyle(style: BehaviorStyle): boolean {
  return Object.keys(normalizeStyle(style)).length === 0
}

/** The one line a stop adds; undefined for `default`. */
export function stopLine(field: StyleField, stop: Stop): string | undefined {
  return stop === "default" ? undefined : LINES[field][stop]
}

/** `bot` wins where set; unset fields come from `base` (the user's style). */
export function styleOver(bot: BehaviorStyle, base: BehaviorStyle): BehaviorStyle {
  const out: BehaviorStyle = {}
  for (const f of STYLE_FIELDS) {
    const s = bot[f] ?? base[f]
    if (s) out[f] = s
  }
  const instructions = bot.instructions?.trim() ? bot.instructions : base.instructions
  if (instructions?.trim()) out.instructions = instructions
  return out
}

/** PUT semantics: fields in `patch` replace, omitted keep, instructions "" clears. */
export function applyStylePatch(current: BehaviorStyle, patch: BehaviorStyle): BehaviorStyle {
  const out: BehaviorStyle = { ...current }
  for (const f of STYLE_FIELDS) {
    const s = asStop(patch[f])
    if (s) out[f] = s
  }
  if (patch.instructions !== undefined) {
    if (patch.instructions.trim()) out.instructions = patch.instructions
    else delete out.instructions
  }
  return out
}

/** The system-prompt layer for a style, or undefined when it adds nothing. */
export function styleBlock(style: BehaviorStyle): string | undefined {
  const lines: string[] = []
  for (const f of STYLE_FIELDS) {
    const s = style[f]
    const line = s ? stopLine(f, s) : undefined
    if (line) lines.push(line)
  }
  if (style.instructions?.trim()) {
    lines.push(`<behavior_instructions>\n${style.instructions}\n</behavior_instructions>`)
  }
  return lines.length > 0 ? lines.join("\n") : undefined
}

/* ---------------------------------------------------------------- SOUL.md */

/** Split `---\n<yaml>\n---\n<body>`. No front matter → { frontMatter: undefined, body: text }. */
export function splitFrontMatter(text: string): { frontMatter?: string; body: string } {
  const open = text.startsWith("---\n") ? 4 : text.startsWith("---\r\n") ? 5 : 0
  if (!open) return { body: text }
  let offset = open
  while (offset <= text.length) {
    const nl = text.indexOf("\n", offset)
    const end = nl === -1 ? text.length : nl + 1
    if (text.slice(offset, end).trimEnd() === "---") {
      const body = text.slice(end)
      return { frontMatter: text.slice(open, offset), body: body.startsWith("\n") ? body.slice(1) : body }
    }
    if (nl === -1) break
    offset = end
  }
  return { body: text }
}

/** The bot's style from a SOUL.md (empty when absent or unreadable). */
export function soulStyle(soul: string | null | undefined): BehaviorStyle {
  const fm = soul ? splitFrontMatter(soul).frontMatter : undefined
  if (fm === undefined) return {}
  try {
    return normalizeStyle((parseYaml(fm) as Record<string, unknown> | null)?.style)
  } catch {
    return {}
  }
}

/** The SOUL body (front matter removed) for prompt injection. */
export function soulBody(soul: string): string {
  return splitFrontMatter(soul).body
}

/**
 * Rewrite a SOUL.md with `style` in its front matter. Other front-matter keys
 * and the body are kept; an empty style drops the `style:` key (and the front
 * matter when nothing else is left). Old SOUL files gain front matter only
 * when a style is set.
 */
export function writeSoulStyle(soul: string, style: BehaviorStyle): string {
  const { frontMatter, body } = splitFrontMatter(soul)
  let map: Record<string, unknown> = {}
  if (frontMatter !== undefined) {
    try {
      const parsed = parseYaml(frontMatter)
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) map = parsed as Record<string, unknown>
    } catch {
      map = {}
    }
  }
  const clean = normalizeStyle(style)
  if (Object.keys(clean).length === 0) delete map.style
  else map.style = clean
  if (Object.keys(map).length === 0) return body
  return `---\n${stringifyYaml(map)}---\n\n${body}`
}
