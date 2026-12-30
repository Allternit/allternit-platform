/**
 * Teams and bots of the owner's own, next to the built-in ones, and what any bot Office makes is told and
 * saved with. The same rules as allternit-ai `views/office/company/own.ts` and `setup-link.ts`: the texts,
 * limits and field names here have to match them word for word, because every app reads the same record.
 * The shared cases are own-teams.cases.json, and office-*.json are the web's own lists.
 *
 * Nothing here touches the account.
 */
import { randomBytes } from "node:crypto"
import CATALOG from "./office-catalog.json"
import PICTURES from "./office-pictures.json"
import ROLES_JSON from "./office-roles.json"

type Json = Record<string, any>

export interface OwnBot {
  /** `b-` and 6 letters or digits. Never used again, so a second try finds the same bot. */
  id: string
  n: string
  /** `pack/character` from the app's pictures. */
  art: string
  job: string
  /** Offered in its chat. It never starts by itself. */
  first?: string
  ask?: string[]
  /** The kinds of work other bots hand to it. */
  owns?: string[]
  /** It splits work, hands it out and checks what comes back. A lead always does. */
  splits?: boolean
  /** A bot already in the account that takes this place. Nothing about that bot is changed. */
  use?: string
}
export interface OwnTeam {
  /** `own-` and 6 letters or digits. */
  id: string
  name: string
  line?: string
  goal?: string
  /** One of its bots. Without it nobody leads. */
  lead?: string
  bots: OwnBot[]
}
/** A team as every command reads it, own or built in. */
export interface OfficeTeam {
  id: string
  name: string
  line: string
  goal: string
  /** The lead's name, empty when nobody leads. */
  ln: string
  rules: string[]
  jobs: string[]
  alone: string[]
  you: string[]
  art: string
  bots: [name: string, art: string, key?: string][]
  own?: OwnTeam
}
export interface Business {
  id: string
  n: string
  k: string
  o: [string, string, string[]][]
}

