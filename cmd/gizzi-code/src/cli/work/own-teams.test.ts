import { expect, test } from "bun:test"
import cases from "./own-teams.cases.json"
import {
  STOCK, allTeams, botUpdate, buildOf, countOf, fillOf, newBotBody, pictureOf, placesOf, readDraft, readOwn, recordOf, teamChoices, tidy, turnTeam, withJob, wrongIn,
  type OwnTeam,
} from "./own-teams"

// The cases are shared with the web, iPhone and Android: a change here has to be made there too.
const same = (_: string, was: string) => was
const own = cases.teams as OwnTeam[]
const team = (id: string) => allTeams(own).find((t) => t.id === id)!
const none = { off: new Set<string>(), same: {} }

test("reads and tidies saved teams as the other apps do", () => {
  expect(readOwn(own)).toEqual(own)
  for (const c of cases.read) expect(readOwn(c.in ?? undefined).map((t) => t.id), c.why).toEqual(c.ids)
  expect(tidy(cases.tidy.in as unknown as OwnTeam)).toEqual(cases.tidy.out as unknown as OwnTeam)
})

test("says what has to change before a team can be saved", () => {
  for (const t of own) expect(wrongIn(t, own)).toEqual([])
  for (const c of cases.wrong) expect(wrongIn(c.team as OwnTeam, own).map((w) => [w.at, w.field]), c.why).toEqual(c.at)
})

test("knows for each place whether a bot is made, used, new or still a question", () => {
  for (const c of cases.fill) {
    const answers = c.same as unknown as Record<string, string>
    const rows = fillOf(buildOf(allTeams(own).filter((t) => t.own), { ...none, same: answers }, same), c.crew, cases.account, answers)
    expect(Object.fromEntries(rows.map((r) => [r.key, r.fill])) as unknown, c.why).toEqual(c.out)
    expect(countOf(rows), c.why).toEqual(c.counts)
  }
  // A bot that has a place already can't take a second one.
  const [row] = fillOf([{ id: "x", places: [{ key: "k", name: "Otto", art: "" }] }], { sales: { lead: "agent-otto" } }, cases.account)
  expect(row).toMatchObject({ fill: "clash", twin: { id: "agent-otto", busy: true } })
})

test("a bot is saved with what the contract says", () => {
  const t = team(cases.bot.team)
  const { systemPrompt, ...otto } = recordOf(t, cases.bot.key, same)
  expect(otto).toEqual(cases.bot.record)
  expect(systemPrompt).toStartWith("OFFICE JOB:\nYou are Otto, a bot on the Morning bake team. The other bots on it: Mila.")
  expect(systemPrompt).toContain("- Ordering from a supplier")
  const place = placesOf(t, same).find((p) => p.key === cases.bot.key)!
  const body = newBotBody(t.id, place, recordOf(t, place.key, same), "", ["otto", "Mila"])
  // `owns` is a field of the bot, and a second Otto gets a handle of its own.
  expect(body).toMatchObject({ name: "otto-2", owns: ["Ingredient list"], tools: [], config: { officeTeam: t.id, officeRole: place.key }, bot_profile: { handle: "otto-2", displayName: "Otto", title: "Morning bake" } })
})

test("a changed team replaces only the Office part and keeps a name chosen in the bot's own settings", () => {
  const t = team(cases.bot.team)
  const place = placesOf(t, same).find((p) => p.key === cases.bot.key)!
  const before = recordOf(t, place.key, same)
  const bot = {
    systemPrompt: `Speak softly.\n\n${before.systemPrompt}\n\nTEAM RULES:\n- Wash hands\n`,
    description: before.description,
    owns: before.owns,
    config: { officeName: "Otto", officeArt: place.art, botProfile: { displayName: "Otto the Great", voice: "low", starterPrompts: [] } },
  }
  expect(botUpdate(bot, place, before)).toBeUndefined()
  const next = recordOf({ ...t, name: "Oven" }, place.key, same)
  const body = botUpdate(bot, place, next)!
  expect(body.system_prompt).toBe(`Speak softly.\n\n${next.systemPrompt}\n\nTEAM RULES:\n- Wash hands\n`)
  expect(body.config.botProfile).toMatchObject({ displayName: "Otto the Great", voice: "low", title: "Oven" })
  expect(withJob("", before.systemPrompt)).toBe(before.systemPrompt)
})

test("no two bots of a company share a name, and yours is never the one renamed", () => {
  const planner: OwnTeam = { id: "own-pppppp", name: "Shop", bots: [{ id: "b-pppppp", n: "planner", art: "originals/pip", job: "Plans the shop" }] }
  const names = buildOf(allTeams([planner]), none, same).flatMap((t) => t.places.map((p) => p.name))
  expect(names[0]).toBe("planner")
  expect(names).toContain("Planner (Engineering)")
  expect(new Set(names.map((n) => n.toLowerCase())).size).toBe(names.length)
})

test("a team is turned on in the list it belongs to", () => {
  const on = (s: Record<string, any>) => teamChoices(readDraft(s), own).filter((c) => c.on).map((c) => c.t.id)
  const start = { biz: "restaurant" }
  const extra = STOCK.find((t) => !on(start).includes(t.id))!.id
  expect(turnTeam(start, extra, true).more).toEqual([extra])
  expect(on(turnTeam(start, extra, true))).toContain(extra)
  expect(turnTeam(start, "own-c4k3zz", false).off).toEqual(["own-c4k3zz"])
})

test("every picture and role the built-in teams use is in the lists", () => {
  for (const t of STOCK) {
    for (const p of placesOf(t, same)) {
      expect(pictureOf(p.art), `${t.id}/${p.key}`).toBeDefined()
      expect(recordOf(t, p.key, same).tagline, `${t.id}/${p.key}`).not.toBe(p.key)
    }
  }
})
