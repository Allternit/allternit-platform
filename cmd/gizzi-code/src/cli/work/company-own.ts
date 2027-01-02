/**
 * Teams and bots of the owner's own from the terminal: show, add, change, remove, export, import and make them.
 * The rules are own-teams.ts (the contract every app follows); the record and its guard are company.ts.
 *
 * Every write here needs the account: a team that is only on this computer would later meet the newer one.
 */
import { createHash, randomUUID } from "node:crypto"
import {
  CHANGED, MAX_PACKED, commit, fail, list, madeFor, nameOfIn, obj, pack, plainError, rulesText, safe, save, teamTitle, withCompany, wrap,
  type Bot, type Deps, type Json, type Kept, type Output,
} from "./company"
import {
  BLOCK, PLAIN_ART, STOCK, allTeams, botUpdate, buildOf, countOf, fillOf, newBotBody, newId, pictureOf, placeKey, placesOf, readDraft, readOwn, recordOf, sameName, teamChoices, teamName, tidy, tooLong, turnTeam, withJob, wrongIn,
  type AccountBot, type BuildTeam, type Crew, type Fill, type Filled, type OfficeTeam, type OwnBot, type OwnTeam, type Place,
} from "./own-teams"

/** `next`: nothing was done yet. Running the command again with this answer does what `lines` say. */
export type Asked = Output & { next?: string }

const TOO_BIG =
  "Your company would be bigger than your account can keep. Make this team’s text shorter, or remove a document you don’t need."
const NO_ROOM = "This is more than your account can keep. Turn a team off, or remove a document you don’t need."
const NOT_LISTED = "Your bots could not be listed. Try again."
/** Said before bots are made and in the docs: what a bot made here can't do yet. */
export const LIMITS =
  "A new bot has no sign-ins, tools or schedules until you add them. A bot made in the terminal starts at Ask first: it waits for your yes before it acts, and before it hands work to another bot, until you change that in the app."

const many = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`
const cmd = (rest: string) => `gizzi company ${rest}`

// ── reading ───────────────────────────────────────────────────────────────

const crewOf = (company: Json): Crew => obj(company.crew)
const draftOf = (company: Json) => readDraft(obj(company.setup))
const teamsIn = (company: Json) => allTeams(readOwn(company.own))

/** Whether the team is in the company, or in its plan while the company is not made yet. */
function isIn(company: Json, t: OfficeTeam): boolean {
  if (t.own) return !draftOf(company).off.has(t.id)
  if (company.made || list(company.joined).length) return list(company.joined).includes(t.id)
  return teamChoices(draftOf(company)).some((c) => c.t.id === t.id && c.on)
}

const match = <T>(all: readonly T[], key: string, idOf: (x: T) => string, nameOf: (x: T) => string) =>
  all.find((x) => sameName(idOf(x), key)) ?? all.find((x) => sameName(nameOf(x), key))

function anyTeam(company: Json, key: string): { t: OfficeTeam; why?: undefined } | { t?: undefined; why: string } {
  const t = match(teamsIn(company), key, (x) => x.id, (x) => teamName(x, nameOfIn(company)))
  return t ? { t } : { why: `There is no team "${key}". See them all: ${cmd("teams")}` }
}
function ownTeam(company: Json, key: string): { t: OwnTeam; why?: undefined } | { t?: undefined; why: string } {
  const { t, why } = anyTeam(company, key)
  if (!t) return { why }
  if (!t.own) return { why: `${teamName(t, nameOfIn(company))} is a built-in team, so its bots can't be changed here. You can turn it and its bots on or off: ${cmd(`turn-off ${t.id}`)}` }
  return { t: t.own }
}
const ownBot = (t: OwnTeam, key: string) => match(t.bots, key, (b) => b.id, (b) => b.n)
const placeIn = (places: readonly Place[], key: string) => match(places, key, (p) => p.key, (p) => p.name)

/** One team's bots under the names they get next to the other teams in the company. */
function planTeam(company: Json, t: OfficeTeam): BuildTeam {
  const others = teamsIn(company).filter((x) => x.id !== t.id && isIn(company, x))
  return buildOf([...others, t], draftOf(company), nameOfIn(company), crewOf(company)).at(-1)!
}

/** Bots that are only on this device can't be reached by the others, so they can't take a place. */
const reachable = (b: Bot) => !b.id.startsWith("local-agent-")
const asAccountBot = (b: Bot): AccountBot => ({
  id: b.id,
  name: b.name,
  team: typeof b.config.officeTeam === "string" ? b.config.officeTeam : undefined,
  role: typeof b.config.officeRole === "string" ? b.config.officeRole : undefined,
})
const rowsOf = (company: Json, plan: readonly BuildTeam[], bots: readonly Bot[]) =>
  fillOf(plan, crewOf(company), bots.filter(reachable).map(asAccountBot), draftOf(company).same)

/** Room for the ids of bots that are still to be made is part of the size. */
function fits(company: Json, plan: readonly BuildTeam[]): boolean {
  const crew = { ...crewOf(company) }
  for (const t of plan) crew[t.id] = { ...crew[t.id], ...Object.fromEntries(t.places.filter((p) => !crew[t.id]?.[p.key]).map((p) => [p.key, randomUUID()])) }
  return pack({ ...company, crew }).length <= MAX_PACKED
}

type Need = (company: Kept) => Promise<Asked> | Asked
/** Runs `then` on the account's newest record, never on this computer's older copy. */
const online = (deps: Deps, then: Need): Promise<Asked> =>
  withCompany(deps, (kept, unreached) =>
    unreached || kept.dirty ? fail("Your account could not be reached, so nothing was changed. Try again.") : then(kept),
  )

// ── showing teams ─────────────────────────────────────────────────────────

type State = "made" | "to be made" | "off"
const SAY: Record<State, string> = { made: "made", "to be made": "still to be made", off: "off" }

function statesOf(company: Json, t: OfficeTeam): (Place & { state: State; botId: string | null })[] {
  const { off } = draftOf(company)
  const crew = crewOf(company)[t.id] ?? {}
  const named = planTeam(company, t).places
  return placesOf(t, nameOfIn(company)).map((p) => ({
    ...p,
    name: named.find((x) => x.key === p.key)?.name ?? p.name,
    state: !p.lead && off.has(placeKey(t.id, p.key)) ? "off" : crew[p.key] ? "made" : "to be made",
    botId: crew[p.key] ?? null,
  }))
}

export type TeamRow = {
  id: string; name: string; lead: string; own: boolean; rules: string[]
  bots: { key: string; name: string; lead: boolean; state: State; botId: string | null }[]
}
const rowOf = (company: Json, t: OfficeTeam): TeamRow => {
  const places = statesOf(company, t)
  return {
    id: t.id,
    name: teamName(t, nameOfIn(company)),
    lead: places.find((p) => p.lead)?.name ?? "",
    own: !!t.own,
    rules: list<string>(obj(company.rules)[t.id] ?? t.rules),
    bots: places.map(({ key, name, lead, state, botId }) => ({ key, name, lead: !!lead, state, botId })),
  }
}