export const MOST = {
  teams: 12, bots: 12, allBots: 48, name: 40, line: 90, goal: 90, job: 240, first: 160, ask: 5, askText: 80, owns: 6, ownsText: 60,
} as const
export const PLAIN_ART = "originals/pip"
const ART = /^[a-z0-9][a-z0-9_-]{0,60}\/[a-z0-9][a-z0-9_-]{0,60}(#\w{1,20})?$/i

export const STOCK = CATALOG.teams as unknown as OfficeTeam[]
export const BUSINESSES = CATALOG.biz as unknown as Business[]

export const newId = (kind: "own" | "b"): string =>
  `${kind}-${[...randomBytes(6)].map((x) => (x % 36).toString(36)).join("")}`

/** One line of plain text. A line of its own could end the instructions block early. */
const squash = (v: unknown) => (typeof v === "string" ? v.replace(/\s+/g, " ").trim() : "")
const line = (v: unknown, max: number) => squash(v).slice(0, max).trim()
const lines = (v: unknown, most: number, max: number) =>
  [...new Set((Array.isArray(v) ? v : []).map((x) => line(x, max)).filter(Boolean))].slice(0, most)
export const sameName = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase()

/** The team as it is saved: trimmed, within the limits, no empty fields. Fields a newer app added stay. */
export function tidy(t: OwnTeam): OwnTeam {
  const { line: about, goal, lead, bots, ...rest } = t
  const kept = bots.slice(0, MOST.bots).map(({ first, ask, owns, splits, use, ...b }): OwnBot => {
    const f = line(first, MOST.first)
    const a = lines(ask, MOST.ask, MOST.askText)
    const o = lines(owns, MOST.owns, MOST.ownsText)
    return {
      ...b,
      n: line(b.n, MOST.name),
      art: ART.test(b.art) ? b.art : PLAIN_ART,
      job: line(b.job, MOST.job),
      ...(f ? { first: f } : {}),
      ...(a.length ? { ask: a } : {}),
      ...(o.length ? { owns: o } : {}),
      ...(splits ? { splits } : {}),
      ...(use ? { use } : {}),
    }
  })
  const l = line(about, MOST.line)
  const g = line(goal, MOST.goal)
  return {
    ...rest,
    name: line(t.name, MOST.name),
    ...(l ? { line: l } : {}),
    ...(g ? { goal: g } : {}),
    ...(lead && kept.some((b) => b.id === lead) ? { lead } : {}),
    bots: kept,
  }
}

/** The saved list, without what can't be a team. A record from before there were own teams has none. */
export function readOwn(v: unknown): OwnTeam[] {
  const seen = new Set<string>()
  const fresh = (id: unknown, kind: RegExp) => typeof id === "string" && kind.test(id) && !seen.has(id) && !!seen.add(id)
  return (Array.isArray(v) ? (v as Partial<OwnTeam>[]) : [])
    .filter((t) => t && fresh(t.id, /^own-[a-z0-9]{6}$/) && line(t.name, 1))
    .slice(0, MOST.teams)
    .map((t) =>
      tidy({
        ...(t as OwnTeam),
        bots: (Array.isArray(t.bots) ? t.bots : []).filter((b) => b && fresh(b.id, /^b-[a-z0-9]{6}$/) && line(b.n, 1)),
      }),
    )
}

export type Wrong = { /** A bot's id, or `team`. */ at: string; field: "name" | "job" | "use" | "bots"; why: string }

/** What has to change before this team can be saved, next to the owner's other teams. */
export function wrongIn(t: OwnTeam, all: readonly OwnTeam[]): Wrong[] {
  const out: Wrong[] = []
  const others = all.filter((x) => x.id !== t.id)
  const elsewhere = others.flatMap((x) => x.bots.map((b) => ({ b, team: x.name })))
  if (!t.name.trim()) out.push({ at: "team", field: "name", why: "Give the team a name." })
  else if (others.some((x) => sameName(x.name, t.name)))
    out.push({ at: "team", field: "name", why: "You already have a team with this name." })
  if (others.length >= MOST.teams) out.push({ at: "team", field: "bots", why: `You can have ${MOST.teams} teams of your own.` })
  if (!t.bots.length) out.push({ at: "team", field: "bots", why: "Add at least one bot." })
  if (t.bots.length > MOST.bots) out.push({ at: "team", field: "bots", why: `A team can have ${MOST.bots} bots.` })
  if (t.bots.length + elsewhere.length > MOST.allBots)
    out.push({ at: "team", field: "bots", why: `Your own teams can have ${MOST.allBots} bots together.` })
  for (const [i, b] of t.bots.entries()) {
    const twin = elsewhere.find((x) => sameName(x.b.n, b.n))
    if (!b.n.trim()) out.push({ at: b.id, field: "name", why: "Give this bot a name." })
    else if (t.bots.some((x, j) => j < i && sameName(x.n, b.n)))
      out.push({ at: b.id, field: "name", why: "Another bot in this team has this name." })
    else if (twin) out.push({ at: b.id, field: "name", why: `${twin.team} already has a bot with this name.` })
    if (!b.job.trim()) out.push({ at: b.id, field: "job", why: "Say what this bot does." })
    if (b.use && (t.bots.some((x, j) => j < i && x.use === b.use) || elsewhere.some((x) => x.b.use === b.use)))
      out.push({ at: b.id, field: "use", why: "That bot already has a place. Pick another one." })
  }
  return out
}

/** What `tidy` would cut. The app's boxes stop at the limit; a command or a file can go over it, and has to say so. */
export function tooLong(t: OwnTeam): string[] {
  const out: string[] = []
  const check = (what: string, v: unknown, max: number) => {
    if (squash(v).length > max) out.push(`${what} is longer than ${max} characters.`)
  }
  const checkList = (what: string, v: unknown, most: number, max: number) => {
    const all = Array.isArray(v) ? v : []
    if (new Set(all.map(squash).filter(Boolean)).size > most) out.push(`${what}: ${most} at most.`)
    for (const x of all) check(`${what}: "${squash(x).slice(0, 30)}…"`, x, max)
  }
  check("The team's name", t.name, MOST.name)
  check("What the team does", t.line, MOST.line)
  check("The team's goal", t.goal, MOST.goal)
  for (const b of t.bots) {
    const who = squash(b.n).slice(0, MOST.name) || "A bot"
    check(`The name "${who}…"`, b.n, MOST.name)
    check(`${who}'s job`, b.job, MOST.job)
    check(`${who}'s first job`, b.first, MOST.first)
    checkList(`${who}, always ask first`, b.ask, MOST.ask, MOST.askText)
    checkList(`${who}, owns`, b.owns, MOST.owns, MOST.ownsText)
  }
  return out
}

// ── one list of teams ─────────────────────────────────────────────────────

function asTeam(t: OwnTeam): OfficeTeam {
  const lead = t.bots.find((b) => b.id === t.lead)
  return {
    id: t.id,
    name: t.name,
    line: t.line ?? "",
    goal: t.goal ?? "",
    ln: lead?.n ?? "",
    rules: [],
    jobs: t.bots.flatMap((b) => (b.first ? [b.first] : [])),
    alone: [],
    you: [...new Set(t.bots.flatMap((b) => b.ask ?? []))],
    art: (lead ?? t.bots[0])?.art ?? PLAIN_ART,
    bots: t.bots.filter((b) => b !== lead).map((b) => [b.n, b.art, b.id]),
    own: t,
  }
}
/** The owner's own teams first, then the built-in ones. */
export const allTeams = (own: readonly OwnTeam[]): OfficeTeam[] => [...own.map(asTeam), ...STOCK]

export type NameOf = (key: string, was: string) => string
/** Names with the owner's changes. An own team has its names in itself, so a changed built-in name never lands on it. */
export const teamName = (t: OfficeTeam, nameOf: NameOf) => (t.own ? t.name : nameOf(`team:${t.id}`, t.name))
export const leadName = (t: OfficeTeam, nameOf: NameOf) => (t.own ? t.ln : nameOf(`bot:${t.ln}`, t.ln))

/** One bot of a team. `key` is how the company remembers it: `lead`, the catalog's name, or an own bot's id. */
export interface Place {
  key: string
  name: string
  art: string
  lead?: boolean
}
export function placesOf(t: OfficeTeam, nameOf: NameOf): Place[] {
  const key = t.own ? t.own.lead : "lead"
  return [
    ...(key ? [{ key, name: leadName(t, nameOf), art: t.art, lead: true }] : []),
    ...t.bots.map(([n, art, id]) => ({ key: id ?? n, name: t.own ? n : nameOf(`bot:${t.id}/${n}`, n), art })),
  ]
}
/** The key of one place in the whole company, as Set up keeps it. */
export const placeKey = (team: string, key: string) => `${team}/${key}`

// ── what a bot is told and saved with ─────────────────────────────────────

/** Everything other bots are shown about it (name, title, tagline, description, `owns`) and its own instructions. */
export interface BotRecord {
  systemPrompt: string
  title: string
  tagline: string
  description: string
  owns: string[]
  welcomeMessage: string
  starterPrompts: string[]
}
const ROLES = ROLES_JSON as Record<string, { does: string; owns: string[]; splits?: boolean } | undefined>
const cut = (s: string, max: number) => (s.length <= max ? s : `${s.slice(0, max - 1).replace(/\s+\S*$/, "")}…`)
const stop = (s: string) => (/[.!?…]$/.test(s) ? s : `${s}.`)
const items = (title: string, l: readonly string[]) => (l.length ? `${title}\n${l.map((x) => `- ${x}`).join("\n")}` : "")

export const BLOCK = /OFFICE JOB:\n[\s\S]*?\nEND OF OFFICE JOB/

/** What this bot is told. `places` are the bots that get made, under the names they get. */
export function recordOf(t: OfficeTeam, key: string, nameOf: NameOf, places: readonly Place[] = placesOf(t, nameOf)): BotRecord {
  const me = places.find((p) => p.key === key)!
  const mine = t.own?.bots.find((b) => b.id === key)
  const team = teamName(t, nameOf)
  const mates = places.filter((p) => p !== me).map((p) => p.name)
  const role = t.own || me.lead ? undefined : (ROLES[placeKey(t.id, key)] ?? ROLES[key])
  const splits = !!(me.lead || mine?.splits || role?.splits)
  const job = mine?.job ?? (me.lead ? `Take a job for the ${team} team, split it into parts and see it through` : (role?.does ?? key))
  const owns = mine
    ? (mine.owns ?? [cut(mine.job, MOST.ownsText)])
    : me.lead
      ? [`${t.name} jobs with several parts`, ...t.jobs].slice(0, MOST.owns)
      : (role?.owns ?? [key.toLowerCase()])
  const about = [t.line && stop(`The team: ${t.line}`), t.goal && stop(`Its goal: ${t.goal}`)].filter(Boolean).join(" ")
  const who = me.lead
    ? `You are ${me.name}. You lead the ${team} team${mates.length ? `: ${mates.join(", ")}` : ""}.`
    : `You are ${me.name}, ${t.own || sameName(me.name, key) ? "a bot" : `the ${key}`} on the ${team} team.`
  const systemPrompt =
    [
      `OFFICE JOB:\n${who}${me.lead || !mates.length ? "" : ` The other bots on it: ${mates.join(", ")}.`}`,
      about,
      `Your job: ${stop(job)}`,
      items("You own this work:", owns),
      items("You may do these without asking:", t.alone),
      items("ALWAYS ASK FIRST (never do these without the user's explicit yes):", mine ? (mine.ask ?? []) : t.you),
      items("Working with other bots:", [
        "Do the work you own yourself. When a job, or a part of it, belongs to another of the user's bots, hand it to that bot. When you have message_agent, it shows each bot and what it owns, and sends it the work. Give it the links, the context and what done means, because it cannot see this chat.",
        splits
          ? "Split a big job into parts and give each part to the bot that owns it. Check what comes back against what was asked. Send weak work back and say what to fix. The job is done when every part is checked."
          : "When a bot gives you work, do your part and hand it back with proof.",
        "You have only the tools and accounts this user gave you. If you cannot reach a bot or an app, say so and name what is missing. Never say something was sent, posted or done when it was not.",
      ]),
    ]
      .filter(Boolean)
      .join("\n\n") + "\nEND OF OFFICE JOB"
  const stockLead = !!me.lead && !mine
  const tagline = cut(stockLead ? `Leads ${team}` : job, 90)
  const long = tagline !== job && !stockLead
  return {
    systemPrompt,
    owns,
    tagline,
    title: me.lead ? `Leads ${team}` : t.own || sameName(me.name, key) ? team : `${key}, ${team}`,
    // The tagline is shown right before it, so this says only what the tagline leaves out.
    description: [
      `${me.lead ? "Leads" : "Works on"} the ${team} team.`,
      long && stop(job),
      t.line && stop(t.line),
      splits && "Splits work, hands it out and checks it.",
    ]
      .filter(Boolean)
      .join(" "),
    welcomeMessage: `Hi, I’m ${me.name}. ${mine ? stop(tagline) : me.lead ? `Give ${team} a job and I’ll get it done with the team.` : `I work for ${team}.`}`,
    starterPrompts: mine ? (mine.first ? [mine.first] : []) : me.lead ? t.jobs.slice(0, 3) : [],
  }
}

/** Puts the Office part in a bot's instructions, in the place of an older one. The rest of them stays as it is. */
export const withJob = (was: string, block: string) =>
  BLOCK.test(was) ? was.replace(BLOCK, () => block) : was.trim() ? `${was.trimEnd()}\n\n${block}` : block

// ── who fills each place ──────────────────────────────────────────────────

export interface AccountBot {
  id: string
  name: string
  /** The place it was made for. */
  team?: string
  role?: string
}
/**
 * `kept` = made before, `use` = a bot of yours, `new` = made now, `clash` = you have a bot with this name and
 * have not said which, `gone` = the bot you picked is not in the account.
 */
export type Fill = "kept" | "use" | "new" | "clash" | "gone"
export interface Filled extends Place {
  team: string
  fill: Fill
  use?: string
  bot?: AccountBot
  /** A bot with the same name. `busy` = it has another place already. */
  twin?: AccountBot & { busy?: boolean }
}
export type Crew = Record<string, Record<string, string>>
export interface Wanted {
  id: string
  places: (Place & { use?: string })[]
}

/** Every bot of these teams and where it comes from. `answers`: `new`, or the bot to use, for a name you already have. */
export function fillOf(teams: readonly Wanted[], crew: Crew, account: readonly AccountBot[], answers: Record<string, string> = {}): Filled[] {
  const by = new Map(account.map((b) => [b.id, b]))
  const all = teams.flatMap((t) => t.places.map((p) => ({ ...p, team: t.id })))
  const first = all.map((p): Filled => {
    if (p.use) {
      const bot = by.get(p.use)
      return bot ? { ...p, fill: "use", bot } : { ...p, fill: "gone" }
    }
    const bot = by.get(crew[p.team]?.[p.key] ?? "") ?? account.find((b) => b.team === p.team && b.role === p.key)
    return bot ? { ...p, fill: "kept", bot } : { ...p, fill: "new" }
  })
  const busy = new Set([...first.flatMap((p) => p.bot?.id ?? []), ...Object.values(crew).flatMap((c) => Object.values(c))])
  return first.map((p) => {
    const twins = p.fill === "new" ? account.filter((b) => sameName(b.name, p.name)) : []
    if (!twins.length || answers[placeKey(p.team, p.key)] === "new") return p
    const free = twins.find((b) => !busy.has(b.id))
    return { ...p, fill: "clash", twin: free ?? { ...twins[0], busy: true } }
  })
}
export const countOf = (l: readonly Filled[]) => ({
  all: l.length,
  fresh: l.filter((p) => p.fill === "new").length,
  reused: l.filter((p) => p.fill === "kept" || p.fill === "use").length,
  open: l.filter((p) => p.fill === "clash" || p.fill === "gone").length,
})

// ── Set up's saved draft ──────────────────────────────────────────────────

export interface Draft {
  name: string
  biz: Business
  types: { name: string; fields?: string[] }[]
  links: [string, string, string][]
  /** Files Set up was given, by the catalog's name for each. */
  have: Record<string, { from: string; app?: string; found?: boolean }>
  off: ReadonlySet<string>
  /** Built-in teams added to the ones this kind of business starts with. */
  more: ReadonlySet<string>
  /** What was said about a name the account already has: `new`, or the bot to use. */
  same: Record<string, string>
  decide: "same" | "limit" | "person" | ""
}

/** The types and relationships a business starts with, in its own words. */
function ontologyOf(b: Business) {
  const w = (CATALOG.words as unknown as Record<string, { ks: { n: string; p: string[] }[]; ls: [string, string, string][] }>)[b.k]
  const name = (t: string) => b.o.find((o) => o[0] === t)?.[1] ?? t
  return {
    types: w.ks.map((k) => ({ name: name(k.n), fields: k.p })),
    links: w.ls.map(([a, l, z]): [string, string, string] => [name(a), l, name(z)]),
  }
}

export function readDraft(saved: Json | undefined): Draft {
  const s = saved ?? {}
  const biz = BUSINESSES.find((b) => b.id === s.biz) ?? BUSINESSES.find((b) => b.id === "software-company")!
  const onto = s.onto ?? ontologyOf(biz)
  return {
    name: String(s.name ?? "").trim(),
    biz,
    types: onto.types ?? [],
    links: onto.links ?? [],
    have: s.have ?? {},
    off: new Set<string>(s.off ?? []),
    more: new Set<string>(s.more ?? []),
    same: s.same ?? {},
    decide: ["same", "limit", "person"].includes(s.decide) ? s.decide : "",
  }
}

const startsWith = (b: Business) => CATALOG.kinds.find((k) => k.id === b.k)?.teams ?? []

/** Every team there is to pick: your own, the ones this kind of business starts with, then the others. */
export function teamChoices(d: Draft, own: readonly OwnTeam[] = []): { t: OfficeTeam; from: "own" | "kind" | "more"; on: boolean }[] {
  const kind = startsWith(d.biz).flatMap((id) => STOCK.find((t) => t.id === id) ?? [])
  return [
    ...own.map((t) => ({ t: asTeam(t), from: "own" as const, on: !d.off.has(t.id) })),
    ...kind.map((t) => ({ t, from: "kind" as const, on: !d.off.has(t.id) })),
    ...STOCK.filter((t) => !kind.includes(t)).map((t) => ({ t, from: "more" as const, on: d.more.has(t.id) })),
  ]
}
/** Turns one team on or off, whichever list it is in. */
export function turnTeam(saved: Json, id: string, on: boolean): Json {
  const d = readDraft(saved)
  const more = STOCK.some((t) => t.id === id) && !startsWith(d.biz).includes(id)
  const key = more ? "more" : "off"
  const set = new Set(d[key])
  if (on === more) set.add(id)
  else set.delete(id)
  return { ...saved, [key]: [...set] }
}

export interface BuildTeam {
  id: string
  name: string
  /** Its bots, the lead first when it has one. `use` = a bot already in the account. */
  places: (Place & { use?: string })[]
}
/**
 * These teams, ready to be made, without the bots that are off. Other bots send work by name, so a built-in bot
 * whose name is taken gets its team's name too. Bots of your own keep the name you gave them, and so do bots
 * that are already made (`crew`).
 */
export function buildOf(teams: readonly OfficeTeam[], d: Pick<Draft, "off" | "same">, nameOf: NameOf, crew: Crew = {}): BuildTeam[] {
  const taken = new Set<string>()
  const free = (name: string) => {
    const k = name.trim().toLowerCase()
    return !taken.has(k) && !!taken.add(k)
  }
  const rank = (t: OfficeTeam) => (t.own ? 0 : crew[t.id] ? 1 : 2)
  const built = new Map(
    [...teams]
      .sort((a, b) => rank(a) - rank(b))
      .map((t) => [
        t.id,
        {
          id: t.id,
          name: teamName(t, nameOf),
          places: placesOf(t, nameOf)
            .filter((p) => p.lead || !d.off.has(placeKey(t.id, p.key)))
            .map((p) => {
              const said = d.same[placeKey(t.id, p.key)]
              const use = said ? (said === "new" ? undefined : said) : t.own?.bots.find((b) => b.id === p.key)?.use
              let name = p.name
              if (!free(name) && !t.own) {
                name = `${p.name} (${teamName(t, nameOf)})`
                for (let i = 2; !free(name); i++) name = `${p.name} ${i}`
              }
              return { ...p, name, ...(use ? { use } : {}) }
            }),
        },
      ]),
  )
  return teams.map((t) => built.get(t.id)!)
}

// ── saving a bot ──────────────────────────────────────────────────────────

/** A picture the app can draw, or undefined. `#…` is a colour and stays with it. */
export function pictureOf(art: string): string | undefined {
  const [pack, sprite] = art.split("#")[0].split("/")
  return (PICTURES as Record<string, string[]>)[pack]?.includes(sprite) ? `${pack}/${sprite}` : undefined
}

function avatarOf(art: string): Json {
  return {
    type: "mascot",
    mascotTemplate: "pet",
    colors: { primary: "#6B7280", secondary: "#ffffff", glow: "#6B7280" },
    pet: {
      spriteUrl: `/avatar-packs/${pictureOf(art) ?? PLAIN_ART}-sheet.webp`,
      frameWidth: 192,
      frameHeight: 208,
      columns: 8,
      rows: 9,
    },
  }
}

const handleFrom = (name: string) =>
  name.toLowerCase().trim().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 64) || "my-bot"