/** The teams in the company or its plan, and the ones that can be added. */
export function teamRows(company: Json): { made: boolean; teams: TeamRow[]; others: TeamRow[] } {
  const all = teamsIn(company).map((t) => ({ on: isIn(company, t), row: rowOf(company, t) }))
  return {
    made: !!company.made || list(company.joined).length > 0,
    teams: all.filter((x) => x.on).map((x) => x.row),
    others: all.filter((x) => !x.on).map((x) => x.row),
  }
}
export const botsLine = (row: TeamRow) => `Bots: ${row.bots.map((b) => `${b.name} (${SAY[b.state]})`).join(", ")}`

export const teams = (deps: Deps): Promise<Output> =>
  withCompany(deps, ({ company }) => {
    const got = teamRows(company)
    return {
      ok: true,
      lines: [
        "Teams",
        ...(got.made ? [] : wrap(`This is the plan. Nothing is made yet. See what gets made: ${cmd("create")}`, "  ")),
        ...(got.teams.length ? [] : ["  No teams yet."]),
        ...got.teams.flatMap((t) => [
          ...wrap(`${teamTitle(`${t.name} (${t.id})`, t.lead, t.bots.length)}${t.own ? ". Your own team" : ""}`, "  "),
          ...wrap(botsLine(t), "    "),
          ...t.rules.flatMap((r) => wrap(r, "    - ")),
        ]),
        ...(got.others.length
          ? ["", "Not in your company", ...wrap(got.others.map((t) => `${t.name} (${t.id})`).join(", "), "  "), `  Add one: ${cmd("turn-on <team>")}`]
          : []),
        "",
        `Make your own: ${cmd('add-team <name> --bot "Name: what it does"')}`,
      ],
      json: { ok: true, ...got },
    }
  })

const FILL: Record<Fill, (p: Filled) => string> = {
  new: () => "New",
  kept: () => "Already made",
  use: (p) => (p.bot && p.bot.name !== p.name ? `Your bot ${p.bot.name}, as it is` : "Your bot, as it is"),
  gone: () => "To choose. The bot you picked is not in your account any more",
  clash: (p) => (p.twin?.busy ? "To choose. You already have a bot with this name, and it has another place" : "To choose. You already have a bot with this name"),
}

/** One team with all its bots: what each does, owns and asks first, and the account bot behind it. */
export function team(deps: Deps, key: string): Promise<Output> {
  return withCompany(deps, async ({ company }) => {
    const { t, why } = anyTeam(company, key)
    if (!t) return fail(why)
    const nameOf = nameOfIn(company)
    const row = rowOf(company, t)
    let fills: Filled[] = []
    let note = ""
    try {
      fills = rowsOf(company, [planTeam(company, t)], await deps.bots.list())
    } catch (e) {
      note = `Your bots could not be listed, so this is what your company says. ${plainError(e)}`
    }
    const places = statesOf(company, t).filter((p) => p.state !== "off" || p.lead)
    const bots = row.bots.map((b) => {
      const mine = t.own?.bots.find((x) => x.id === b.key)
      const all = places.some((p) => p.key === b.key) ? places : placesOf(t, nameOf)
      const r = recordOf(t, b.key, nameOf, all)
      const fill = fills.find((f) => f.key === b.key)
      return { ...b, art: mine?.art, does: mine?.job ?? r.tagline, owns: r.owns, ask: mine ? (mine.ask ?? []) : t.you, first: mine?.first, splits: r.description.endsWith("Splits work, hands it out and checks it."), use: mine?.use, fill: fill?.fill ?? null, now: fill ? FILL[fill.fill](fill) : b.state === "off" ? "Off" : SAY[b.state] }
    })
    return {
      ok: true,
      lines: [
        ...wrap(`${teamTitle(`${row.name} (${row.id})`, row.lead, row.bots.length)}${row.own ? ". Your own team" : ""}`),
        ...(isIn(company, t) ? [] : ["Not in your company"]),
        ...(t.line ? wrap(t.line) : []),
        ...(t.goal ? wrap(`Goal: ${t.goal}`) : []),
        ...(note ? wrap(note) : []),
        ...bots.flatMap((b) => [
          "",
          ...wrap(`${b.name}${b.lead ? ", leads" : ""} (${b.key}). ${b.now}`),
          ...wrap(b.does, "  "),
          ...wrap(`Owns: ${b.owns.join(", ")}`, "  "),
          ...(b.ask.length ? wrap(`Told to ask first: ${b.ask.join(", ")}`, "  ") : []),
          ...(b.splits ? ["  Splits work, hands it out and checks it"] : []),
          ...(b.first ? wrap(`Offers to start with: ${b.first}`, "  ") : []),
        ]),
        ...(row.rules.length ? ["", "Rules", ...row.rules.flatMap((r) => wrap(r, "  - "))] : []),
      ],
      json: { ok: true, team: { ...row, line: t.line, goal: t.goal, in: isIn(company, t), bots }, ...(note ? { warning: note } : {}) },
    }
  })
}

// ── changing the record ───────────────────────────────────────────────────

/** The record with this team saved in it, as the web saves one. The other teams stay exactly as they were stored. */
export function withTeam(company: Json, next: OwnTeam): Json {
  const own = list<Json>(company.own)
  const was = readOwn(company.own).find((t) => t.id === next.id)
  const before = (id: string) => was?.bots.find((b) => b.id === id)
  const moved = next.bots.filter((b) => before(b.id)?.use !== b.use)
  const out: Json = { ...company, own: was ? own.map((t) => (t?.id === next.id ? next : t)) : [...own, next] }
  const had = crewOf(company)[next.id]
  if (company.made || had)
    out.crew = {
      ...crewOf(company),
      [next.id]: Object.fromEntries(
        next.bots.flatMap((b): [string, string][] => {
          // A place that did not move keeps what it had, so a bot that is gone does not come back with every save.
          const bot = moved.includes(b) ? b.use : had?.[b.id]
          return bot ? [[b.id, bot]] : []
        }),
      ),
    }
  const same = obj(obj(company.setup).same)
  const stale = moved.map((b) => placeKey(next.id, b.id)).filter((k) => k in same)
  if (stale.length) out.setup = { ...obj(company.setup), same: Object.fromEntries(Object.entries(same).filter(([k]) => !stale.includes(k))) }
  const names = new Map(next.bots.flatMap((b): [string, string][] => (before(b.id) && before(b.id)!.n !== b.n ? [[before(b.id)!.n.toLowerCase(), b.n]] : [])))
  if (names.size)
    out.seats = list<Json>(company.seats).map((s) => {
      const to = obj(s?.holder).kind === "bot" ? names.get(String(s.holder.name).toLowerCase()) : undefined
      return to ? { ...s, holder: { ...s.holder, name: to } } : s
    })
  return out
}

export function withoutTeam(company: Json, id: string): Json {
  const without = (all: unknown) => Object.fromEntries(Object.entries(obj(all)).filter(([k]) => k !== id && !k.startsWith(`${id}/`)))
  const setup = obj(company.setup)
  return {
    ...company,
    own: list<Json>(company.own).filter((t) => t?.id !== id),
    crew: without(company.crew),
    rules: without(company.rules),
    over: without(company.over),
    setup: { ...setup, off: list<string>(setup.off).filter((k) => k !== id && !k.startsWith(`${id}/`)), same: without(setup.same) },
  }
}

/** Other bots send work by name. These names mean something else to message_agent, so it can't find a bot by them. */
const unreachable = (name: string) =>
  name.includes("/") || ["list", "?", "*", "roster", "teammates"].includes(name.trim().toLowerCase())
    ? wrap(`Other bots can't send work to a bot called "${name}" by its name. A name without "/" that is not a command word works.`)
    : []

/** Writes a changed team to the bots that were made for it. A bot of yours that took a place is left alone. */
async function tellBots(deps: Deps, company: Json, ids: readonly string[]): Promise<string | undefined> {
  const todo = ids.flatMap((id) => {
    const t = teamsIn(company).find((x) => x.id === id)
    if (!t?.own) return []
    const crew = crewOf(company)[id] ?? {}
    const { off } = draftOf(company)
    const nameOf = nameOfIn(company)
    const here = placesOf(t, nameOf).filter((p) => p.lead || crew[p.key] || !off.has(placeKey(id, p.key)))
    return here.filter((p) => crew[p.key] && !t.own!.bots.some((b) => b.id === p.key && b.use)).map((p) => ({ p, team: id, bot: crew[p.key], r: recordOf(t, p.key, nameOf, here) }))
  })
  if (!todo.length) return undefined
  const again = `Send it again: ${cmd(`edit-team ${ids[0]}`)}`
  let bots: Bot[]
  try {
    bots = await deps.bots.list()
  } catch {
    return `The team is saved, but its bots don’t have the change yet. ${again}`
  }
  const bad: string[] = []
  let first: unknown
  for (const x of todo) {
    const bot = bots.find((b) => b.id === x.bot)
    if (!bot || !madeFor(bot, x.team, x.p.key)) continue
    const body = botUpdate(bot, x.p, x.r)
    if (!body) continue
    try {
      await deps.bots.update(bot.id, body)
    } catch (e) {
      first ??= e
      bad.push(x.p.name)
    }
  }
  return bad.length ? `The team is saved, but these bots don’t have the change yet: ${bad.join(", ")}. ${plainError(first)} ${again}` : undefined
}

const warned = (out: Output, warning: string | undefined): Output =>
  warning ? { ...out, lines: [...out.lines, ...wrap(warning)], json: { ...out.json, botsTold: false, warning } } : out

/** What is wrong with a team, in words that name the bot. */
function troubleIn(t: OwnTeam, own: readonly OwnTeam[]): string[] {
  const name = (at: string) => t.bots.find((b) => b.id === at)?.n
  return [...tooLong(t), ...wrongIn(tidy(t), own).map((w) => (w.at === "team" ? w.why : `${name(w.at) || "A bot"}: ${w.why}`))]
}

async function saveTeam(deps: Deps, kept: Kept, draft: OwnTeam, done: string): Promise<Output> {
  const trouble = troubleIn(draft, readOwn(kept.company.own))
  if (trouble.length) return fail(trouble.join(" "))
  const next = tidy(draft)
  const company = withTeam(kept.company, next)
  const t = teamsIn(company).find((x) => x.id === next.id)!
  if (!fits(company, [planTeam(company, t)])) return fail(TOO_BIG)
  const out = await commit(deps, { ...kept, company }, done, { team: rowOf(company, t) })
  if (!out.ok || out.json.saved === false) return out
  const missing = rowOf(company, t).bots.filter((b) => b.state === "to be made")
  const lines = [
    ...out.lines,
    ...(missing.length
      ? wrap(`Still to be made: ${missing.map((b) => b.name).join(", ")}. Nothing is made until you say so: ${cmd(company.made ? `create ${next.id}` : "create")}`)
      : []),
  ]
  return warned({ ...out, lines }, await tellBots(deps, company, [next.id]))
}

/** The place a bot of yours has already, in words. */
function placeTaken(company: Json, bot: string, but?: string): string | undefined {
  const all = teamsIn(company)
  const at = [
    ...Object.entries(crewOf(company)).flatMap(([t, c]) => Object.entries(c).filter(([, id]) => id === bot).map(([k]) => placeKey(t, k))),
    ...all.flatMap((t) => (t.own?.bots ?? []).filter((b) => b.use === bot).map((b) => placeKey(t.id, b.id))),
    ...Object.entries(draftOf(company).same).filter(([, id]) => id === bot).map(([k]) => k),
  ].find((k) => k !== but)
  if (!at) return undefined
  const t = all.find((x) => x.id === at.split("/")[0])
  return t ? teamName(t, nameOfIn(company)) : at.split("/")[0]
}

/** A bot of the account by id, name or @handle, when it is free to take a place. */
async function botToUse(deps: Deps, company: Json, key: string, but?: string): Promise<{ id?: string; name?: string; why?: string }> {
  let bots: Bot[]
  try {
    bots = await deps.bots.list()
  } catch {
    return { why: NOT_LISTED }
  }
  const k = key.trim().replace(/^@/, "").toLowerCase()
  const byId = bots.filter((b) => b.id.toLowerCase() === k)
  const found = byId.length ? byId : bots.filter((b) => [b.name, ...b.aka].some((n) => n.toLowerCase() === k))
  const here = found.filter(reachable)
  if (!found.length) return { why: `There is no bot "${key}" in your account.` }
  if (!here.length) return { why: `${found[0].name} is only on this device, so other bots can't reach it. It can't take a place.` }
  if (here.length > 1) return { why: `More than one bot is called "${key}". Use its id: ${here.map((b) => b.id).join(", ")}.` }
  const taken = placeTaken(company, here[0].id, but)
  if (taken) return { why: `${here[0].name} already has a place in ${taken}. Pick another one.` }
  return { id: here[0].id, name: here[0].name }
}

const CAST = ["pip", "bloom", "dia", "drip", "cubo", "twinkle"].map((x) => `originals/${x}`)

/** Undefined leaves a field alone. Empty text or an empty list clears it. */
export interface BotInput {
  name?: string
  job?: string
  first?: string
  ask?: string[]
  owns?: string[]
  splits?: boolean
  art?: string
  use?: string
  lead?: boolean
}
async function changed(deps: Deps, company: Json, teamId: string, was: OwnBot, to: BotInput): Promise<{ bot: OwnBot; why?: undefined } | { bot?: undefined; why: string }> {
  const bot: OwnBot = {
    ...was,
    ...(to.name === undefined ? {} : { n: to.name }),
    ...(to.job === undefined ? {} : { job: to.job }),
    ...(to.first === undefined ? {} : { first: to.first }),
    ...(to.ask === undefined ? {} : { ask: to.ask }),
    ...(to.owns === undefined ? {} : { owns: to.owns }),
    ...(to.splits === undefined ? {} : { splits: to.splits }),
  }
  if (to.art !== undefined) {
    if (!pictureOf(to.art)) return { why: `There is no picture "${to.art}". Pictures are named pack/character, like ${PLAIN_ART}. See them in the app's bot settings.` }
    bot.art = to.art
  }
  if (to.use !== undefined) {
    if (!to.use.trim()) delete bot.use
    else {
      const got = await botToUse(deps, company, to.use, placeKey(teamId, was.id))
      if (!got.id) return { why: got.why! }
      bot.use = got.id
    }
  }
  return { bot }
}