/** The body of `POST /api/v1/agents` for one place, the same as Create bot in the app sends. No tools and no sign-ins. */
export function newBotBody(team: string, place: Place, r: BotRecord, rulesText: string, taken: Iterable<string>): Json {
  const used = new Set([...taken].map((x) => x.toLowerCase()))
  const base = handleFrom(place.name)
  let handle = base
  for (let i = 2; used.has(handle); i++) handle = `${base}-${i}`
  const avatar = avatarOf(place.art)
  const profile = {
    displayName: place.name,
    tagline: r.tagline,
    welcomeMessage: r.welcomeMessage,
    starterPrompts: r.starterPrompts,
    accentColor: "#B08D6E",
    groupChatEnabled: true,
    botCategory: "custom",
    title: r.title,
    handle,
  }
  return {
    // The account takes no name under 3 characters.
    name: handle.length >= 3 ? handle : `${handle}-bot`,
    description: r.description,
    type: "specialist",
    // Both empty: it follows the account's default model, as a bot made in the app without a brain does.
    model: "",
    provider: "",
    capabilities: [],
    system_prompt: `${r.systemPrompt}${rulesText}`,
    tools: [],
    max_iterations: 10,
    temperature: 0.7,
    config: {
      officeTeam: team,
      officeRole: place.key,
      officeName: place.name,
      officeArt: place.art,
      avatar,
      isBot: true,
      botProfile: profile,
    },
    avatar: JSON.stringify(avatar),
    character_json: {
      identity: { setup: "generalist", className: place.name, specialtySkills: [], temperament: "balanced", personalityTraits: [], backstory: "" },
      roleCard: { domain: "custom", inputs: [], outputs: [], definitionOfDone: [], hardBans: [], escalation: [], metrics: [] },
      voice: { style: "", rules: [], microBans: [], tone: { formality: 0.5, enthusiasm: 0.5, empathy: 0.5, directness: 0.5 } },
      progression: { class: "Generalist", relevantStats: [], level: { maxLevel: 99, xpFormula: "linear" } },
      avatar: { type: "mascot", mascot: { template: "bot" }, style: { primaryColor: "#B08D6E", accentColor: "#1e1c1a" } },
    },
    trust_tier: "standard",
    harness_config: { mode: "cloud" },
    enabled_modes: ["chat"],
    allowed_skills: [],
    allowed_tools: [],
    category: "general",
    tags: ["office", team],
    owns: r.owns,
    data_classification: "internal",
    write_scope: "workspace",
    is_bot: true,
    bot_profile: profile,
    vm_operator: {
      enabled: true,
      provider: "cloud-desktop",
      computerKind: "cloud_desktop",
      persistence: "persistent",
      resources: { cpu: "2", memory: "4096", disk: "20480" },
      allowedActions: ["command", "browser", "file", "desktop"],
      networkPolicy: "restricted",
      autoStart: false,
    },
  }
}