/** `Name: what it does`. */
export function readBotOption(text: string): { n: string; job: string } | undefined {
  const at = text.indexOf(":")
  return at < 1 ? undefined : { n: text.slice(0, at).trim(), job: text.slice(at + 1).trim() }
}

export interface TeamInput {
  name?: string
  line?: string
  goal?: string
  /** A bot of the team by name or id; empty means nobody leads. */
  lead?: string
}
/** Points `lead` at one of the team's bots. */
function led(t: OwnTeam, lead: string | undefined): { t: OwnTeam; why?: undefined } | { t?: undefined; why: string } {
  if (lead === undefined) return { t }
  const { lead: _was, ...rest } = t
  if (!lead.trim()) return { t: rest }
  const bot = ownBot(t, lead)
  return bot ? { t: { ...rest, lead: bot.id } } : { why: `${t.name} has no bot "${lead}".` }
}

export const addTeam = (deps: Deps, input: TeamInput & { name: string; bots: string[] }): Promise<Output> =>
  online(deps, async (kept) => {
    const read = input.bots.map((b) => ({ said: b, got: readBotOption(b) }))
    const bad = read.find((x) => !x.got)
    if (bad) return fail(`"${bad.said}" has no job. Write each bot as "Name: what it does".`)
    const { t, why } = led(
      {
        id: newId("own"),
        name: input.name,
        line: input.line,
        goal: input.goal,
        bots: read.map((x, i) => ({ id: newId("b"), art: CAST[i % CAST.length], ...x.got! })),
      },
      input.lead,
    )
    if (!t) return fail(why)
    const out = await saveTeam(deps, kept, t, `Added ${safe(t.name)}${kept.company.made ? "" : " to the plan"}.`)
    return { ...out, lines: [...out.lines, ...t.bots.flatMap((b) => unreachable(b.n))] }
  })

export const editTeam = (deps: Deps, key: string, input: TeamInput): Promise<Output> =>
  online(deps, async (kept) => {
    const was = ownTeam(kept.company, key)
    if (!was.t) return fail(was.why)
    const { t, why } = led(
      {
        ...was.t,
        ...(input.name === undefined ? {} : { name: input.name }),
        ...(input.line === undefined ? {} : { line: input.line }),
        ...(input.goal === undefined ? {} : { goal: input.goal }),
      },
      input.lead,
    )
    return t ? saveTeam(deps, kept, t, `Saved ${safe(t.name)}.`) : fail(why)
  })

export const addBot = (deps: Deps, teamKey: string, input: BotInput & { name: string; job: string }): Promise<Output> =>
  online(deps, async (kept) => {
    const { t, why } = ownTeam(kept.company, teamKey)
    if (!t) return fail(why)
    const id = newId("b")
    const got = await changed(deps, kept.company, t.id, { id, n: "", job: "", art: CAST[t.bots.length % CAST.length] }, input)
    if (!got.bot) return fail(got.why)
    const out = await saveTeam(deps, kept, { ...t, bots: [...t.bots, got.bot], ...(input.lead ? { lead: id } : {}) }, `Added ${safe(input.name)} to ${t.name}.`)
    return { ...out, lines: [...out.lines, ...unreachable(input.name)] }
  })

export const editBot = (deps: Deps, teamKey: string, botKey: string, input: BotInput): Promise<Output> =>
  online(deps, async (kept) => {
    const { t, why } = ownTeam(kept.company, teamKey)
    if (!t) return fail(why)
    const was = ownBot(t, botKey)
    if (!was) return fail(`${t.name} has no bot "${botKey}".`)
    const got = await changed(deps, kept.company, t.id, was, input)
    if (!got.bot) return fail(got.why)
    const { lead, ...rest } = t
    const leads = input.lead === undefined ? lead : input.lead ? was.id : lead === was.id ? undefined : lead
    const out = await saveTeam(deps, kept, { ...rest, bots: t.bots.map((b) => (b.id === was.id ? got.bot! : b)), ...(leads ? { lead: leads } : {}) }, `Saved ${safe(got.bot.n)}.`)
    return { ...out, lines: [...out.lines, ...(input.name ? unreachable(input.name) : [])] }
  })

const ask = (lines: string[], next: string, how: string, json: Json): Asked => ({
  ok: true,
  lines: [...lines, "", "Nothing was changed. To do it:", `  ${how}`],
  json: { ok: true, done: false, confirm: next, ...json },
  next,
})

export const removeBot = (deps: Deps, teamKey: string, botKey: string, yes?: string): Promise<Asked> =>
  online(deps, async (kept) => {
    const { t, why } = ownTeam(kept.company, teamKey)
    if (!t) return fail(why)
    const bot = ownBot(t, botKey)
    if (!bot) return fail(`${t.name} has no bot "${botKey}".`)
    if (t.bots.length === 1) return fail(`${bot.n} is the only bot in ${t.name}. Remove the team: ${cmd(`remove-team ${t.id}`)}`)
    const made = !!crewOf(kept.company)[t.id]?.[bot.id]
    const stays = made ? ` The bot stays in your account.` : ""
    const lead = t.lead === bot.id ? " Nobody leads the team after that." : ""
    if (!yes) return ask(wrap(`${bot.n} leaves ${t.name}.${stays}${lead}`), "yes", cmd(`remove-bot ${t.id} ${bot.id} --yes`), { team: t.id, bot: bot.id })
    return saveTeam(deps, kept, { ...t, bots: t.bots.filter((b) => b !== bot) }, `Removed ${bot.n} from ${t.name}.${stays}`)
  })

export const removeTeam = (deps: Deps, key: string, yes?: string): Promise<Asked> =>
  online(deps, async (kept) => {
    const { t, why } = ownTeam(kept.company, key)
    if (!t) return fail(why)
    const made = Object.keys(crewOf(kept.company)[t.id] ?? {}).length
    const stays = made ? ` ${many(made, "bot")} of it ${made === 1 ? "stays" : "stay"} in your account.` : ""
    if (!yes) return ask(wrap(`${t.name} leaves your company, with ${many(t.bots.length, "place")}.${stays} Its rules go too.`), "yes", cmd(`remove-team ${t.id} --yes`), { team: t.id })
    return commit(deps, { ...kept, company: withoutTeam(kept.company, t.id) }, `Removed ${t.name}.${stays}`, { team: t.id })
  })

/** Turns a team, or one bot of it, on or off. Built-in teams too. */
export const turn = (deps: Deps, teamKey: string, botKey: string | undefined, on: boolean): Promise<Output> =>
  online(deps, async (kept) => {
    const { company } = kept
    const { t, why } = anyTeam(company, teamKey)
    if (!t) return fail(why)
    const name = teamName(t, nameOfIn(company))
    if (botKey) {
      const place = placeIn(statesOf(company, t), botKey)
      if (!place) return fail(`${name} has no bot "${botKey}".`)
      if (place.lead) return fail(`${place.name} leads ${name}, so it can't be turned off. Turn off the team, or give it another lead.`)
      const off = new Set(draftOf(company).off)
      if (on) off.delete(placeKey(t.id, place.key))
      else off.add(placeKey(t.id, place.key))
      const next = { ...company, setup: { ...obj(company.setup), off: [...off] } }
      return commit(deps, { ...kept, company: next }, `${place.name} is ${on ? "on" : "off"} in ${name}.`, { team: t.id, bot: place.key, on })
    }
    const joined = new Set(list<string>(company.joined))
    if (on) joined.add(t.id)
    else joined.delete(t.id)
    const real = !!company.made || list(company.joined).length > 0
    const next = { ...company, setup: turnTeam(obj(company.setup), t.id, on), ...(real && !t.own ? { joined: [...joined] } : {}) }
    const made = Object.keys(crewOf(company)[t.id] ?? {}).length
    const then = on
      ? made ? "" : ` Its bots are still to be made: ${cmd(real ? `create ${t.id}` : "create")}`
      : made ? " Its bots stay in your account." : ""
    return commit(deps, { ...kept, company: next }, `${name} is ${on ? "in" : "not in"} your ${real ? "company" : "plan"}${on ? "" : " any more"}.${then}`, { team: t.id, on })
  })

/** The answer to a name the account already has: use that bot, make a new one, or forget the answer. */
export const choose = (deps: Deps, teamKey: string, botKey: string, answer: { use?: string; fresh?: boolean }): Promise<Output> =>
  online(deps, async (kept) => {
    const { company } = kept
    const { t, why } = anyTeam(company, teamKey)
    if (!t) return fail(why)
    const place = placeIn(statesOf(company, t), botKey)
    if (!place) return fail(`${teamName(t, nameOfIn(company))} has no bot "${botKey}".`)
    const key = placeKey(t.id, place.key)
    const { [key]: _was, ...same } = draftOf(company).same
    let done = `Forgot what you chose for ${place.name}.`
    if (answer.use) {
      const got = await botToUse(deps, company, answer.use, key)
      if (!got.id) return fail(got.why!)
      same[key] = got.id
      done = `${place.name}'s place goes to your bot ${got.name}, as it is.`
    } else if (answer.fresh) {
      same[key] = "new"
      done = `A new bot is made for ${place.name}.`
    }
    const next = { ...company, setup: { ...obj(company.setup), same } }
    return commit(deps, { ...kept, company: next }, `${done} It happens when you run: ${cmd(company.made ? `create ${t.id}` : "create")}`, { team: t.id, bot: place.key, answer: same[key] ?? null })
  })

/** Puts the job of a place in the instructions of the bot of yours that has it. Only the Office part of them changes. */
export const addJob = (deps: Deps, teamKey: string, botKey: string): Promise<Output> =>
  online(deps, async ({ company }) => {
    const { t, why } = anyTeam(company, teamKey)
    if (!t) return fail(why)
    const name = teamName(t, nameOfIn(company))
    const place = placeIn(statesOf(company, t), botKey)
    if (!place) return fail(`${name} has no bot "${botKey}".`)
    const id = crewOf(company)[t.id]?.[place.key]
    if (!id) return fail(`${place.name} is still to be made. Make it: ${cmd(`create ${t.id}`)}`)
    let bots: Bot[]
    try {
      bots = await deps.bots.list()
    } catch {
      return fail(NOT_LISTED)
    }
    const bot = bots.find((b) => b.id === id)
    if (!bot) return fail(`${place.name}'s bot is not in your account any more. Make it again: ${cmd(`create ${t.id}`)}`)
    const { places } = planTeam(company, t)
    const r = recordOf(t, place.key, nameOfIn(company), places.some((p) => p.key === place.key) ? places : undefined)
    const json = { ok: true, team: t.id, bot: bot.id }
    if (BLOCK.exec(bot.systemPrompt)?.[0] === r.systemPrompt) return { ok: true, lines: wrap(`${bot.name} has this job in its instructions already.`), json: { ...json, changed: false } }
    try {
      await deps.bots.update(bot.id, { system_prompt: withJob(bot.systemPrompt, r.systemPrompt), owns: [...new Set([...bot.owns, ...r.owns])] })
    } catch (e) {
      return fail(`${bot.name} was not changed. ${plainError(e)}`)
    }
    return { ok: true, lines: wrap(`Added its job in ${name} to ${bot.name}'s instructions. The rest of them stays as it was.`), json: { ...json, changed: true } }
  })

// ── making the bots ───────────────────────────────────────────────────────

/**
 * Every team and bot by name, and what each one is. `rows` is missing when the account's bots could not be listed.
 * `answers` adds the commands that answer an open one; they work only on teams that are saved.
 */
function listing(plan: readonly BuildTeam[], rows: readonly Filled[] | undefined, answers = true): { lines: string[]; json: Json } {
  const n = rows && countOf(rows)
  const all = plan.reduce((sum, t) => sum + t.places.length, 0)
  const counts = n ? ` ${n.fresh} new, ${n.reused} you already have${n.open ? `, ${n.open} to choose` : ""}.` : ""
  const rowOfPlace = (team: string, key: string) => rows?.find((r) => r.team === team && r.key === key)
  return {
    lines: [
      `${many(plan.length, "team")}, ${many(all, "bot")}.${counts}`,
      ...plan.flatMap((t) => [
        "",
        ...wrap(`${t.name}, ${many(t.places.length, "bot")}`),
        ...t.places.flatMap((p) => {
          const r = rowOfPlace(t.id, p.key)
          return [
            ...wrap(`${p.name}${p.lead ? ", leads" : ""}${r ? `. ${FILL[r.fill](r)}` : ""}`, "  "),
            ...(answers && r?.fill === "clash" && !r.twin?.busy ? [`    Use it: ${cmd(`choose ${t.id} ${JSON.stringify(p.key)} --use ${r.twin!.id}`)}`] : []),
            ...(answers && (r?.fill === "clash" || r?.fill === "gone") ? [`    Make a new one: ${cmd(`choose ${t.id} ${JSON.stringify(p.key)} --new`)}`] : []),
          ]
        }),
      ]),
    ],
    json: {
      counts: n ?? { all },
      teams: plan.map((t) => ({
        id: t.id,
        name: t.name,
        bots: t.places.map((p) => {
          const r = rowOfPlace(t.id, p.key)
          return { key: p.key, name: p.name, lead: !!p.lead, fill: r?.fill ?? null, botId: r?.bot?.id ?? null, twin: r?.twin?.id ?? null }
        }),
      })),
    },
  }
}