/** What a change to its place writes to a bot Office made, or undefined when it has it all already. */
export function botUpdate(
  bot: { systemPrompt: string; description: string; owns: string[]; config: Json },
  place: Place,
  r: BotRecord,
): Json | undefined {
  const profile = (bot.config.botProfile ?? {}) as Json
  const named = bot.config.officeName !== place.name
  const drawn = bot.config.officeArt !== place.art
  const told =
    BLOCK.exec(bot.systemPrompt)?.[0] !== r.systemPrompt ||
    JSON.stringify(bot.owns) !== JSON.stringify(r.owns) ||
    bot.description !== r.description
  const starts = JSON.stringify(profile.starterPrompts ?? []) !== JSON.stringify(r.starterPrompts)
  if (!named && !drawn && !told && !starts) return undefined
  return {
    system_prompt: withJob(bot.systemPrompt, r.systemPrompt),
    description: r.description,
    owns: r.owns,
    // The account merges `config` key by key but replaces a whole profile, so the profile goes back complete.
    // A name or picture the person chose in the bot's own settings stays unless the place itself changed.
    config: {
      officeName: place.name,
      officeArt: place.art,
      botProfile: {
        ...profile,
        title: r.title,
        tagline: r.tagline,
        starterPrompts: r.starterPrompts,
        ...(named ? { displayName: place.name, welcomeMessage: r.welcomeMessage } : {}),
      },
      ...(drawn ? { avatar: avatarOf(place.art) } : {}),
    },
  }
}