/** The record as Create leaves it before any bot is made: the web's `create`. */
function started(company: Json, plan: readonly BuildTeam[]): Json {
  const d = draftOf(company)
  const name = d.name || safe(company.name) || "Your company"
  // A company made without Set up's answers keeps its kind and brain: the default business is nobody's choice.
  const setup = obj(company.setup)
  const chosen = !company.made || !!setup.biz || !!setup.onto
  const out: Json = { ...company, name, kind: chosen ? d.biz.n : company.kind, made: true, joined: plan.map((t) => t.id).filter((id) => STOCK.some((t) => t.id === id)) }
  const [home] = Object.keys(obj(company.brains))
  if (home && chosen) {
    const b = obj(company.brains[home])
    const links = list<string[]>(b.s)
    // What the person already taught it stays; new types and relationships are added.
    out.brains = {
      ...company.brains,
      [home]: {
        ...b,
        name,
        kinds: { ...Object.fromEntries(d.types.map((t) => [t.name, { p: t.fields?.length ? t.fields : ["Name"], must: null }])), ...obj(b.kinds) },
        s: [...links, ...d.links.filter((l) => !links.some((x) => x.join() === l.join()))],
        ...(b.home ? { n: { ...obj(b.n), [b.home]: [name, "Company", "all", list(list(obj(b.n)[b.home])[3])] } } : {}),
      },
    }
  }
  if (d.decide) out.seats = list<Json>(company.seats).map((s) => (obj(s?.holder).kind === "bot" && !s.yes ? { ...s, yes: d.decide } : s))
  return out
}

type Made = { team: string; key: string; id: string }
const hasPlace = (company: Json, m: { team: string; key: string }) =>
  STOCK.some((t) => t.id === m.team) || readOwn(company.own).some((t) => t.id === m.team && t.bots.some((b) => b.id === m.key))

/** The record with these bots in their places. A seat that was waiting for one of them gets the real bot. */
export function withBots(company: Json, made: readonly Made[]): Json {
  const crew: Crew = { ...crewOf(company) }
  for (const m of made) if (hasPlace(company, m)) crew[m.team] = { ...crew[m.team], [m.key]: m.id }
  const nameOf = nameOfIn(company)
  const all = teamsIn(company)
  const named = Object.entries(crew).flatMap(([id, roles]) => {
    const t = all.find((x) => x.id === id)
    const places = t ? placesOf(t, nameOf) : []
    return Object.entries(roles).map(([key, bot]) => ({ bot, name: places.find((p) => p.key === key)?.name ?? nameOf(`bot:${id}/${key}`, key) }))
  })
  return {
    ...company,
    crew,
    seats: list<Json>(company.seats).map((s) => {
      const h = obj(s?.holder)
      if (h.kind !== "bot" || h.botId) return s
      const found = [...new Set(named.filter((x) => sameName(x.name, String(h.name))).map((x) => x.bot))]
      return found.length === 1 && made.some((m) => m.id === found[0]) ? { ...s, holder: { ...h, botId: found[0] } } : s
    }),
  }
}

/**
 * Makes the bots of the whole company, or of one team. The first run only shows the list and answers with a code
 * for exactly that list; the bots are made when it comes back as `confirm`. A list that changed has another code.
 */
export const create = (deps: Deps, teamKey?: string, confirm?: string): Promise<Asked> =>
  online(deps, async (kept) => {
    const { company } = kept
    const d = draftOf(company)
    const nameOf = nameOfIn(company)
    let plan: BuildTeam[]
    let leaves: string[] = []
    if (teamKey) {
      const { t, why } = anyTeam(company, teamKey)
      if (!t) return fail(why)
      if (!company.made) return fail(`Your company is not made yet. Make it first: ${cmd("create")}`)
      if (!isIn(company, t)) return fail(`${teamName(t, nameOf)} is not in your company. Add it first: ${cmd(`turn-on ${t.id}`)}`)
      plan = [planTeam(company, t)]
    } else {
      plan = buildOf(teamChoices(d, readOwn(company.own)).filter((c) => c.on).map((c) => c.t), d, nameOf, crewOf(company))
      if (company.made) leaves = teamsIn(company).filter((t) => isIn(company, t) && !plan.some((p) => p.id === t.id)).map((t) => teamName(t, nameOf))
    }
    let bots: Bot[]
    try {
      bots = await deps.bots.list()
    } catch {
      return fail(`${NOT_LISTED} Nothing was made, because a bot you have could be made twice.`)
    }
    const first = teamKey ? company : started(company, plan)
    const rows = rowsOf(company, plan, bots)
    const n = countOf(rows)
    const list1 = listing(plan, rows)
    const lost = teamKey ? [] : Object.values(d.have).filter((f) => !f.found && !f.app && !list<Json>(company.docs).some((x) => x?.n === f.from)).map((f) => f.from)
    const lines = [
      ...wrap(`Account: ${deps.who}, workspace: ${deps.org}`),
      ...list1.lines,
      "",
      ...(leaves.length ? wrap(`${leaves.join(", ")} ${leaves.length === 1 ? "leaves" : "leave"} your company. The bots stay in your account.`) : []),
      ...(teamKey ? [] : wrap(`Your company is saved as ${first.name}, ${first.kind}. Its brain gets the types and relationships from Set up that it does not have yet.`)),
      ...(lost.length ? wrap(`Not read yet, add again in the app: ${lost.join(", ")}.`) : []),
      ...wrap(n.fresh ? LIMITS : "All of these bots are there already. Nothing new is made."),
    ]
    const json = { ...list1.json, leaves, account: deps.who, org: deps.org }
    const stop = (why: string): Output => ({ ok: false, lines: [...lines, "", ...wrap(why)], json: { ok: false, error: why, made: [], ...json } })
    if (n.open) return stop(n.open === 1 ? "Choose what to do with one bot first." : `Choose what to do with ${n.open} bots first.`)
    if (!fits(first, plan)) return stop(NO_ROOM)
    const code = createHash("sha256")
      .update(JSON.stringify([deps.who, deps.org, leaves, rows.map((r) => [r.team, r.key, r.name, r.fill, r.bot?.id ?? ""])]))
      .digest("hex")
      .slice(0, 8)
    if (confirm !== code) {
      const how = cmd(`create${teamKey ? ` ${plan[0].id}` : ""} --confirm ${code}`)
      const asked = ask(confirm ? [...lines, "", "The list is not the one you confirmed. Look at it again."] : lines, code, how, { made: [], ...json })
      return confirm ? { ...asked, ok: false, json: { ...asked.json, ok: false } } : asked
    }

    // Bots that are there already get their place in the same save that starts the company.
    const made: Made[] = rows.flatMap((r) => (r.bot ? [{ team: r.team, key: r.key, id: r.bot.id }] : []))
    const begun = await save(deps, { ...kept, company: withBots(first, made) })
    if (!begun.ok) return fail(`${begun.note} No bot was made.${begun.note === CHANGED ? " Look at the list again." : ""}`)
    let now = begun.kept
    let unsaved: string | undefined
    const put = async () => {
      // Another device may save in between: the places go into its newer record, and nothing of it is lost.
      for (let i = 0; i < 4; i++) {
        const got = await save(deps, { ...now, company: withBots(now.company, made) })
        now = got.kept
        unsaved = got.ok ? undefined : got.note
        if (got.note !== CHANGED) return
      }
    }
    const taken = bots.flatMap((b) => [b.name, ...b.aka])
    const missing: string[] = []
    const fresh: Json[] = []
    let why: unknown
    for (const r of rows.filter((x) => x.fill === "new")) {
      if (!hasPlace(now.company, r)) {
        missing.push(r.name)
        why ??= new Error("Its team was changed on another device.")
        continue
      }
      const t = teamsIn(company).find((x) => x.id === r.team)!
      const rules = list<string>(obj(company.rules)[t.id] ?? t.rules)
      const body = newBotBody(t.id, r, recordOf(t, r.key, nameOf, plan.find((p) => p.id === t.id)!.places), rulesText(rules), taken)
      deps.say(`Making ${r.name}, ${teamName(t, nameOf)}`)
      let id: string
      try {
        id = await deps.bots.create(body)
      } catch (e) {
        missing.push(r.name)
        why ??= e
        continue
      }
      taken.push(body.name, body.bot_profile.handle, r.name)
      made.push({ team: r.team, key: r.key, id })
      fresh.push({ id, name: r.name, team: r.team, key: r.key })
      await put()
    }
    const again = `Run ${cmd(`create${teamKey ? ` ${plan[0].id}` : ""}`)} again: it makes only what is missing.`
    const done = fresh.length ? `Made ${many(fresh.length, "bot")}: ${fresh.map((b) => b.name).join(", ")}.` : "No new bot was made."
    const trouble = [
      missing.length ? `Still missing: ${missing.join(", ")}. ${plainError(why)} ${again}` : "",
      unsaved ? `Your company does not have every new bot yet. ${unsaved} ${again}` : "",
    ].filter(Boolean)
    return {
      ok: !trouble.length,
      lines: [...wrap(done), ...trouble.flatMap((x) => wrap(x)), ...(trouble.length ? [] : ["Nothing starts until you give it work."])],
      json: { ok: !trouble.length, done: true, made: fresh, missing, ...(trouble.length ? { error: trouble.join(" ") } : {}), account: deps.who, org: deps.org },
    }
  })

// ── files ─────────────────────────────────────────────────────────────────

const FILE = "allternit.office.teams"
const BACKUP = "allternit.office.backup"

export const exportTeams = (deps: Deps, key?: string): Promise<Output> =>
  withCompany(deps, ({ company }) => {
    let own = readOwn(company.own)
    if (key) {
      const { t, why } = ownTeam(company, key)
      if (!t) return fail(why)
      own = [t]
    }
    if (!own.length) return fail(`You have no teams of your own yet. Add one: ${cmd('add-team <name> --bot "Name: what it does"')}`)
    return {
      ok: true,
      lines: wrap(`${many(own.length, "team")}, ${many(own.reduce((n, t) => n + t.bots.length, 0), "bot")}.`),
      json: { kind: FILE, version: 1, teams: own },
    }
  })

const KNOWN_TEAM = ["id", "name", "line", "goal", "lead", "bots"]
const KNOWN_BOT = ["id", "n", "art", "job", "first", "ask", "owns", "splits", "use"]
/** Fields another app saved on it, which the file may not know. */
const others = (was: Json | undefined, known: string[]) => Object.fromEntries(Object.entries(was ?? {}).filter(([k]) => !known.includes(k)))

/** One team of a file, with the ids it has here. A team or bot without an id is matched by name. */
function fromFile(raw: Json, own: readonly OwnTeam[], usedIds: Set<string>): { t: OwnTeam; was?: OwnTeam; notes: string[] } {
  const name = String(raw.name ?? "")
  const was = own.find((t) => t.id === raw.id) ?? own.find((t) => sameName(t.name, name))
  const elsewhere = new Set(own.filter((t) => t !== was).flatMap((t) => t.bots.map((b) => b.id)))
  const notes: string[] = []
  const fresh = (id: unknown, kind: RegExp) => typeof id === "string" && kind.test(id) && !usedIds.has(id) && !elsewhere.has(id)
  const id = was?.id ?? (fresh(raw.id, /^own-[a-z0-9]{6}$/) ? raw.id : newId("own"))
  usedIds.add(id)
  const moved = new Map<string, string>()
  const bots = list<Json>(raw.bots).map(obj).map((b, i): OwnBot => {
    const twin = was?.bots.find((x) => x.id === b.id) ?? was?.bots.find((x) => sameName(x.n, String(b.n ?? "")))
    const bid = twin && !usedIds.has(twin.id) ? twin.id : fresh(b.id, /^b-[a-z0-9]{6}$/) ? b.id : newId("b")
    usedIds.add(bid)
    if (typeof b.id === "string") moved.set(b.id, bid)
    const art = typeof b.art === "string" ? b.art : (twin?.art ?? CAST[i % CAST.length])
    if (!pictureOf(art)) notes.push(`${safe(b.n) || "A bot"} gets the plain picture, because "${safe(art).slice(0, 60)}" is not one of the app's.`)
    return { ...others(twin as Json, KNOWN_BOT), ...b, id: bid, n: String(b.n ?? ""), job: String(b.job ?? ""), art: pictureOf(art) ? art : PLAIN_ART, splits: b.splits === true, use: typeof b.use === "string" ? b.use : undefined }
  })
  const lead = typeof raw.lead === "string" && raw.lead ? (moved.get(raw.lead) ?? bots.find((b) => sameName(b.n, raw.lead))?.id) : undefined
  if (raw.lead && !lead) notes.push(`Nobody leads ${name}, because its lead "${safe(raw.lead).slice(0, 60)}" is not one of its bots.`)
  const { lead: _lead, ...rest } = raw
  return { t: { ...others(was as Json, KNOWN_TEAM), ...rest, id, name, ...(lead ? { lead } : {}), bots }, was, notes }
}

/** Puts teams from a file in the draft. It never makes a bot. Without `apply` it only says what would happen. */
export const importTeams = (deps: Deps, file: unknown, options: { apply?: boolean; replace?: boolean; again?: string } = {}): Promise<Output> =>
  online(deps, async (kept) => {
    const raw = Array.isArray(file) ? file : (obj(file).teams ?? obj(file).own)
    if (!Array.isArray(raw) || !raw.length || !raw.every((t) => t && typeof t === "object" && Array.isArray(t.bots)))
      return fail(`This file has no teams in it. It needs { "teams": [ { "name": "…", "bots": [ { "n": "…", "job": "…" } ] } ] }. An example: ${cmd("export")}`)
    let { company } = kept
    const usedIds = new Set<string>()
    const done = new Set<string>()
    const got = raw.map((r) => {
      const own = readOwn(company.own)
      const x = fromFile(r, own, usedIds)
      const twice = x.was && done.has(x.was.id) ? ["It is in the file twice."] : []
      done.add(x.t.id)
      const trouble = [...twice, ...troubleIn(x.t, own)].map((why) => `${safe(x.t.name) || "A team without a name"}. ${why}`)
      const t = tidy(x.t)
      const how = !x.was ? "new" : JSON.stringify(sorted(x.was)) === JSON.stringify(sorted(t)) ? "same" : "changed"
      // The rest of the file is checked next to this team as well.
      if (!trouble.length) company = withTeam(company, t)
      return { ...x, t, how, trouble }
    })
    const trouble = got.flatMap((x) => x.trouble)
    if (trouble.length) return fail(`Nothing was saved. ${trouble.join(" ")}`, { problems: trouble })
    const plan = got.map((x) => planTeam(company, teamsIn(company).find((t) => t.id === x.t.id)!))
    let rows: Filled[] | undefined
    try {
      rows = rowsOf(company, plan, await deps.bots.list())
    } catch {
      rows = undefined
    }
    // A file from another account can name a bot that is not in this one. Its place stays empty.
    const gone = rows?.filter((r) => r.fill === "gone") ?? []
    if (gone.length)
      company = {
        ...company,
        crew: Object.fromEntries(Object.entries(crewOf(company)).map(([id, c]) => [id, Object.fromEntries(Object.entries(c).filter(([key]) => !gone.some((r) => r.team === id && r.key === key)))])),
      }
    const clash = got.filter((x) => x.how === "changed" && !options.replace)
    const seen = listing(plan, rows, !!options.apply && !clash.length)
    const open = rows ? countOf(rows).open : 0
    const HOW = { new: "New team", same: "You have this team already, the same", changed: options.replace ? "Replaces the team you have" : "To choose. You have this team already, and yours is different" }
    const lines = [
      ...wrap(`Account: ${deps.who}, workspace: ${deps.org}`),
      ...got.flatMap((x) => wrap(`${x.t.name}. ${HOW[x.how as keyof typeof HOW]}`)),
      "",
      ...seen.lines,
      "",
      ...got.filter((x) => x.how === "changed").flatMap((x) => {
        const gone = x.was!.bots.filter((b) => !x.t.bots.some((y) => y.id === b.id)).map((b) => b.n)
        return [
          ...(gone.length ? wrap(`Not in the file's ${x.t.name}: ${gone.join(", ")}. They leave the team. Bots that are made stay in your account.`) : []),
          ...(Object.keys(crewOf(company)[x.t.id] ?? {}).length ? wrap(`Bots already made for ${x.t.name} get the new text.`) : []),
        ]
      }),
      ...got.flatMap((x) => x.notes.flatMap((note) => wrap(note))),
      ...got.flatMap((x) => x.t.bots.flatMap((b) => unreachable(b.n))),
      ...(rows ? [] : wrap("Your bots could not be listed, so names you already have were not checked.")),
    ]
    const json = { ...seen.json, account: deps.who, org: deps.org, found: got.map((x) => ({ id: x.t.id, name: x.t.name, is: x.how === "changed" && !options.replace ? "clash" : x.how })) }
    const stop = (why: string): Output => ({ ok: false, lines: [...lines, ...wrap(why)], json: { ok: false, saved: false, error: why, ...json } })
    if (!fits(company, plan)) return stop(TOO_BIG)
    if (clash.length && options.apply) return stop(`Nothing was saved. Add --replace to put the file's ${clash.map((x) => x.t.name).join(", ")} in the place of yours, or change the name in the file.`)
    if (got.every((x) => x.how === "same")) return { ok: true, lines: [...lines, "Nothing to save."], json: { ok: true, saved: false, ...json } }
    if (!options.apply)
      return {
        ok: true,
        lines: [...lines, ...(open ? wrap("What is still to choose does not stop saving. You choose before any bot is made.") : []), "Nothing was saved. To save these teams as a draft:", `  ${options.again ?? cmd("import <file>")} --apply${got.some((x) => x.how === "changed") ? " --replace" : ""}`],
        json: { ok: true, saved: false, dryRun: true, ...json },
      }
    let copy: string
    try {
      copy = await deps.backup({ kind: BACKUP, version: 1, account: deps.who, org: deps.org, rev: kept.rev, at: new Date(deps.now()).toISOString(), company: kept.company })
    } catch {
      return stop("Nothing was saved, because the company you have now could not be backed up on this computer.")
    }
    const out = await commit(deps, { ...kept, company }, `Saved ${many(got.length, "team")} as a draft. No bot was made. See what gets made: ${cmd("create")}`, { ...json, backup: copy })
    const back = ["Your company as it was before is kept here. To put it back:", `  ${cmd(`restore ${JSON.stringify(copy)}`)}`]
    if (!out.ok || out.json.saved === false) return { ...out, lines: [...out.lines, ...back] }
    return warned({ ...out, lines: [...lines, ...out.lines, ...back] }, await tellBots(deps, company, got.filter((x) => x.how === "changed").map((x) => x.t.id)))
  })

/** Keys in one order, so two copies of a team can be compared. */
function sorted(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sorted)
  if (!v || typeof v !== "object") return v
  return Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, x]) => [k, sorted(x)]))
}

/** Puts back the whole record an import kept. Changes made since then, on any device, are undone. */
export const restore = (deps: Deps, file: unknown, yes?: string, again = cmd("restore <file>")): Promise<Asked> =>
  online(deps, async (kept) => {
    const b = obj(file)
    if (b.kind !== BACKUP || !Object.keys(obj(b.company)).length) return fail("This file is not a backup of your company.")
    if (b.account !== deps.who || b.org !== deps.org) return fail(`This backup is of another account or workspace: ${safe(b.account)}, ${safe(b.org)}. Nothing was changed.`)
    const names = (company: Json) => readOwn(company.own).map((t) => t.name).join(", ") || "none"
    const same = b.rev === kept.rev
    const lines = [
      ...wrap(`Account: ${deps.who}, workspace: ${deps.org}`),
      ...wrap(`Your own teams now: ${names(kept.company)}`),
      ...wrap(`Your own teams after: ${names(b.company)}`),
      ...wrap(`Everything in your company goes back to how it was on ${safe(b.at)}. Changes since then, on any device, are undone. Bots stay in your account.`),
    ]
    if (same) return { ok: true, lines: ["Your company is the same as this backup."], json: { ok: true, done: true, saved: false } }
    if (!yes) return ask(lines, "yes", `${again} --yes`, { account: deps.who, org: deps.org })
    let copy: string
    try {
      copy = await deps.backup({ kind: BACKUP, version: 1, account: deps.who, org: deps.org, rev: kept.rev, at: new Date(deps.now()).toISOString(), company: kept.company })
    } catch {
      return fail("Nothing was changed, because the company you have now could not be backed up on this computer.")
    }
    const company = obj(b.company)
    const out = await commit(deps, { ...kept, company }, "Your company is back to how it was.", { backup: copy })
    const told = { ...out, lines: [...out.lines, "Your company as it was before this:", `  ${copy}`] }
    if (!out.ok || out.json.saved === false) return told
    // The bots an import changed get their earlier text back too.
    return warned(told, await tellBots(deps, company, readOwn(company.own).map((t) => t.id)))
  })
